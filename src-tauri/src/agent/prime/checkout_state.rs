//! Inert, host-owned filesystem state. Captures run only after owned execution
//! drains; historical forks copy bytes into a new checkout without replaying tools.
use super::{
    assets,
    checkout::{PreparationEvidence, PreparedCheckout},
    checkout_lifecycle, checkout_patch,
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use tokio_util::sync::CancellationToken;

const MAX_FILE: u64 = 512 * 1024 * 1024;
const MAX_TREE: u64 = 768 * 1024 * 1024;
const MAX_STORE: u64 = 2 * 1024 * 1024 * 1024;
const MAX_MANIFEST: u64 = 32 * 1024 * 1024;
const MAX_FILES: usize = 120_000;
const MAX_DIRECTORIES: usize = 20_000;
const MAX_STATES: usize = 128;
const GENERATED: &[&str] = &["target", "node_modules", ".venv", "__pycache__", "dist", ".next"];

pub(crate) use crate::storage::coding_workspaces::CodingSnapshot as SealedState;
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Blob {
    sha256: String,
    bytes: u64,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    version: u32,
    workspace_id: String,
    conversation_id: String,
    head: String,
    runtime_identity: String,
    original_repository: String,
    baseline_hash: String,
    directories: BTreeSet<String>,
    files: BTreeMap<String, Blob>,
}
fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
fn relative(path: &str) -> Result<PathBuf> {
    ensure!(path.len() <= 32767 && !path.contains('\\'), "Invalid saved checkout path");
    Ok(crate::analysis::runtime::safe_relative(path)?)
}
fn bounded_read(file: File, limit: u64) -> Result<Vec<u8>> {
    ensure!(file.metadata()?.is_file() && file.metadata()?.len() <= limit, "Saved checkout file exceeds its limit");
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "Saved checkout file grew beyond its limit");
    Ok(bytes)
}
fn store_root(prepared: &PreparedCheckout) -> Result<PathBuf> {
    let root = prepared.root.join("states");
    if !root.exists() {
        fs::create_dir(&root)?;
    }
    let _lease = assets::lock_private_ancestors(&root)?;
    Ok(root)
}

