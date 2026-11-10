//! Opaque namespace bytes are never deserialized by Helios. Only a newly
//! approved, contained state request can execute a staged namespace.
use super::{assets, checkpoints::NamespaceState, host::PythonStatePlan, PrimeRunContext};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use pa_core::kernel::protocol::Request;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::PathBuf,
    sync::Arc,
};

pub(crate) const MAX_NAMESPACE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 256 * 1024;

pub(crate) struct OpaqueNamespace {
    bytes: Arc<[u8]>,
    manifest: String,
    sha256: String,
}
impl OpaqueNamespace {
    pub(crate) fn load(state: NamespaceState) -> Result<Arc<Self>> {
        ensure!(state.dill_base64.len() <= 12 * 1024 * 1024, "Saved Python namespace exceeds its bound");
        let bytes = STANDARD.decode(&state.dill_base64)?;
        Self::from_bytes(bytes, state.manifest)
    }
    fn from_bytes(bytes: Vec<u8>, manifest: String) -> Result<Arc<Self>> {
        ensure!(
            !bytes.is_empty() && bytes.len() as u64 <= MAX_NAMESPACE_BYTES,
            "Python namespace exceeds its byte bound"
        );
        ensure!(manifest.len() as u64 <= MAX_MANIFEST_BYTES, "Python namespace manifest exceeds its byte bound");
        let value: serde_json::Value = serde_json::from_str(&manifest)?;
        ensure!(value.is_object(), "Python namespace manifest is invalid");
        let sha256 = hex::encode(Sha256::digest(&bytes));
        Ok(Arc::new(Self { bytes: bytes.into(), manifest, sha256 }))
    }
    pub(crate) fn sha256(&self) -> &str {
        &self.sha256
    }
    pub(crate) fn stored(&self) -> NamespaceState {
        NamespaceState { dill_base64: STANDARD.encode(&self.bytes), manifest: self.manifest.clone() }
    }
}

