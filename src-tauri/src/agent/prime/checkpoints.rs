//! Opaque host-owned checkpoint artifacts. SQLite alone decides eligibility.
use super::assets;
use crate::storage::prime_sessions::Checkpoint;
use anyhow::{ensure, Result};
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const FORMAT: u32 = 1;
const MAX_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CheckpointOwner {
    pub run_id: String,
    pub prime_session_id: String,
    pub conversation_id: String,
    pub branch_id: String,
    pub profile_id: String,
    pub workspace_id: String,
    pub runtime_id: String,
    pub history_tip_id: String,
    pub workspace_revision: Option<String>,
}
impl CheckpointOwner {
    fn validate(&self) -> Result<()> {
        for id in [
            &self.run_id,
            &self.prime_session_id,
            &self.conversation_id,
            &self.branch_id,
            &self.profile_id,
            &self.workspace_id,
            &self.runtime_id,
            &self.history_tip_id,
        ]
        .into_iter()
        .chain(self.workspace_revision.as_ref())
        {
            ensure!(
                !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control),
                "Incomplete Prime checkpoint owner"
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PrimeCheckpointData {
    pub messages: Vec<pa_agent::types::AgentMessage>,
    /// Opaque serialized Python state; loading it never executes or restores it.
    pub namespace: Option<NamespaceState>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NamespaceState {
    pub dill_base64: String,
    pub manifest: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    format: u32,
    owner: CheckpointOwner,
    data: PrimeCheckpointData,
}

pub(crate) struct SealedCheckpoint {
    pub descriptor: Checkpoint,
    _lease: File,
}

pub(crate) struct CheckpointStore {
    root: PathBuf,
    _directories: Vec<File>,
}
impl CheckpointStore {
    pub(crate) fn open(root: &Path, forbidden: &[&Path]) -> Result<Self> {
        let directories = assets::lock_private_ancestors(root)?;
        let root = dunce::canonicalize(root)?;
        for denied in forbidden {
            let denied = dunce::canonicalize(denied)?;
            ensure!(
                !assets::within(&root, &denied) && !assets::within(&denied, &root),
                "Checkpoint storage overlaps a kernel-writable or protected directory"
            );
        }
        Ok(Self { root, _directories: directories })
    }
    fn path(&self, id: uuid::Uuid) -> PathBuf {
        self.root.join(format!("{id}.json"))
    }
    pub(crate) fn seal(&self, owner: &CheckpointOwner, data: &PrimeCheckpointData) -> Result<SealedCheckpoint> {
        owner.validate()?;
        validate_data(data)?;
        let bytes = serde_json::to_vec(&Envelope { format: FORMAT, owner: owner.clone(), data: data.clone() })?;
        ensure!(bytes.len() as u64 <= MAX_BYTES, "Prime checkpoint exceeds the host artifact limit");
        let id = uuid::Uuid::new_v4();
        let path = self.path(id);
        let pending = self.root.join(format!("{id}.pending"));
        ensure!(!path.exists(), "Prime checkpoint identity already exists");
        // The store is outside every kernel write grant, and names are generated
        // here. An unfinished file is never eligible in the SQLite registry.
        let mut created = false;
        let mut published = false;
        let result = (|| {
            let mut file = std::fs::OpenOptions::new().write(true).create_new(true).share_mode(0).open(&pending)?;
            created = true;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&pending, &path)?;
            published = true;
            let mut lease = assets::open_plain(&path)?;
            let actual = read_bounded(&mut lease)?;
            ensure!(actual == bytes, "Prime checkpoint changed before sealing");
            let descriptor = Checkpoint::new(id, hex::encode(Sha256::digest(&actual)), actual.len() as u64)?;
            Ok(SealedCheckpoint { descriptor, _lease: lease })
        })();
        if result.is_err() {
            // Only these freshly generated, direct-child paths can be removed.
            if created {
                let _ = std::fs::remove_file(&pending);
            }
            if published {
                let _ = std::fs::remove_file(&path);
            }
        }
        result
    }
    pub(crate) fn load(&self, descriptor: &Checkpoint, owner: &CheckpointOwner) -> Result<PrimeCheckpointData> {
        owner.validate()?;
        ensure!(
            descriptor.bytes() > 0 && descriptor.bytes() <= MAX_BYTES,
            "Prime checkpoint exceeds the host artifact limit"
        );
        let mut file = assets::open_plain(&self.path(descriptor.id()))?;
        ensure!(file.metadata()?.len() == descriptor.bytes(), "Prime checkpoint size changed");
        let bytes = read_bounded(&mut file)?;
        ensure!(hex::encode(Sha256::digest(&bytes)) == descriptor.sha256(), "Prime checkpoint integrity check failed");
        let envelope: Envelope = serde_json::from_slice(&bytes)?;
        ensure!(envelope.format == FORMAT, "Prime checkpoint format is incompatible");
        ensure!(&envelope.owner == owner, "Prime checkpoint belongs to another saved scope");
        validate_data(&envelope.data)?;
        Ok(envelope.data)
    }
    pub(crate) fn remove(&self, id: uuid::Uuid) -> Result<bool> {
        self.remove_path(&self.path(id))
    }
    fn remove_path(&self, path: &Path) -> Result<bool> {
        if !path.try_exists()? {
            return Ok(false);
        }
        // Pin and validate a plain single-link file. The directory lease prevents
        // namespace replacement; deletion never descends through a child directory.
        let lease = assets::open_plain(path)?;
        drop(lease);
        std::fs::remove_file(path)?;
        Ok(true)
    }
    /// Only at startup or under global quiescence, never while a run may be sealing.
    pub(crate) fn collect_unreferenced(&self, retained: &std::collections::HashSet<uuid::Uuid>) -> Result<usize> {
        let mut removed = 0;
        for entry in std::fs::read_dir(&self.root)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some((stem, extension)) = name.rsplit_once('.') else { continue };
            if !matches!(extension, "json" | "pending") {
                continue;
            }
            let Ok(id) = uuid::Uuid::parse_str(stem) else { continue };
            if stem != id.to_string() || (extension == "json" && retained.contains(&id)) {
                continue;
            }
            removed += usize::from(self.remove_path(&entry.path())?);
        }
        Ok(removed)
    }
}

fn read_bounded(file: &mut File) -> Result<Vec<u8>> {
    ensure!(file.metadata()?.is_file(), "Prime checkpoint is not a regular file");
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_BYTES, "Prime checkpoint exceeds the host artifact limit");
    Ok(bytes)
}
fn validate_data(data: &PrimeCheckpointData) -> Result<()> {
    ensure!(data.messages.len() <= 2048, "Prime checkpoint has too many context messages");
    if let Some(namespace) = &data.namespace {
        ensure!(
            namespace.dill_base64.len() <= 12 * 1024 * 1024 && namespace.manifest.len() <= 256 * 1024,
            "Prime namespace exceeds its artifact limit"
        );
        let dill = base64::engine::general_purpose::STANDARD.decode(&namespace.dill_base64)?;
        ensure!(!dill.is_empty() && dill.len() <= 8 * 1024 * 1024, "Invalid Prime namespace size");
        let _: serde_json::Value = serde_json::from_str(&namespace.manifest)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn owner() -> CheckpointOwner {
        CheckpointOwner {
            run_id: "run".into(),
            prime_session_id: "prime-session".into(),
            conversation_id: "conversation".into(),
            branch_id: "branch".into(),
            profile_id: "personal".into(),
            workspace_id: "workspace".into(),
            runtime_id: "host-abi-and-assets".into(),
            history_tip_id: "saved-answer".into(),
            workspace_revision: Some("private-tree-revision".into()),
        }
    }
    fn data() -> PrimeCheckpointData {
        PrimeCheckpointData {
            messages: vec![pa_agent::types::AgentMessage::Standard(pa_agent::types::Message::User(
                pa_agent::types::UserMessage {
                    content: pa_agent::types::UserContent::Text("approved context".into()),
                    timestamp: 0,
                },
            ))],
            namespace: None,
        }
    }
    #[test]
    fn checkpoint_collection_removes_only_unreferenced_owned_files_without_traversing() {
        let directory = tempfile::tempdir().unwrap();
        let store = CheckpointStore::open(directory.path(), &[]).unwrap();
        let kept = store.seal(&owner(), &data()).unwrap();
        let kept_id = kept.descriptor.id();
        let orphan = store.seal(&owner(), &data()).unwrap();
        let orphan_id = orphan.descriptor.id();
        drop(orphan);
        let pending = directory.path().join(format!("{}.pending", uuid::Uuid::new_v4()));
        std::fs::write(&pending, "interrupted creation").unwrap();
        let unknown = directory.path().join("unrecognized.txt");
        std::fs::write(&unknown, "leave alone").unwrap();
        assert_eq!(store.collect_unreferenced(&std::collections::HashSet::from([kept_id])).unwrap(), 2);
        assert!(store.path(kept_id).exists());
        assert!(!store.path(orphan_id).exists());
        assert!(!pending.exists());
        assert!(unknown.exists());
        assert_eq!(store.load(&kept.descriptor, &owner()).unwrap(), data());

        let outside = tempfile::tempdir().unwrap();
        let protected = outside.path().join("protected");
        std::fs::write(&protected, "preserve").unwrap();
        let linked = store.path(uuid::Uuid::new_v4());
        std::fs::hard_link(&protected, &linked).unwrap();
        assert!(store.collect_unreferenced(&std::collections::HashSet::from([kept_id])).is_err());
        assert_eq!(std::fs::read_to_string(&protected).unwrap(), "preserve");
        assert!(linked.exists());
        std::fs::remove_file(linked).unwrap();
        // A currently held artifact cannot be deleted by another lifecycle operation.
        assert!(store.remove(kept_id).is_err());
        drop(kept);
        assert!(store.remove(kept_id).unwrap());
        assert!(!store.remove(kept_id).unwrap());
    }
    #[test]
    fn prime_checkpoint_is_opaque_immutable_and_rechecks_every_owner_and_hash() {
        let directory = tempfile::tempdir().unwrap();
        let store = CheckpointStore::open(directory.path(), &[]).unwrap();
        let expected = owner();
        let sealed = store.seal(&expected, &data()).unwrap();
        assert_eq!(store.load(&sealed.descriptor, &expected).unwrap(), data());
        assert!(
            std::fs::OpenOptions::new().write(true).open(store.path(sealed.descriptor.id())).is_err(),
            "sealed data must not be mutable while registered"
        );
        let mut owners = Vec::new();
        for field in 0..9 {
            let mut changed = expected.clone();
            match field {
                0 => changed.run_id = "other".into(),
                1 => changed.prime_session_id = "other".into(),
                2 => changed.conversation_id = "other".into(),
                3 => changed.branch_id = "other".into(),
                4 => changed.profile_id = "other".into(),
                5 => changed.workspace_id = "other".into(),
                6 => changed.runtime_id = "other".into(),
                7 => changed.history_tip_id = "other".into(),
                _ => changed.workspace_revision = None,
            }
            owners.push(changed);
        }
        for changed in owners {
            assert!(store.load(&sealed.descriptor, &changed).is_err(), "relabelled owner {changed:?}");
        }
        let descriptor = sealed.descriptor.clone();
        drop(sealed);
        let path = store.path(descriptor.id());
        let bytes = std::fs::read(&path).unwrap();
        let edited = String::from_utf8(bytes).unwrap().replace("approved context", "injected context");
        std::fs::write(&path, edited).unwrap();
        assert!(
            store.load(&descriptor, &expected).is_err(),
            "modified artifact must not be trusted even when it parses"
        );
    }
    #[test]
    fn prime_checkpoint_denies_hardlinks_bounds_and_kernel_writable_storage() {
        let directory = tempfile::tempdir().unwrap();
        assert!(CheckpointStore::open(directory.path(), &[directory.path()]).is_err());
        let store = CheckpointStore::open(directory.path(), &[]).unwrap();
        let expected = owner();
        let sealed = store.seal(&expected, &data()).unwrap();
        let descriptor = sealed.descriptor.clone();
        drop(sealed);
        std::fs::hard_link(store.path(descriptor.id()), directory.path().join("alias")).unwrap();
        assert!(store.load(&descriptor, &expected).is_err());
        let mut oversized = data();
        oversized.messages = vec![pa_agent::types::AgentMessage::user("x".repeat(MAX_BYTES as usize))];
        assert!(store.seal(&expected, &oversized).is_err());
        let oversized_ref = Checkpoint::new(uuid::Uuid::new_v4(), "a".repeat(64), MAX_BYTES + 1).unwrap();
        assert!(store.load(&oversized_ref, &expected).is_err());
    }
}