pub(crate) fn capture(
    prepared: &PreparedCheckout,
    head: &str,
    runtime_identity: &str,
    cancel: &CancellationToken,
) -> Result<SealedState> {
    assets::check(cancel)?;
    let _root = assets::lock_private_ancestors(&prepared.root)?;
    let tracked = checkout_patch::tracked_paths(prepared)?;
    let root = store_root(prepared)?;
    let _store = assets::lock_private_ancestors(&root)?;
    let blobs = root.join("blobs");
    if !blobs.exists() {
        fs::create_dir(&blobs)?;
    }
    let _blobs = assets::lock_private_ancestors(&blobs)?;
    let mut stored = 0u64;
    let mut blob_count = 0usize;
    for entry in fs::read_dir(&blobs)? {
        assets::check(cancel)?;
        blob_count += 1;
        ensure!(blob_count <= MAX_FILES * 2, "Saved checkout blob count exceeds its limit");
        let file = assets::open_plain(&entry?.path())?;
        ensure!(file.metadata()?.is_file(), "Saved checkout blob is not an ordinary file");
        stored = stored.checked_add(file.metadata()?.len()).context("Saved checkout byte count overflow")?;
        ensure!(stored <= MAX_STORE, "Saved checkout storage is full; retain this work and prepare a fresh checkout");
    }
    ensure!(
        fs::read_dir(&root)?.take(MAX_STATES + 3).count() < MAX_STATES + 2,
        "Saved checkout history is full; retain this work and prepare a fresh checkout"
    );
    let mut manifest = Manifest {
        version: 1,
        workspace_id: prepared.id.clone(),
        conversation_id: prepared.conversation_id.clone(),
        head: head.into(),
        runtime_identity: runtime_identity.into(),
        original_repository: prepared.original.to_string_lossy().into(),
        baseline_hash: prepared.baseline_hash.clone(),
        directories: BTreeSet::new(),
        files: BTreeMap::new(),
    };
    let mut pending = vec![String::new()];
    let mut names = BTreeSet::new();
    let mut total = 0u64;
    let mut entries = 0usize;
    let mut path_bytes = 0usize;
    while let Some(directory) = pending.pop() {
        assets::check(cancel)?;
        let _lease = assets::lock_private_ancestors(&prepared.checkout.join(&directory))?;
        for entry in fs::read_dir(prepared.checkout.join(&directory))? {
            assets::check(cancel)?;
            entries += 1;
            ensure!(entries <= MAX_FILES + MAX_DIRECTORIES, "Checkout state exceeds its entry limit");
            let entry = entry?;
            let name = entry.file_name().into_string().map_err(|_| anyhow::anyhow!("Checkout path is not Unicode"))?;
            let path = if directory.is_empty() { name.clone() } else { format!("{directory}/{name}") };
            relative(&path)?;
            path_bytes = path_bytes.checked_add(path.len()).context("Checkout path byte count overflow")?;
            ensure!(path_bytes <= 8 * 1024 * 1024, "Checkout state exceeds its total path byte limit");
            ensure!(names.insert(path.to_uppercase()), "Checkout has colliding saved paths");
            let metadata = crate::analysis::runtime::plain_metadata(&entry.path())?;
            if metadata.is_dir() {
                let prefix = format!("{path}/");
                if !path.split('/').any(|part| part.eq_ignore_ascii_case(".git"))
                    && GENERATED.iter().any(|generated| name.eq_ignore_ascii_case(generated))
                    && !tracked.iter().any(|tracked| tracked.starts_with(&prefix))
                {
                    continue;
                }
                ensure!(manifest.directories.len() < MAX_DIRECTORIES, "Checkout state has too many directories");
                manifest.directories.insert(path.clone());
                pending.push(path);
            } else {
                ensure!(
                    metadata.is_file() && manifest.files.len() < MAX_FILES,
                    "Checkout state contains a special file or too many files"
                );
                let source = assets::open_plain(&entry.path())?;
                let size = source.metadata()?.len();
                ensure!(
                    size <= MAX_FILE && total.saturating_add(size) <= MAX_TREE,
                    "Checkout state exceeds its byte limit"
                );
                let temporary = blobs.join(format!("pending-{}", uuid::Uuid::new_v4()));
                let blob = copy_blob(source, &temporary, size, cancel)?;
                let target = blobs.join(&blob.sha256);
                if target.exists() {
                    verify_blob(&target, &blob, cancel)?;
                    fs::remove_file(&temporary)?;
                } else {
                    stored = stored.checked_add(size).context("Saved checkout byte count overflow")?;
                    ensure!(stored <= MAX_STORE, "Saved checkout storage is full; prepare a fresh checkout");
                    fs::rename(&temporary, &target)?;
                }
                total += size;
                manifest.files.insert(path, blob);
            }
        }
    }
    let bytes = serde_json::to_vec(&manifest)?;
    ensure!(bytes.len() as u64 <= MAX_MANIFEST, "Checkout state manifest exceeds its byte limit");
    let id = uuid::Uuid::new_v4();
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(root.join(format!("{id}.json")))?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    Ok(SealedState {
        id,
        workspace_id: prepared.id.clone(),
        conversation_id: prepared.conversation_id.clone(),
        head: head.into(),
        runtime_identity: runtime_identity.into(),
        sha256: hash(&bytes),
        bytes: bytes.len() as u64,
    })
}
fn copy_blob(mut source: File, target: &Path, expected: u64, cancel: &CancellationToken) -> Result<Blob> {
    let mut copy = fs::OpenOptions::new().write(true).create_new(true).open(target)?;
    let mut digest = Sha256::new();
    let mut count = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        assets::check(cancel)?;
        let size = source.read(&mut buffer)?;
        if size == 0 {
            break;
        }
        count += size as u64;
        ensure!(count <= expected && count <= MAX_FILE, "Checkout file changed during state capture");
        digest.update(&buffer[..size]);
        copy.write_all(&buffer[..size])?;
    }
    ensure!(count == expected, "Checkout file changed during state capture");
    copy.sync_all()?;
    Ok(Blob { sha256: hex::encode(digest.finalize()), bytes: count })
}
fn verify_blob(path: &Path, expected: &Blob, cancel: &CancellationToken) -> Result<()> {
    let mut file = assets::open_plain(path)?;
    ensure!(
        file.metadata()?.is_file() && file.metadata()?.len() == expected.bytes && expected.bytes <= MAX_FILE,
        "Invalid saved checkout blob size"
    );
    let mut digest = Sha256::new();
    let mut count = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        assets::check(cancel)?;
        let size = file.read(&mut buffer)?;
        if size == 0 {
            break;
        }
        count += size as u64;
        ensure!(count <= expected.bytes, "Saved checkout blob grew");
        digest.update(&buffer[..size]);
    }
    ensure!(
        count == expected.bytes && hex::encode(digest.finalize()) == expected.sha256,
        "Saved checkout blob failed its integrity check"
    );
    Ok(())
}

