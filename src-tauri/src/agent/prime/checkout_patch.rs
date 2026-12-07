//! Host-owned baseline and exact review. Model-controlled Git metadata is never consulted.
use super::{assets, checkout::PreparedCheckout};
pub(crate) use crate::storage::coding_workspaces::{PatchApplyResult as ApplyResult, PatchFile, PatchReview};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use std::{
    fs::File,
    io::{Seek, SeekFrom},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
};
use tokio_util::sync::CancellationToken;
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        FileDispositionInfo, GetFileInformationByHandle, SetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        FILE_DISPOSITION_INFO,
    },
};

const MAX_FILE: u64 = 16 * 1024 * 1024;
const MAX_TREE: u64 = 256 * 1024 * 1024;
const MAX_REVIEW: usize = 2 * 1024 * 1024;
const GENERATED: &[&str] = &["target", "node_modules", ".venv", "__pycache__", "dist", ".next"];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Version {
    sha256: String,
    bytes: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Baseline {
    version: u32,
    checkout_id: String,
    conversation_id: String,
    original_repository: String,
    base_revision: String,
    files: BTreeMap<String, Version>,
}

fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
fn valid_relative(relative: &str) -> Result<PathBuf> {
    let path = crate::analysis::runtime::safe_relative(relative)?;
    anyhow::ensure!(
        !relative.split('/').any(|part| part.eq_ignore_ascii_case(".git")),
        "Git metadata is outside patch review"
    );
    Ok(path)
}

/// Pin every existing parent, then open the actual ordinary single-link object.
/// Missing files remain distinct from empty files in the reviewed hash.
fn read_at(root: &Path, relative: &str) -> Result<Option<Vec<u8>>> {
    let relative = valid_relative(relative)?;
    let mut leases = assets::lock_private_ancestors(root)?;
    let mut current = root.to_path_buf();
    let parts = relative.components().collect::<Vec<_>>();
    for part in parts.iter().take(parts.len() - 1) {
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(_) => {
                let lease = assets::open_plain(&current)?;
                anyhow::ensure!(lease.metadata()?.is_dir(), "Patch parent is not an ordinary directory");
                leases.push(lease);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        }
    }
    let path = root.join(relative);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
        Ok(_) => {
            let file = assets::open_plain(&path)?;
            anyhow::ensure!(
                file.metadata()?.is_file() && file.metadata()?.len() <= MAX_FILE,
                "Patch file exceeds its ordinary-file limit"
            );
            let mut bytes = Vec::new();
            file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
            anyhow::ensure!(bytes.len() as u64 <= MAX_FILE, "Patch file exceeds its byte limit");
            Ok(Some(bytes))
        }
    }
}

fn scan(
    root: &Path,
    tracked: Option<&BTreeMap<String, Version>>,
    cancel: &CancellationToken,
) -> Result<BTreeMap<String, Version>> {
    let _root = assets::lock_private_ancestors(root)?;
    let mut pending = vec![String::new()];
    let mut paths = BTreeSet::new();
    let mut files = BTreeMap::new();
    let mut total = 0u64;
    let mut entries = 0usize;
    while let Some(relative) = pending.pop() {
        assets::check(cancel)?;
        let directory = root.join(&relative);
        let _lease = assets::lock_private_ancestors(&directory)?;
        for entry in fs::read_dir(&directory)? {
            assets::check(cancel)?;
            entries += 1;
            anyhow::ensure!(entries <= 40000, "Checkout review exceeds its entry limit; remove generated output first");
            let entry = entry?;
            let name = entry.file_name().into_string().map_err(|_| anyhow::anyhow!("Checkout path is not Unicode"))?;
            if name.eq_ignore_ascii_case(".git") {
                continue;
            }
            let path = if relative.is_empty() { name.clone() } else { format!("{relative}/{name}") };
            valid_relative(&path)?;
            let metadata = crate::analysis::runtime::plain_metadata(&entry.path())?;
            if metadata.is_dir() {
                let prefix = format!("{path}/");
                if tracked.is_some_and(|tracked| {
                    GENERATED.iter().any(|generated| name.eq_ignore_ascii_case(generated))
                        && !tracked.keys().any(|path| path.starts_with(&prefix))
                }) {
                    continue;
                }
                pending.push(path);
            } else {
                anyhow::ensure!(metadata.is_file(), "Checkout contains a special file");
                anyhow::ensure!(
                    paths.insert(path.to_uppercase()) && files.len() < 20000,
                    "Checkout has colliding paths or exceeds its file limit"
                );
                let bytes = read_at(root, &path)?.context("Checkout file disappeared during review")?;
                total += bytes.len() as u64;
                anyhow::ensure!(total <= MAX_TREE, "Checkout review exceeds its total byte limit");
                files.insert(path, Version { sha256: hash(&bytes), bytes: bytes.len() as u64 });
            }
        }
    }
    Ok(files)
}

