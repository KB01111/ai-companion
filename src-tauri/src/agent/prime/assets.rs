//! Immutable package verification. Installed receipts never supply authority or expected hashes.
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::os::windows::{
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawHandle,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;
use windows::Win32::{
    Foundation::HANDLE,
    Globalization::{CompareStringOrdinal, CSTR_EQUAL},
    Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION},
};

pub(super) const PRIME_REVISION: &str = "74591cddef28d11249c3171112114fc4755375d7";
const MAX_FILES: usize = 30_000;
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;
const REQUIRED: &[&str] = &[
    "python.exe",
    "helios_kernel.py",
    "mxc_asyncio.py",
    "powershell/pwsh-headless.exe",
    "git/bin/git.exe",
    "git/helios-empty.gitconfig",
    "Lib/rlm/repl.py",
    "Lib/rlm/bash.py",
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    id: String,
    prime_revision: String,
    python_version: String,
    files: BTreeMap<String, Payload>,
}
#[derive(Deserialize)]
struct Payload {
    sha256: String,
    size: u64,
}

pub(crate) struct VerifiedPrimeAssets {
    root: PathBuf,
    identity: String,
    files: Vec<PathBuf>,
    directories: Vec<PathBuf>,
    _leases: Vec<File>,
}
impl VerifiedPrimeAssets {
    /// Only host packaging code supplies these static bytes. There is no constructor from a
    /// mutable on-disk receipt, model argument, environment variable, or serialized UI input.
    pub(crate) fn verify(
        root: &Path,
        compiled_manifest: &'static [u8],
        cancel: &CancellationToken,
    ) -> Result<Arc<Self>> {
        let manifest: Manifest =
            serde_json::from_slice(compiled_manifest).context("Prime runtime setup: invalid compiled manifest")?;
        if manifest.id.is_empty()
            || manifest.prime_revision != PRIME_REVISION
            || manifest.python_version != "3.13.17"
            || manifest.files.is_empty()
            || manifest.files.len() > MAX_FILES
        {
            bail!("Prime runtime setup: incompatible packaged runtime; reinstall the verified package");
        }
        if REQUIRED.iter().any(|name| !manifest.files.contains_key(*name)) {
            bail!("Prime runtime setup: packaged assets are incomplete");
        }
        let mut identities = BTreeSet::new();
        let mut total = 0u64;
        for (name, payload) in &manifest.files {
            crate::analysis::runtime::safe_relative(name)?;
            if !identities.insert(name.to_uppercase())
                || payload.size > MAX_FILE_BYTES
                || payload.sha256.len() != 64
                || !payload.sha256.bytes().all(|c| c.is_ascii_hexdigit())
            {
                bail!("Prime runtime setup: invalid or duplicate asset entry");
            }
            total = total.checked_add(payload.size).context("Prime asset size overflow")?;
        }
        if total > MAX_TOTAL_BYTES {
            bail!("Prime runtime setup: package exceeds its byte budget");
        }
        let mut leases = lock_ancestors(root)?;
        let root = dunce::canonicalize(root)
            .context("Prime runtime setup: verified package is missing; no runtime is installed automatically")?;
        let mut seen = BTreeSet::new();
        let mut directories = BTreeSet::from([root.clone()]);
        let mut pending = vec![root.clone()];
        while let Some(directory) = pending.pop() {
            check(cancel)?;
            for entry in fs::read_dir(directory)? {
                check(cancel)?;
                if leases.len() > MAX_FILES * 3 {
                    bail!("Prime runtime setup: too many asset entries");
                }
                let path = entry?.path();
                let mut file = open_plain(&path)?;
                let metadata = file.metadata()?;
                if metadata.is_dir() {
                    directories.insert(path.clone());
                    pending.push(path);
                    leases.push(file);
                    continue;
                }
                if !metadata.is_file() {
                    bail!("Prime runtime setup: non-file payload");
                }
                let name = path.strip_prefix(&root)?.to_string_lossy().replace('\\', "/");
                let expected =
                    manifest.files.get(&name).context("Prime runtime setup: unexpected file or startup injection")?;
                if metadata.len() != expected.size {
                    bail!("Prime runtime setup: changed asset size: {name}");
                }
                let mut hash = Sha256::new();
                let mut chunk = [0u8; 65_536];
                loop {
                    check(cancel)?;
                    let n = file.read(&mut chunk)?;
                    if n == 0 {
                        break;
                    }
                    hash.update(&chunk[..n]);
                }
                if hex::encode(hash.finalize()) != expected.sha256 {
                    bail!("Prime runtime setup: changed asset bytes: {name}");
                }
                seen.insert(name);
                leases.push(file);
            }
        }
        if seen.len() != manifest.files.len() {
            bail!("Prime runtime setup: missing asset files");
        }
        // Pin the release gate and IOCP code to the adapter binary as well as the compiled package.
        verify_resource(&root.join("helios_kernel.py"), include_bytes!("resources/helios_kernel.py"))?;
        verify_resource(&root.join("mxc_asyncio.py"), include_bytes!("resources/mxc_asyncio.py"))?;
        verify_resource(&root.join("git/helios-empty.gitconfig"), include_bytes!("resources/empty.gitconfig"))?;
        let identity = format!(
            "{}:{}:{}:{}",
            manifest.id,
            manifest.prime_revision,
            manifest.python_version,
            hex::encode(Sha256::digest(compiled_manifest))
        );
        let files = manifest.files.keys().map(|name| root.join(name)).collect();
        Ok(Arc::new(Self { root, identity, files, directories: directories.into_iter().collect(), _leases: leases }))
    }
    pub(super) fn root(&self) -> &Path {
        &self.root
    }
    pub(crate) fn identity(&self) -> &str {
        &self.identity
    }
    pub(super) fn file(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }
    pub(super) fn files(&self) -> &[PathBuf] {
        &self.files
    }
    pub(super) fn directories(&self) -> &[PathBuf] {
        &self.directories
    }
}