pub(crate) fn fork(
    source: &PreparedCheckout,
    saved: &SealedState,
    reservation: &crate::storage::coding_workspaces::CodingWorkspace,
    private_parent: &Path,
    cancel: &CancellationToken,
) -> Result<PreparedCheckout> {
    ensure!(
        saved.workspace_id == source.id
            && saved.conversation_id == source.conversation_id
            && reservation.conversation_id == source.conversation_id
            && saved.runtime_identity == reservation.runtime_identity
            && reservation.current_head == saved.head
            && reservation.status == crate::storage::coding_workspaces::CheckoutStatus::Preparing,
        "Saved checkout state belongs to another branch, profile or runtime"
    );
    let id = uuid::Uuid::parse_str(&reservation.id)?;
    ensure!(
        id.to_string() == reservation.id && reservation.branch_id == format!("coding:{id}"),
        "Invalid restored checkout identity"
    );
    ensure!(saved.bytes > 0 && saved.bytes <= MAX_MANIFEST, "Saved checkout manifest exceeds its limit");
    let store = source.root.join("states");
    let _source = assets::lock_private_ancestors(&store)?;
    let bytes = bounded_read(assets::open_plain(&store.join(format!("{}.json", saved.id)))?, MAX_MANIFEST)?;
    ensure!(
        bytes.len() as u64 == saved.bytes && hash(&bytes) == saved.sha256,
        "Saved checkout manifest failed its integrity check"
    );
    let manifest: Manifest = serde_json::from_slice(&bytes)?;
    ensure!(
        manifest.version == 1
            && manifest.workspace_id == source.id
            && manifest.conversation_id == source.conversation_id
            && manifest.head == saved.head
            && manifest.runtime_identity == saved.runtime_identity
            && manifest.baseline_hash == source.baseline_hash
            && manifest.original_repository == source.original.to_string_lossy()
            && dunce::canonicalize(&reservation.original_path)? == source.original
            && manifest.files.len() <= MAX_FILES
            && manifest.directories.len() <= MAX_DIRECTORIES,
        "Saved checkout manifest has an invalid owner or shape"
    );
    let _parent = assets::lock_private_ancestors(private_parent)?;
    let root = private_parent.join(&reservation.id);
    fs::create_dir(&root)?;
    checkout_lifecycle::initialize(&root, id, &reservation.conversation_id)?;
    let _root = assets::lock_private_ancestors(&root)?;
    let checkout = root.join("checkout");
    fs::create_dir(&checkout)?;
    let mut names = BTreeSet::new();
    for directory in &manifest.directories {
        assets::check(cancel)?;
        ensure!(names.insert(directory.to_uppercase()), "Saved checkout has colliding paths");
        fs::create_dir_all(checkout.join(relative(directory)?))?;
    }
    let _blobs = assets::lock_private_ancestors(&store.join("blobs"))?;
    let mut total = 0u64;
    for (path, blob) in &manifest.files {
        assets::check(cancel)?;
        ensure!(names.insert(path.to_uppercase()), "Saved checkout has colliding paths");
        ensure!(
            blob.sha256.len() == 64 && blob.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "Invalid saved checkout blob reference"
        );
        total = total.checked_add(blob.bytes).context("Saved checkout byte count overflow")?;
        ensure!(total <= MAX_TREE && blob.bytes <= MAX_FILE, "Saved checkout exceeds its byte limit");
        let source = store.join("blobs").join(&blob.sha256);
        verify_blob(&source, blob, cancel)?;
        let target = checkout.join(relative(path)?);
        let copied = copy_blob(assets::open_plain(&source)?, &target, blob.bytes, cancel)?;
        ensure!(copied.sha256 == blob.sha256, "Saved checkout changed while materializing the branch");
    }
    let mut prepared = PreparedCheckout {
        id: reservation.id.clone(),
        conversation_id: reservation.conversation_id.clone(),
        original: source.original.clone(),
        root,
        checkout,
        revision: reservation.revision,
        baseline_hash: String::new(),
        evidence: PreparationEvidence {
            base_revision: source.evidence.base_revision.clone(),
            file_count: source.evidence.file_count,
            copied_object_bytes: total,
            uncommitted_changes_included: false,
        },
    };
    prepared.baseline_hash = checkout_patch::copy_baseline(source, &prepared)?;
    Ok(prepared)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::coding_workspaces::{CheckoutStatus, CodingWorkspace};
    fn fixture() -> (tempfile::TempDir, PreparedCheckout) {
        let directory = tempfile::tempdir().unwrap();
        let original = directory.path().join("original");
        fs::create_dir(&original).unwrap();
        // CI temp dirs use 8.3 short names; the code under test compares canonical paths.
        let original = dunce::canonicalize(&original).unwrap();
        fs::write(original.join("file.txt"), "uncommitted original must stay excluded").unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let root = directory.path().join(&id);
        fs::create_dir(&root).unwrap();
        checkout_lifecycle::initialize(&root, id.parse().unwrap(), "coding").unwrap();
        let checkout = root.join("checkout");
        fs::create_dir(&checkout).unwrap();
        fs::create_dir(checkout.join(".git")).unwrap();
        fs::write(checkout.join(".git/HEAD"), "independent metadata at first head").unwrap();
        fs::write(checkout.join("file.txt"), "committed base\n").unwrap();
        let mut prepared = PreparedCheckout {
            id,
            conversation_id: "coding".into(),
            original,
            root,
            checkout,
            baseline_hash: String::new(),
            revision: 2,
            evidence: PreparationEvidence {
                base_revision: "a".repeat(40),
                file_count: 1,
                copied_object_bytes: 0,
                uncommitted_changes_included: false,
            },
        };
        prepared.baseline_hash = checkout_patch::seal(&prepared, &CancellationToken::new()).unwrap();
        (directory, prepared)
    }
    fn reservation(source: &PreparedCheckout, head: &str) -> CodingWorkspace {
        let id = uuid::Uuid::new_v4().to_string();
        CodingWorkspace {
            branch_id: format!("coding:{id}"),
            id,
            conversation_id: source.conversation_id.clone(),
            anchor_head: head.into(),
            current_head: head.into(),
            original_path: source.original.to_string_lossy().into(),
            profile_revision: 1,
            runtime_identity: "runtime".into(),
            base_revision: None,
            baseline_hash: None,
            file_count: 0,
            status: CheckoutStatus::Preparing,
            revision: 1,
            error: None,
        }
    }
    #[test]
    fn historical_fork_restores_exact_files_and_independent_git_without_replaying_or_changing_later_work() {
        let (directory, source) = fixture();
        let cancel = CancellationToken::new();
        let first = capture(&source, "root", "runtime", &cancel).unwrap();
        fs::write(source.checkout.join("file.txt"), "later work\n").unwrap();
        fs::write(source.checkout.join("added.txt"), "later addition").unwrap();
        fs::write(source.checkout.join(".git/HEAD"), "later independent metadata").unwrap();
        fs::create_dir(source.checkout.join("target")).unwrap();
        fs::write(source.checkout.join("target/generated"), "generated build output").unwrap();
        let later = capture(&source, "message:later", "runtime", &cancel).unwrap();
        let restored = fork(&source, &first, &reservation(&source, "root"), directory.path(), &cancel).unwrap();
        assert_eq!(fs::read_to_string(restored.checkout.join("file.txt")).unwrap(), "committed base\n");
        assert!(!restored.checkout.join("added.txt").exists());
        assert_eq!(
            fs::read_to_string(restored.checkout.join(".git/HEAD")).unwrap(),
            "independent metadata at first head"
        );
        fs::write(restored.checkout.join(".git/HEAD"), "fork metadata changed").unwrap();
        assert_eq!(fs::read_to_string(source.checkout.join(".git/HEAD")).unwrap(), "later independent metadata");
        assert_eq!(fs::read_to_string(source.checkout.join("file.txt")).unwrap(), "later work\n");
        checkout_patch::verify_baseline(&restored).unwrap();
        let restored_later =
            fork(&source, &later, &reservation(&source, "message:later"), directory.path(), &cancel).unwrap();
        assert_eq!(fs::read_to_string(restored_later.checkout.join("file.txt")).unwrap(), "later work\n");
        assert!(restored_later.checkout.join("added.txt").exists());
        assert!(!restored_later.checkout.join("target").exists());
        assert_eq!(
            fs::read_to_string(source.original.join("file.txt")).unwrap(),
            "uncommitted original must stay excluded"
        );
    }
    #[test]
    fn historical_state_rejects_other_owners_heads_runtime_and_tampered_manifests_or_blobs() {
        let (directory, source) = fixture();
        let cancel = CancellationToken::new();
        let saved = capture(&source, "root", "runtime", &cancel).unwrap();
        let mut other = reservation(&source, "root");
        other.conversation_id = "other".into();
        assert!(fork(&source, &saved, &other, directory.path(), &cancel).is_err());
        other = reservation(&source, "wrong-head");
        assert!(fork(&source, &saved, &other, directory.path(), &cancel).is_err());
        other = reservation(&source, "root");
        other.runtime_identity = "other-runtime".into();
        assert!(fork(&source, &saved, &other, directory.path(), &cancel).is_err());
        let manifest = source.root.join("states").join(format!("{}.json", saved.id));
        let original = fs::read(&manifest).unwrap();
        fs::write(&manifest, b"{}").unwrap();
        assert!(fork(&source, &saved, &reservation(&source, "root"), directory.path(), &cancel).is_err());
        fs::write(&manifest, &original).unwrap();
        let parsed: Manifest = serde_json::from_slice(&original).unwrap();
        let blob = source.root.join("states/blobs").join(&parsed.files["file.txt"].sha256);
        fs::write(blob, b"tampered").unwrap();
        assert!(fork(&source, &saved, &reservation(&source, "root"), directory.path(), &cancel).is_err());
        assert_eq!(fs::read_to_string(source.checkout.join("file.txt")).unwrap(), "committed base\n");
    }
    #[test]
    fn capture_rejects_hardlinks_and_cancellation_without_following_or_replaying_anything() {
        let (directory, source) = fixture();
        let outside = directory.path().join("outside");
        fs::write(&outside, b"private source").unwrap();
        fs::hard_link(&outside, source.checkout.join("linked")).unwrap();
        assert!(capture(&source, "root", "runtime", &CancellationToken::new()).is_err());
        fs::remove_file(source.checkout.join("linked")).unwrap();
        let cancel = CancellationToken::new();
        cancel.cancel();
        assert!(capture(&source, "root", "runtime", &cancel).is_err());
        assert_eq!(fs::read(outside).unwrap(), b"private source");
    }
}