/// Runs after preparation has drained, before any model receives the checkout.
pub(crate) fn seal(prepared: &PreparedCheckout, cancel: &CancellationToken) -> Result<String> {
    let files = scan(&prepared.checkout, None, cancel)?;
    anyhow::ensure!(
        files.len() == prepared.evidence.file_count as usize,
        "Materialized checkout differs from the committed file count"
    );
    let destination = prepared.root.join("baseline");
    fs::create_dir(&destination)?;
    for (path, version) in &files {
        assets::check(cancel)?;
        let bytes = read_at(&prepared.checkout, path)?.context("Checkout changed before baseline sealing")?;
        anyhow::ensure!(hash(&bytes) == version.sha256, "Checkout changed before baseline sealing");
        let blob = destination.join(&version.sha256);
        if !blob.exists() {
            let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&blob)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
    }
    let baseline = Baseline {
        version: 1,
        checkout_id: prepared.id.clone(),
        conversation_id: prepared.conversation_id.clone(),
        original_repository: prepared.original.to_string_lossy().into_owned(),
        base_revision: prepared.evidence.base_revision.clone(),
        files,
    };
    let bytes = serde_json::to_vec(&baseline)?;
    anyhow::ensure!(bytes.len() <= 8 * 1024 * 1024, "Baseline manifest exceeds its byte limit");
    let mut manifest = fs::OpenOptions::new().write(true).create_new(true).open(destination.join("manifest.json"))?;
    manifest.write_all(&bytes)?;
    manifest.sync_all()?;
    Ok(hash(&bytes))
}