/// Directory and file names are minted by the host for one immutable call plan.
/// Drop never executes code or recursively removes a live interpreter's files.
pub(crate) struct StateFiles {
    directory: PathBuf,
    snapshot: PathBuf,
    manifest: PathBuf,
    restore: Option<PathBuf>,
    frozen_restore: Option<File>,
    leases: Vec<File>,
    pub(crate) plan: Arc<PythonStatePlan>,
}
impl StateFiles {
    pub(crate) fn prepare(context: &PrimeRunContext, restore: Option<&OpaqueNamespace>) -> Result<Self> {
        context.check(None, None)?;
        let directory = context.scratch().join(format!("state-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&directory)?;
        let leases = assets::lock_private_ancestors(&directory)?;
        let snapshot = directory.join("snapshot.dill");
        let manifest = directory.join("manifest.json");
        let restore_path = restore.map(|_| directory.join("restore.dill"));
        let mut frozen_restore = None;
        let restore_request = if let (Some(state), Some(path)) = (restore, &restore_path) {
            let mut file = fs::OpenOptions::new().write(true).create_new(true).open(path)?;
            file.write_all(&state.bytes)?;
            file.sync_all()?;
            drop(file);
            let lease = assets::open_plain(path)?;
            let actual = read_bounded(&lease, MAX_NAMESPACE_BYTES)?;
            ensure!(
                hex::encode(Sha256::digest(&actual)) == state.sha256,
                "Staged Python namespace changed before it could be leased"
            );
            frozen_restore = Some(lease);
            Some((
                Request::Restore {
                    path: path.to_string_lossy().into(),
                    max_bytes: MAX_NAMESPACE_BYTES,
                    max_variable_bytes: MAX_NAMESPACE_BYTES,
                },
                state.sha256.clone(),
            ))
        } else {
            None
        };
        let plan = PythonStatePlan::new(
            context,
            Request::Snapshot {
                path: snapshot.to_string_lossy().into(),
                manifest_path: manifest.to_string_lossy().into(),
                max_bytes: MAX_NAMESPACE_BYTES,
                max_variable_bytes: MAX_NAMESPACE_BYTES,
                prune_oversized: false,
            },
            restore_request,
        )?;
        Ok(Self { directory, snapshot, manifest, restore: restore_path, frozen_restore, leases, plan })
    }
    pub(crate) fn capture(&self) -> Result<Arc<OpaqueNamespace>> {
        // Ordinary opened handles deny writes/deletion through the entire copy.
        // No path supplied by a model, manifest, or snapshot response is used.
        let snapshot = assets::open_plain(&self.snapshot)?;
        let manifest = assets::open_plain(&self.manifest)?;
        let bytes = read_bounded(&snapshot, MAX_NAMESPACE_BYTES)?;
        let manifest = String::from_utf8(read_bounded(&manifest, MAX_MANIFEST_BYTES)?)
            .context("Python state manifest must be UTF-8")?;
        OpaqueNamespace::from_bytes(bytes, manifest)
    }
}
impl Drop for StateFiles {
    fn drop(&mut self) {
        self.frozen_restore.take();
        for path in [&self.snapshot, &self.manifest].into_iter().chain(self.restore.iter()) {
            if let Err(error) = fs::remove_file(path) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    tracing::debug!(%error,"Python state staging file remains in owned scratch");
                }
            }
        }
        // Keep parent namespaces pinned until every child unlink is finished;
        // a live interpreter must not swap a parent for a reparse point.
        self.leases.clear();
        if let Err(error) = fs::remove_dir(&self.directory) {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::debug!(%error,"Python state staging directory remains in owned scratch");
            }
        }
    }
}
fn read_bounded(file: &File, max: u64) -> Result<Vec<u8>> {
    ensure!(file.metadata()?.is_file() && file.metadata()?.len() <= max, "Python state file exceeds its bound");
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= max, "Python state file grew beyond its bound");
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn owner() -> (tempfile::TempDir, tempfile::TempDir, Arc<PrimeRunContext>, Arc<super::super::host::HostAuthority>) {
        super::super::host_tests::owner(super::super::host::ExecutionBudget::new("budget".into(), 8), false)
    }
    #[test]
    fn opaque_load_does_not_execute_and_staging_denies_change_until_restoration_ends() {
        let (_assets, _scratch, context, _host) = owner();
        let state = OpaqueNamespace::load(NamespaceState {
            dill_base64: STANDARD.encode(b"opaque executable bytes"),
            manifest: "{}".into(),
        })
        .unwrap();
        let files = StateFiles::prepare(&context, Some(&state)).unwrap();
        let path = files.restore.clone().unwrap();
        assert!(fs::OpenOptions::new().write(true).open(&path).is_err());
        assert!(fs::remove_file(&path).is_err());
        assert!(fs::rename(&files.directory, files.directory.with_extension("moved")).is_err());
        assert_eq!(files.plan.approval()["restoreSha256"], state.sha256());
        let directory = files.directory.clone();
        drop(files);
        assert!(!directory.exists());
    }
    #[test]
    fn captured_bytes_are_bounded_host_owned_and_never_follow_a_link() {
        let (_assets, _scratch, context, _host) = owner();
        let files = StateFiles::prepare(&context, None).unwrap();
        fs::write(&files.snapshot, b"selected namespace bytes").unwrap();
        fs::write(&files.manifest, b"{}").unwrap();
        let captured = files.capture().unwrap();
        fs::write(&files.snapshot, b"later kernel mutation").unwrap();
        assert_eq!(STANDARD.decode(captured.stored().dill_base64).unwrap(), b"selected namespace bytes");
        let outside = tempfile::NamedTempFile::new().unwrap();
        fs::remove_file(&files.snapshot).unwrap();
        fs::hard_link(outside.path(), &files.snapshot).unwrap();
        assert!(files.capture().is_err());
    }
    #[test]
    fn oversized_or_invalid_manifest_cannot_become_a_restore_candidate() {
        assert!(OpaqueNamespace::load(NamespaceState { dill_base64: "!".into(), manifest: "{}".into() }).is_err());
        assert!(OpaqueNamespace::from_bytes(vec![0; MAX_NAMESPACE_BYTES as usize + 1], "{}".into()).is_err());
        assert!(OpaqueNamespace::from_bytes(vec![1], "[]".into()).is_err());
        let (_assets, _scratch, context, _host) = owner();
        let files = StateFiles::prepare(&context, None).unwrap();
        fs::write(&files.snapshot, [1]).unwrap();
        fs::write(&files.manifest, " ".repeat(MAX_MANIFEST_BYTES as usize + 1)).unwrap();
        assert!(files.capture().is_err());
    }
}