fn verify_resource(path: &Path, expected: &[u8]) -> Result<()> {
    let mut bytes = Vec::new();
    open_plain(path)?.take((expected.len() + 1) as u64).read_to_end(&mut bytes)?;
    if bytes != expected {
        bail!("Prime runtime setup: host bootstrap differs from the compiled resource");
    }
    Ok(())
}
pub(super) fn check(cancel: &CancellationToken) -> Result<()> {
    if cancel.is_cancelled() {
        bail!("Prime execution lease was revoked");
    }
    Ok(())
}
pub(super) fn open_plain(path: &Path) -> Result<File> {
    open_plain_with_share(path, 1)
}
fn open_plain_with_share(path: &Path, sharing: u32) -> Result<File> {
    crate::analysis::runtime::plain_metadata(path)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .share_mode(sharing)
        .custom_flags(0x02000000 | 0x00200000)
        .open(path)
        .with_context(|| format!("Prime runtime setup: cannot lease {}", path.display()))?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: a live owned file/directory handle and writable information structure.
    unsafe {
        GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info)?;
    }
    let metadata = file.metadata()?;
    if metadata.file_attributes() & 0x400 != 0 || (metadata.is_file() && info.nNumberOfLinks != 1) {
        bail!("Prime runtime setup: linked or reparsed asset");
    }
    Ok(file)
}
pub(super) fn lock_ancestors(path: &Path) -> Result<Vec<File>> {
    lock_directory_ancestors(path, 1)
}
pub(crate) fn lock_private_ancestors(path: &Path) -> Result<Vec<File>> {
    // Private writable directories must allow child replacement/rename. Denying write
    // sharing also blocks os.replace inside the directory on Windows. Keep DELETE
    // sharing denied so the leased directory/ancestor itself cannot be renamed away.
    lock_directory_ancestors(path, 1 | 2)
}
fn lock_directory_ancestors(path: &Path, root_sharing: u32) -> Result<Vec<File>> {
    if !path.is_absolute()
        || path.components().any(|part| matches!(part, std::path::Component::ParentDir | std::path::Component::CurDir))
    {
        bail!("Prime host authority requires normalized absolute paths");
    }
    let mut leases = Vec::new();
    for ancestor in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        // Outside the selected root, pin directory identity without blocking unrelated
        // sibling writes/atomic replacement (for example in AppData or a package parent).
        // Immutable runtime root/descendants still deny write and delete sharing.
        let sharing = if ancestor == path { root_sharing } else { 1 | 2 };
        let file = open_plain_with_share(ancestor, sharing)?;
        if !file.metadata()?.is_dir() {
            bail!("Prime authority ancestor is not a directory");
        }
        leases.push(file);
    }
    Ok(leases)
}
/// Windows ordinal, case-insensitive containment. Inputs have already been leased and canonicalized.
pub(super) fn within(child: &Path, parent: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    let child = child.as_os_str().encode_wide().collect::<Vec<_>>();
    let mut parent = parent.as_os_str().encode_wide().collect::<Vec<_>>();
    while parent.last().is_some_and(|c| matches!(*c, 92 | 47)) {
        parent.pop();
    }
    if child.len() < parent.len() || (child.len() > parent.len() && !matches!(child[parent.len()], 92 | 47)) {
        return false;
    }
    // SAFETY: immutable UTF-16 slices; ordinal comparison follows Windows path identity.
    unsafe { CompareStringOrdinal(&child[..parent.len()], &parent, true) == CSTR_EQUAL }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    pub(in crate::agent::prime) fn fixture() -> (tempfile::TempDir, &'static [u8]) {
        fixture_in(None)
    }
    fn fixture_in(parent: Option<&Path>) -> (tempfile::TempDir, &'static [u8]) {
        let directory = parent.map_or_else(tempfile::tempdir, tempfile::tempdir_in).unwrap();
        let mut files = serde_json::Map::new();
        for name in REQUIRED {
            let path = directory.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let bytes: &[u8] = match *name {
                "helios_kernel.py" => include_bytes!("resources/helios_kernel.py"),
                "mxc_asyncio.py" => include_bytes!("resources/mxc_asyncio.py"),
                "git/helios-empty.gitconfig" => include_bytes!("resources/empty.gitconfig"),
                _ => b"fixture asset bytes",
            };
            fs::write(path, bytes).unwrap();
            files.insert(
                (*name).into(),
                serde_json::json!({"sha256":hex::encode(Sha256::digest(bytes)),"size":bytes.len()}),
            );
        }
        let manifest = serde_json::to_vec(&serde_json::json!({"id":"test-fixture","primeRevision":PRIME_REVISION,"pythonVersion":"3.13.17","files":files})).unwrap();
        (directory, Box::leak(manifest.into_boxed_slice()))
    }
    #[test]
    fn prime_assets_verify_exact_bytes_and_retain_immutable_leases() {
        let (root, manifest) = fixture();
        let assets = VerifiedPrimeAssets::verify(root.path(), manifest, &CancellationToken::new()).unwrap();
        assert!(fs::OpenOptions::new().write(true).open(root.path().join("python.exe")).is_err());
        assert!(fs::rename(root.path(), root.path().with_extension("moved")).is_err());
        drop(assets);
        fs::write(root.path().join("python.exe"), b"modified").unwrap();
        assert!(VerifiedPrimeAssets::verify(root.path(), manifest, &CancellationToken::new()).is_err());
    }
    #[test]
    fn prime_assets_deny_hardlinks_injection_and_case_folded_overlap() {
        let (root, manifest) = fixture();
        fs::hard_link(root.path().join("python.exe"), root.path().join("alias.exe")).unwrap();
        assert!(VerifiedPrimeAssets::verify(root.path(), manifest, &CancellationToken::new()).is_err());
        fs::remove_file(root.path().join("alias.exe")).unwrap();
        fs::write(root.path().join("sitecustomize.py"), b"injection").unwrap();
        assert!(VerifiedPrimeAssets::verify(root.path(), manifest, &CancellationToken::new()).is_err());
        assert!(within(Path::new(r"C:\RUNTIME\private"), Path::new(r"c:\runtime")));
        assert!(!within(Path::new(r"C:\runtime-elsewhere"), Path::new(r"c:\runtime")));
    }

    #[test]
    fn prime_runtime_ancestor_lease_allows_sibling_replace_but_pins_namespaces() {
        let parent = tempfile::tempdir().unwrap();
        let (root, manifest) = fixture_in(Some(parent.path()));
        let assets = VerifiedPrimeAssets::verify(root.path(), manifest, &CancellationToken::new()).unwrap();
        let sibling = parent.path().join("other-app-state");
        let staged = parent.path().join("other-app-state.tmp");
        fs::write(&sibling, b"previous unrelated state").unwrap();
        fs::write(&staged, b"updated unrelated state").unwrap();
        fs::rename(&staged, &sibling).expect("a namespace lease outside the runtime must permit sibling replacement");
        assert_eq!(fs::read(&sibling).unwrap(), b"updated unrelated state");
        assert!(fs::rename(parent.path(), parent.path().with_extension("moved")).is_err());
        assert!(fs::rename(root.path(), root.path().with_extension("moved")).is_err());
        assert!(fs::OpenOptions::new().write(true).open(root.path().join("python.exe")).is_err());
        drop(assets);
    }
}