fn baseline(prepared: &PreparedCheckout) -> Result<Baseline> {
    let root = prepared.root.join("baseline");
    let _leases = assets::lock_private_ancestors(&root)?;
    let file = assets::open_plain(&root.join("manifest.json"))?;
    let mut bytes = Vec::new();
    file.take(8 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(hash(&bytes) == prepared.baseline_hash, "Checkout baseline failed its host integrity check");
    let baseline: Baseline = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(
        baseline.version == 1
            && baseline.checkout_id == prepared.id
            && baseline.base_revision == prepared.evidence.base_revision
            && baseline.conversation_id == prepared.conversation_id
            && baseline.original_repository == prepared.original.to_string_lossy(),
        "Checkout baseline belongs to another workspace"
    );
    Ok(baseline)
}
pub(super) fn verify_baseline(prepared: &PreparedCheckout) -> Result<()> {
    baseline(prepared).map(drop)
}

pub(super) fn tracked_paths(prepared: &PreparedCheckout) -> Result<BTreeSet<String>> {
    Ok(baseline(prepared)?.files.into_keys().collect())
}

/// A historical branch keeps the original committed base, not its edited files.
/// Literal host-owned bytes are copied; no Git command or model code is replayed.
pub(super) fn copy_baseline(source: &PreparedCheckout, destination: &PreparedCheckout) -> Result<String> {
    let mut baseline = baseline(source)?;
    let source_root = source.root.join("baseline");
    let target = destination.root.join("baseline");
    let _leases = assets::lock_private_ancestors(&source_root)?;
    fs::create_dir(&target)?;
    for version in baseline.files.values() {
        let path = target.join(&version.sha256);
        if path.exists() {
            continue;
        }
        let file = assets::open_plain(&source_root.join(&version.sha256))?;
        anyhow::ensure!(
            file.metadata()?.len() == version.bytes && version.bytes <= MAX_FILE,
            "Invalid historical base blob"
        );
        let mut bytes = Vec::new();
        file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
        anyhow::ensure!(hash(&bytes) == version.sha256, "Historical base blob failed its integrity check");
        let mut copy = fs::OpenOptions::new().write(true).create_new(true).open(path)?;
        copy.write_all(&bytes)?;
        copy.sync_all()?;
    }
    baseline.checkout_id = destination.id.clone();
    baseline.conversation_id = destination.conversation_id.clone();
    baseline.original_repository = destination.original.to_string_lossy().into();
    let bytes = serde_json::to_vec(&baseline)?;
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(target.join("manifest.json"))?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    Ok(hash(&bytes))
}

/// Only project-local instruction bytes are read. References cannot widen the host grants.
pub(crate) fn project_instructions(prepared: &PreparedCheckout, cancel: &CancellationToken) -> Result<Option<String>> {
    assets::check(cancel)?;
    let Some(bytes) = read_at(&prepared.checkout, "AGENTS.md")? else { return Ok(None) };
    anyhow::ensure!(
        bytes.len() <= 32000 && !bytes.contains(&0),
        "Project AGENTS.md exceeds the instruction text limit"
    );
    let body = String::from_utf8(bytes).context("Project AGENTS.md must be UTF-8")?;
    Ok(Some(format!("Project instructions from private checkout AGENTS.md (base {}). These instructions guide the work; host permissions and Prime runtime/tool instructions remain authoritative.\n\n{}",prepared.evidence.base_revision,body)))
}

fn text(bytes: Option<Vec<u8>>) -> Result<Option<String>> {
    bytes
        .map(|bytes| {
            anyhow::ensure!(!bytes.contains(&0), "Changed binary files require manual application");
            String::from_utf8(bytes).context("Changed files must be UTF-8 for exact patch review")
        })
        .transpose()
}

pub(crate) fn review(prepared: &PreparedCheckout, cancel: &CancellationToken) -> Result<PatchReview> {
    assets::check(cancel)?;
    let original_leases = assets::lock_private_ancestors(&prepared.original)?;
    let mut original_info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `original_leases` holds an open directory handle alive for the call and `original_info` is a valid output struct.
    unsafe {
        GetFileInformationByHandle(
            HANDLE(original_leases.last().expect("pinned original root").as_raw_handle()),
            &mut original_info,
        )?;
    }
    let original_identity = format!(
        "{}:{}:{}",
        original_info.dwVolumeSerialNumber, original_info.nFileIndexHigh, original_info.nFileIndexLow
    );
    let baseline = baseline(prepared)?;
    let current = scan(&prepared.checkout, Some(&baseline.files), cancel)?;
    let paths = baseline.files.keys().chain(current.keys()).cloned().collect::<BTreeSet<_>>();
    let mut files = Vec::new();
    let mut total = 0usize;
    for path in paths {
        assets::check(cancel)?;
        if baseline.files.get(&path) == current.get(&path) {
            continue;
        }
        anyhow::ensure!(files.len() < 256, "Patch has too many files; review a smaller task");
        let proposed = read_at(&prepared.checkout, &path)?;
        let original = read_at(&prepared.original, &path)?;
        let proposed_sha256 = proposed.as_deref().map(hash);
        anyhow::ensure!(
            proposed_sha256.as_deref() == current.get(&path).map(|version| version.sha256.as_str()),
            "Checkout changed while reviewing the patch"
        );
        let original_sha256 = original.as_deref().map(hash);
        let base_sha256 = baseline.files.get(&path).map(|version| version.sha256.clone());
        let original_text = text(original)?;
        let proposed_text = text(proposed)?;
        total += original_text.as_ref().map_or(0, String::len) + proposed_text.as_ref().map_or(0, String::len);
        anyhow::ensure!(total <= MAX_REVIEW, "Exact patch review exceeds its text limit; review a smaller task");
        let diff = similar::TextDiff::from_lines(
            original_text.as_deref().unwrap_or(""),
            proposed_text.as_deref().unwrap_or(""),
        )
        .unified_diff()
        .header(&format!("original/{path}"), &format!("proposed/{path}"))
        .context_radius(3)
        .to_string();
        total += diff.len();
        anyhow::ensure!(total <= MAX_REVIEW, "Exact patch diff exceeds its limit; review a smaller task");
        files.push(PatchFile {
            path,
            original_diverged: base_sha256 != original_sha256,
            base_sha256,
            original_sha256,
            proposed_sha256,
            original_text,
            proposed_text,
            diff,
        });
    }
    let mut review = PatchReview {
        checkout_id: prepared.id.clone(),
        conversation_id: prepared.conversation_id.clone(),
        profile_id: "coding".into(),
        workspace_revision: prepared.revision,
        base_revision: baseline.base_revision,
        original_repository: prepared.original.to_string_lossy().into_owned(),
        original_identity,
        files,
        review_hash: String::new(),
    };
    review.review_hash = crate::agent::tools::hash_params(&serde_json::to_value(&review)?);
    Ok(review)
}

struct LockedTarget {
    file: File,
    path: String,
    before: Option<Vec<u8>>,
    after: Option<Vec<u8>>,
    created: bool,
    modified: bool,
    retained: bool,
}
fn disposition(file: &File, delete: bool) -> Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: delete };
    // SAFETY: the exclusive owned handle has DELETE access and `info` is a correctly sized `FILE_DISPOSITION_INFO`; no path is reopened.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            &info as *const _ as *const _,
            std::mem::size_of_val(&info) as u32,
        )?;
    }
    Ok(())
}
impl Drop for LockedTarget {
    fn drop(&mut self) {
        if self.created && !self.retained {
            let _ = disposition(&self.file, true);
        }
    }
}
fn lock_target(root: &Path, entry: &PatchFile, leases: &mut Vec<File>) -> Result<LockedTarget> {
    let relative = valid_relative(&entry.path)?;
    let mut parent = root.to_path_buf();
    let parts = relative.components().collect::<Vec<_>>();
    for part in parts.iter().take(parts.len() - 1) {
        parent.push(part);
        match fs::create_dir(&parent) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        leases.extend(assets::lock_private_ancestors(&parent)?);
    }
    let created = entry.original_sha256.is_none();
    let mut options = fs::OpenOptions::new();
    options
        .read(true)
        .write(true)
        .access_mode(0x80000000 | 0x40000000 | 0x00010000)
        .share_mode(0)
        .custom_flags(0x02000000 | 0x00200000);
    if created {
        options.create_new(true);
    }
    let file =
        options.open(root.join(relative)).context("Original file changed or is busy; refresh the patch review")?;
    let mut target = LockedTarget {
        file,
        path: entry.path.clone(),
        before: None,
        after: entry.proposed_text.as_ref().map(|text| text.as_bytes().to_vec()),
        created,
        modified: false,
        retained: false,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `target.file` is an open owned file handle alive for the call and `info` is a valid output struct.
    unsafe {
        GetFileInformationByHandle(HANDLE(target.file.as_raw_handle()), &mut info)?;
    }
    let metadata = target.file.metadata()?;
    anyhow::ensure!(
        metadata.is_file()
            && metadata.file_attributes() & 0x400 == 0
            && info.nNumberOfLinks == 1
            && metadata.len() <= MAX_FILE,
        "Original patch target is linked, special or oversized"
    );
    let mut before = Vec::new();
    (&target.file).take(MAX_FILE + 1).read_to_end(&mut before)?;
    anyhow::ensure!(before.len() as u64 <= MAX_FILE, "Original file exceeds its byte limit");
    if !created {
        target.before = Some(before);
    }
    anyhow::ensure!(
        target.before.as_deref().map(hash) == entry.original_sha256,
        "Original file changed; refresh the patch review"
    );
    anyhow::ensure!(
        target.after.as_deref().map(hash) == entry.proposed_sha256,
        "Proposed patch bytes failed their review hash"
    );
    Ok(target)
}
fn replace_locked(file: &mut File, bytes: &[u8]) -> Result<()> {
    file.seek(SeekFrom::Start(0))?;
    file.write_all(bytes)?;
    file.set_len(bytes.len() as u64)?;
    file.sync_all()?;
    Ok(())
}
pub(crate) fn needs_reconciliation(prepared: &PreparedCheckout) -> Result<bool> {
    let root = prepared.root.join("apply-journal");
    if !root.try_exists()? {
        return Ok(false);
    }
    let _leases = assets::lock_private_ancestors(&root)?;
    let mut count = 0;
    for entry in fs::read_dir(&root)? {
        count += 1;
        anyhow::ensure!(count <= 1024, "Patch journal needs archival before another application");
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "json") {
            let _entry = assets::open_plain(&path)?;
            let done = path.with_extension("done");
            if !done.try_exists()? {
                return Ok(true);
            }
            let marker = assets::open_plain(&done)?;
            let mut state = String::new();
            marker.take(32).read_to_string(&mut state)?;
            if !matches!(state.as_str(), "applied" | "rolled-back") {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
fn journal(prepared: &PreparedCheckout, review: &PatchReview) -> Result<PathBuf> {
    anyhow::ensure!(
        !needs_reconciliation(prepared)?,
        "An interrupted patch application needs reconciliation before another apply"
    );
    let root = prepared.root.join("apply-journal");
    match fs::create_dir(&root) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    let _leases = assets::lock_private_ancestors(&root)?;
    let path = root.join(format!("{}.json", uuid::Uuid::new_v4()));
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
    file.write_all(&serde_json::to_vec(review)?)?;
    file.sync_all()?;
    Ok(path)
}
fn complete_journal(path: &Path, state: &str) -> Result<()> {
    let stage = path.with_extension(format!("{}.stage", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&stage)?;
        file.write_all(state.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&stage, path.with_extension("done"))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(stage);
    }
    result
}

/// Only an explicit native user action may call this; this is never a model tool.
/// Existing target handles exclude other writers/deleters from recheck through commit.
pub(crate) fn apply(
    prepared: &PreparedCheckout,
    expected_hash: &str,
    cancel: &CancellationToken,
) -> Result<ApplyResult> {
    apply_inner(prepared, expected_hash, cancel, |_| Ok(()))
}
fn apply_inner(
    prepared: &PreparedCheckout,
    expected_hash: &str,
    cancel: &CancellationToken,
    mut after_write: impl FnMut(usize) -> Result<()>,
) -> Result<ApplyResult> {
    let mut leases = assets::lock_private_ancestors(&prepared.original)?;
    let reviewed = review(prepared, cancel)?;
    anyhow::ensure!(
        reviewed.review_hash == expected_hash,
        "Patch or original files changed; refresh the exact review before applying"
    );
    let journal = journal(prepared, &reviewed)?;
    let mut targets = Vec::new();
    let result: Result<()> = (|| {
        for entry in &reviewed.files {
            assets::check(cancel)?;
            if entry.original_sha256 == entry.proposed_sha256 {
                continue;
            }
            targets.push(lock_target(&prepared.original, entry, &mut leases)?);
        }
        // All originals have been rechecked under exclusive handles before any file write.
        for (index, target) in targets.iter_mut().enumerate() {
            assets::check(cancel)?;
            target.modified = true;
            if let Some(after) = &target.after {
                replace_locked(&mut target.file, after)?;
            } else {
                disposition(&target.file, true)?;
            }
            after_write(index)?;
        }
        // Stop during the last write/flush must still roll back before the
        // journal's commit point. After this check, commit is authoritative.
        assets::check(cancel)?;
        complete_journal(&journal, "applied")?;
        Ok(())
    })();
    if let Err(error) = result {
        let mut rollback_errors = Vec::new();
        for target in targets.iter_mut().rev().filter(|target| target.modified && !target.created) {
            let restored = (|| {
                disposition(&target.file, false)?;
                replace_locked(&mut target.file, target.before.as_ref().expect("existing original retained"))
            })();
            if let Err(error) = restored {
                rollback_errors.push(format!("{}: {error}", target.path));
            }
        }
        for target in targets.iter().filter(|target| target.created) {
            if let Err(error) = disposition(&target.file, true) {
                rollback_errors.push(format!("{}: {error}", target.path));
            }
        }
        // Drop marks each uncommitted newly created file for deletion by its owned handle.
        drop(targets);
        drop(leases);
        if rollback_errors.is_empty() {
            complete_journal(&journal, "rolled-back")?;
            anyhow::bail!("Patch was not applied; original file contents were restored. Refresh the review. Empty created folders may remain. Cause: {error}");
        }
        anyhow::bail!(
            "Patch application needs reconciliation from {}. Some original files could not be restored: {}",
            journal.display(),
            rollback_errors.join("; ")
        );
    }
    let applied_paths = targets.iter().map(|target| target.path.clone()).collect();
    for target in &mut targets {
        target.retained = true;
    }
    drop(targets);
    drop(leases);
    Ok(ApplyResult { review_hash: reviewed.review_hash, applied_paths })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, PreparedCheckout) {
        let directory = tempfile::tempdir().unwrap();
        let original = directory.path().join("original");
        let root = directory.path().join("private");
        let checkout = root.join("checkout");
        fs::create_dir(&original).unwrap();
        fs::create_dir(&root).unwrap();
        fs::create_dir(&checkout).unwrap();
        fs::write(original.join("file.txt"), "base\n").unwrap();
        fs::write(checkout.join("file.txt"), "base\n").unwrap();
        let mut prepared = PreparedCheckout {
            id: "fixture".into(),
            conversation_id: "coding-fixture".into(),
            original,
            root,
            checkout,
            baseline_hash: String::new(),
            revision: 1,
            evidence: super::super::checkout::PreparationEvidence {
                base_revision: "a".repeat(40),
                file_count: 1,
                copied_object_bytes: 1,
                uncommitted_changes_included: false,
            },
        };
        prepared.baseline_hash = seal(&prepared, &CancellationToken::new()).unwrap();
        (directory, prepared)
    }

    #[test]
    fn exact_review_uses_sealed_bytes_and_binds_current_original_even_when_git_metadata_is_forged() {
        let (_directory, mut prepared) = fixture();
        let cancel = CancellationToken::new();
        assert!(review(&prepared, &cancel).unwrap().files.is_empty());
        fs::write(prepared.checkout.join("file.txt"), "proposed\n").unwrap();
        fs::create_dir(prepared.checkout.join(".git")).unwrap();
        fs::write(prepared.checkout.join(".git/HEAD"), "forged by model").unwrap();
        let first = review(&prepared, &cancel).unwrap();
        assert_eq!(first.files.len(), 1);
        assert!(first.files[0].diff.contains("+proposed"));
        assert!(!first.files[0].original_diverged);
        fs::write(prepared.original.join("file.txt"), "uncommitted local change\n").unwrap();
        let refreshed = review(&prepared, &cancel).unwrap();
        assert_ne!(first.review_hash, refreshed.review_hash);
        assert!(refreshed.files[0].original_diverged);
        assert!(refreshed.files[0].diff.contains("-uncommitted local change"));
        fs::create_dir(prepared.checkout.join("target")).unwrap();
        fs::write(prepared.checkout.join("target/generated.bin"), [0, 1, 2]).unwrap();
        assert_eq!(refreshed.review_hash, review(&prepared, &cancel).unwrap().review_hash);
        prepared.revision += 1;
        assert_ne!(
            refreshed.review_hash,
            review(&prepared, &cancel).unwrap().review_hash,
            "A later workspace lease cannot replay the same reviewed bytes"
        );
        fs::write(prepared.root.join("baseline/manifest.json"), "tampered").unwrap();
        assert!(review(&prepared, &cancel).is_err());
    }

    #[test]
    fn review_distinguishes_empty_additions_deletions_and_refuses_links_and_unreviewable_binary_changes() {
        let (_directory, prepared) = fixture();
        let cancel = CancellationToken::new();
        fs::remove_file(prepared.checkout.join("file.txt")).unwrap();
        fs::write(prepared.checkout.join("new.txt"), "").unwrap();
        let patch = review(&prepared, &cancel).unwrap();
        assert_eq!(patch.files.len(), 2);
        assert!(patch.files.iter().find(|file| file.path == "file.txt").unwrap().proposed_text.is_none());
        assert_eq!(patch.files.iter().find(|file| file.path == "new.txt").unwrap().proposed_text.as_deref(), Some(""));
        fs::hard_link(prepared.original.join("file.txt"), prepared.checkout.join("linked.txt")).unwrap();
        assert!(review(&prepared, &cancel).is_err());
        fs::remove_file(prepared.checkout.join("linked.txt")).unwrap();
        fs::write(prepared.checkout.join("binary.dat"), [0, 1, 2]).unwrap();
        assert!(review(&prepared, &cancel).is_err());
        cancel.cancel();
        assert!(review(&prepared, &cancel).is_err());
    }

    #[test]
    fn apply_rechecks_exact_originals_rejects_replay_and_applies_new_files_and_deletions() {
        let (_directory, prepared) = fixture();
        let cancel = CancellationToken::new();
        fs::write(prepared.checkout.join("file.txt"), "new bytes\n").unwrap();
        fs::create_dir(prepared.checkout.join("src")).unwrap();
        fs::write(prepared.checkout.join("src/created.txt"), "created\n").unwrap();
        let reviewed = review(&prepared, &cancel).unwrap();
        fs::write(prepared.original.join("file.txt"), "concurrent user edit\n").unwrap();
        assert!(apply(&prepared, &reviewed.review_hash, &cancel).is_err());
        assert_eq!(fs::read_to_string(prepared.original.join("file.txt")).unwrap(), "concurrent user edit\n");
        assert!(!prepared.original.join("src/created.txt").exists());
        let refreshed = review(&prepared, &cancel).unwrap();
        assert_eq!(apply(&prepared, &refreshed.review_hash, &cancel).unwrap().applied_paths.len(), 2);
        assert_eq!(fs::read_to_string(prepared.original.join("file.txt")).unwrap(), "new bytes\n");
        assert_eq!(fs::read_to_string(prepared.original.join("src/created.txt")).unwrap(), "created\n");
        assert!(apply(&prepared, &refreshed.review_hash, &cancel).is_err());
        fs::remove_file(prepared.checkout.join("file.txt")).unwrap();
        let deletion = review(&prepared, &cancel).unwrap();
        apply(&prepared, &deletion.review_hash, &cancel).unwrap();
        assert!(!prepared.original.join("file.txt").exists());
    }

    #[test]
    fn apply_holds_original_identity_and_rolls_back_partial_writes_without_replaying_actions() {
        let (_directory, prepared) = fixture();
        let cancel = CancellationToken::new();
        fs::write(prepared.checkout.join("file.txt"), "changed\n").unwrap();
        fs::write(prepared.checkout.join("new.txt"), "new\n").unwrap();
        let reviewed = review(&prepared, &cancel).unwrap();
        let error = apply_inner(&prepared, &reviewed.review_hash, &cancel, |index| {
            if index == 0 {
                assert!(fs::OpenOptions::new().write(true).open(prepared.original.join("file.txt")).is_err());
                assert!(fs::rename(&prepared.original, prepared.original.with_extension("moved")).is_err());
                anyhow::bail!("injected disk failure")
            }
            Ok(())
        })
        .unwrap_err();
        assert!(error.to_string().contains("restored"));
        assert_eq!(fs::read_to_string(prepared.original.join("file.txt")).unwrap(), "base\n");
        assert!(!prepared.original.join("new.txt").exists());
        apply(&prepared, &reviewed.review_hash, &cancel).unwrap();
        let pending = prepared.root.join("apply-journal/interrupted.json");
        fs::write(pending, "{}").unwrap();
        let current = review(&prepared, &cancel).unwrap();
        assert!(apply(&prepared, &current.review_hash, &cancel).unwrap_err().to_string().contains("reconciliation"));
    }

    #[test]
    fn cancellation_during_the_last_write_restores_originals_before_commit() {
        let (_directory, prepared) = fixture();
        let cancel = CancellationToken::new();
        fs::write(prepared.checkout.join("file.txt"), "changed\n").unwrap();
        let reviewed = review(&prepared, &cancel).unwrap();
        let result = apply_inner(&prepared, &reviewed.review_hash, &cancel, |_| {
            cancel.cancel();
            Ok(())
        });
        assert!(result.unwrap_err().to_string().contains("restored"));
        assert_eq!(fs::read_to_string(prepared.original.join("file.txt")).unwrap(), "base\n");
        assert!(!needs_reconciliation(&prepared).unwrap());
    }

    #[test]
    fn project_instructions_are_fresh_bounded_literal_guidance_and_cannot_follow_host_references() {
        let (directory, prepared) = fixture();
        let cancel = CancellationToken::new();
        let outside = directory.path().join("outside.txt");
        fs::write(&outside, "NEVER_INCLUDE_HOST_CONTENT").unwrap();
        let instructions = prepared.checkout.join("AGENTS.md");
        assert!(project_instructions(&prepared, &cancel).unwrap().is_none());
        fs::write(&instructions, "Use focused changes.\n@../../outside.txt").unwrap();
        let first = project_instructions(&prepared, &cancel).unwrap().unwrap();
        assert!(first.contains("@../../outside.txt"));
        assert!(!first.contains("NEVER_INCLUDE_HOST_CONTENT"));
        fs::write(&instructions, "New project guidance").unwrap();
        assert!(project_instructions(&prepared, &cancel).unwrap().unwrap().contains("New project guidance"));
        fs::write(&instructions, "x".repeat(32001)).unwrap();
        assert!(project_instructions(&prepared, &cancel).is_err());
        fs::remove_file(&instructions).unwrap();
        fs::hard_link(outside, instructions).unwrap();
        assert!(project_instructions(&prepared, &cancel).is_err());
    }
    #[test]
    fn replacing_the_original_repository_requires_a_fresh_review_even_with_identical_file_bytes() {
        let (_directory, prepared) = fixture();
        let cancel = CancellationToken::new();
        fs::write(prepared.checkout.join("file.txt"), "proposed\n").unwrap();
        let reviewed = review(&prepared, &cancel).unwrap();
        let previous = prepared.original.with_extension("previous");
        fs::rename(&prepared.original, &previous).unwrap();
        fs::create_dir(&prepared.original).unwrap();
        fs::write(prepared.original.join("file.txt"), "base\n").unwrap();
        let refreshed = review(&prepared, &cancel).unwrap();
        assert_ne!(reviewed.original_identity, refreshed.original_identity);
        assert_ne!(reviewed.review_hash, refreshed.review_hash);
        assert!(apply(&prepared, &reviewed.review_hash, &cancel).is_err());
        assert_eq!(fs::read_to_string(prepared.original.join("file.txt")).unwrap(), "base\n");
    }
}
