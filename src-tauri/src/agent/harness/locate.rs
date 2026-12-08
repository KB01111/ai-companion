//! Finding the harness runtime: a Node.js executable and the built sidecar.
//!
//! Only fixed places are searched (the installed resource directory, and in debug builds the
//! repository checkout), so settings never hold a free-form executable path.

use std::{
    collections::{BTreeMap, HashMap},
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use specta::Type;

/// The harness uses `node:sqlite` and the permission model, available from this Node release.
pub const MIN_NODE: (u32, u32, u32) = (22, 19, 0);

/// Lists every file of a staged runtime with its size and SHA-256 (written by `scripts/harness-build.mjs`).
const RUNTIME_MANIFEST: &str = "runtime-manifest.json";
/// The SHA-256 of the manifest of the runtime this build was made with. `pnpm tauri build` stages
/// the runtime and sets this for the compiler; the installed runtime must match it exactly.
const RUNTIME_DIGEST: Option<&str> = option_env!("HELIOS_HARNESS_RUNTIME_SHA256");
/// A manifest lists a few thousand files; anything far larger is not one of ours.
const MAX_MANIFEST_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuntimeManifest {
    version: u32,
    files: BTreeMap<String, ManifestFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestFile {
    size: u64,
    sha256: String,
}

fn damaged(what: impl std::fmt::Display) -> String {
    format!("The installed Helios harness runtime is damaged or was changed ({what}); reinstall Helios AI.")
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Every regular file under `root` with its size, keyed by its `/`-separated relative path. Links, junctions and
/// other reparse points are refused, so nothing outside the runtime can be reached through it.
fn runtime_files(root: &Path) -> Result<BTreeMap<String, (PathBuf, u64)>, String> {
    let mut files = BTreeMap::new();
    let mut pending = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = pending.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|e| damaged(format!("cannot list {}: {e}", dir.display())))?;
        for entry in entries {
            let entry = entry.map_err(|e| damaged(format!("cannot list {}: {e}", dir.display())))?;
            let name = entry.file_name().into_string().map_err(|_| damaged("a file name is not valid Unicode"))?;
            let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            // Does not follow links; on Windows it comes with the directory listing, without another call.
            let meta = entry.metadata().map_err(|e| damaged(format!("cannot read {rel}: {e}")))?;
            let kind = meta.file_type();
            if kind.is_symlink() {
                return Err(damaged(format!("{rel} is a link")));
            } else if kind.is_dir() {
                pending.push((entry.path(), rel));
            } else if kind.is_file() {
                files.insert(rel, (entry.path(), meta.len()));
            } else {
                return Err(damaged(format!("{rel} is not a regular file")));
            }
        }
    }
    Ok(files)
}

/// The tree of a staged runtime, checked against its file list: the list must be the exact file
/// whose SHA-256 the build compiled in, and the tree must hold exactly the files it lists (nothing
/// missing, nothing added, such as a library placed next to `node.exe`), each with its listed size.
/// Contents are not read yet; see [`check_contents`].
struct CheckedTree {
    manifest: RuntimeManifest,
    files: BTreeMap<String, PathBuf>,
}

fn check_tree(root: &Path, expected_digest: &str) -> Result<CheckedTree, String> {
    let manifest_path = root.join(RUNTIME_MANIFEST);
    let size = std::fs::metadata(&manifest_path).map_err(|_| damaged("its file list is missing"))?.len();
    if size > MAX_MANIFEST_BYTES {
        return Err(damaged("its file list is too large"));
    }
    let bytes = std::fs::read(&manifest_path).map_err(|e| damaged(format!("cannot read its file list: {e}")))?;
    if !hex::encode(Sha256::digest(&bytes)).eq_ignore_ascii_case(expected_digest.trim()) {
        return Err(damaged("its file list is not the one this build was made with"));
    }
    let manifest: RuntimeManifest =
        serde_json::from_slice(&bytes).map_err(|e| damaged(format!("its file list is invalid: {e}")))?;
    if manifest.version != 1 {
        return Err(damaged(format!("unknown file list version {}", manifest.version)));
    }
    let mut files = runtime_files(root)?;
    files.remove(RUNTIME_MANIFEST);
    if let Some(extra) = files.keys().find(|rel| !manifest.files.contains_key(*rel)) {
        return Err(damaged(format!("unexpected file {extra}")));
    }
    if let Some(missing) = manifest.files.keys().find(|rel| !files.contains_key(*rel)) {
        return Err(damaged(format!("missing {missing}")));
    }
    if let Some((rel, _)) = files.iter().find(|(rel, (_, len))| *len != manifest.files[*rel].size) {
        return Err(damaged(format!("{rel} has the wrong size")));
    }
    let files = files.into_iter().map(|(rel, (path, _))| (rel, path)).collect();
    Ok(CheckedTree { manifest, files })
}

/// The SHA-256 of every file of a checked tree that `include` selects.
fn check_contents(tree: &CheckedTree, include: impl Fn(&str) -> bool) -> Result<(), String> {
    for (rel, path) in tree.files.iter().filter(|(rel, _)| include(rel)) {
        let hash = sha256_file(path).map_err(|e| damaged(format!("cannot read {rel}: {e}")))?;
        if !hash.eq_ignore_ascii_case(&tree.manifest.files[rel].sha256) {
            return Err(damaged(format!("{rel} was changed")));
        }
    }
    Ok(())
}

/// The locked production dependencies: thousands of files the first read of which Windows
/// Defender scans, which takes far too long to wait for before the first chat (about 45 seconds
/// for a fresh install). They are hashed in the background instead; everything else is hashed
/// before the runtime is first started.
fn is_dependency(rel: &str) -> bool {
    rel.starts_with("node_modules/")
}

/// The whole check: tree, sizes, and every file's SHA-256. Not cached, so it sees the folder as it is now.
pub(crate) fn verify_runtime(root: &Path, expected_digest: &str) -> Result<(), String> {
    check_contents(&check_tree(root, expected_digest)?, |_| true)
}

/// Whether the installed runtime at `root` may be started, before any of its code (including
/// `node --version`) runs. The tree, every size and the contents of Node.js, the sidecar and the
/// rest of what Helios ships are checked once per process; the dependencies are hashed by
/// [`verify_dependencies`] in the background, and a mismatch found there stops later runs too.
fn verify_installed(root: &Path) -> Result<(), String> {
    match installed_check(root) {
        Err(reason) => Err(reason.clone()),
        Ok(_) => match DEPENDENCIES.get() {
            Some(Err(reason)) => Err(reason.clone()),
            _ => Ok(()),
        },
    }
}

static DEPENDENCIES: OnceLock<Result<(), String>> = OnceLock::new();

/// The once-per-process check of the installed tree and of everything outside its dependencies.
/// `Ok(None)` is a development build, which has no staged runtime identity to compare against.
fn installed_check(root: &Path) -> &'static Result<Option<CheckedTree>, String> {
    static CHECKED: OnceLock<Result<Option<CheckedTree>, String>> = OnceLock::new();
    CHECKED.get_or_init(|| {
        let result = match RUNTIME_DIGEST {
            Some(digest) => check_tree(root, digest)
                .and_then(|tree| check_contents(&tree, |rel| !is_dependency(rel)).map(|()| Some(tree))),
            None if cfg!(debug_assertions) => Ok(None),
            None => Err("This build of Helios AI does not carry the identity of its harness runtime, so the runtime is not started."
                .to_string()),
        };
        if let Err(reason) = &result {
            tracing::error!("{reason}");
        }
        result
    })
}

/// Hash the installed runtime's dependencies (slow on a fresh install; run in the background).
fn verify_dependencies(root: &Path) {
    let Ok(Some(tree)) = installed_check(root) else { return };
    let result = check_contents(tree, is_dependency);
    if let Err(reason) = &result {
        tracing::error!("{reason}");
    }
    let _ = DEPENDENCIES.set(result);
}

/// A runtime Helios can start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessInstall {
    pub node: PathBuf,
    /// `dist/sidecar.js`.
    pub entry: PathBuf,
    /// The directory the sidecar may read: its code, production dependencies and skills.
    pub root: PathBuf,
    pub skills: PathBuf,
    pub node_version: String,
}

/// Which copy of the harness runs chats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum HarnessSource {
    /// Downloaded from GitHub and built on this computer from Settings → Agent.
    Downloaded,
    /// The copy that shipped with this build of the app.
    Bundled,
    /// The repository checkout (development builds).
    Checkout,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessStatus {
    pub found: bool,
    pub node_version: Option<String>,
    pub detail: String,
    /// Which copy is in use, when one is.
    pub source: Option<HarnessSource>,
    /// Short GitHub commit of the downloaded harness in use.
    pub commit: Option<String>,
    /// `version` of the harness in use, when known.
    pub harness_version: Option<String>,
}

static RESOURCE_ROOT: OnceLock<PathBuf> = OnceLock::new();
static PROFILE_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Records the app's data folder, where a harness downloaded from GitHub is kept (`harness-runtime`).
pub fn set_profile_dir(path: PathBuf) {
    let _ = PROFILE_DIR.set(path);
}

/// The downloaded harness's folder and what was recorded about it, when one is active.
fn downloaded() -> Option<(PathBuf, super::update::InstalledRuntime)> {
    super::update::current(PROFILE_DIR.get()?)
}

/// A downloaded runtime is checked against the file list digest recorded when it was built, exactly as the bundled one is
/// checked against the digest compiled into the app.
struct DownloadedCheck {
    /// The tree, every size, and the contents of everything except the dependencies.
    quick: Result<(), String>,
    /// The dependencies, hashed in the background (slow right after an install while Defender scans them).
    dependencies: Arc<OnceLock<Result<(), String>>>,
}

fn downloaded_message(reason: String) -> String {
    reason.replace("reinstall Helios AI", "download the harness again in Settings → Agent")
}

type DownloadedChecks = Mutex<HashMap<(PathBuf, String), Arc<DownloadedCheck>>>;

/// The checks of downloaded runtimes, by folder and digest. A failure is remembered as well, so a damaged runtime is not
/// hashed again for every chat; [`forget_downloaded`] clears that when the folder is rebuilt.
static DOWNLOADED_CHECKS: OnceLock<DownloadedChecks> = OnceLock::new();

/// Forgets what was checked in `root`, because the runtime there has just been (re)built.
pub(crate) fn forget_downloaded(root: &Path) {
    let checks = DOWNLOADED_CHECKS.get_or_init(|| Mutex::new(HashMap::new()));
    checks.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|(path, _), _| path.as_path() != root);
}

fn verify_downloaded(root: &Path, digest: &str) -> Result<(), String> {
    let checks = DOWNLOADED_CHECKS.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (root.to_path_buf(), digest.to_ascii_lowercase());
    let known = checks.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key).cloned();
    let check = match known {
        Some(check) => check,
        None => {
            let dependencies = Arc::new(OnceLock::new());
            let tree = check_tree(root, digest)
                .and_then(|tree| check_contents(&tree, |rel| !is_dependency(rel)).map(|()| tree));
            let quick = match tree {
                Ok(tree) => {
                    let (slot, dir) = (dependencies.clone(), root.to_path_buf());
                    let _ = std::thread::Builder::new().name("harness-verify-downloaded".into()).spawn(move || {
                        let result = check_contents(&tree, is_dependency);
                        if let Err(reason) = &result {
                            tracing::error!("{} ({})", downloaded_message(reason.clone()), dir.display());
                        }
                        let _ = slot.set(result);
                    });
                    Ok(())
                }
                Err(reason) => {
                    tracing::error!("{}", downloaded_message(reason.clone()));
                    Err(reason)
                }
            };
            let check = Arc::new(DownloadedCheck { quick, dependencies });
            checks.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key, check.clone());
            check
        }
    };
    check.quick.clone().map_err(downloaded_message)?;
    match check.dependencies.get() {
        Some(Err(reason)) => Err(downloaded_message(reason.clone())),
        _ => Ok(()),
    }
}

/// Records where the installer placed the bundled runtime (`<resources>/harness-runtime`), and
/// starts checking it in the background so the first chat waits for as little hashing as possible.
pub fn set_resource_root(path: PathBuf) {
    if RESOURCE_ROOT.set(path).is_ok() {
        if let Some(root) = installed_root() {
            let _ = std::thread::Builder::new().name("harness-verify".into()).spawn(move || {
                verify_dependencies(&root);
            });
        }
    }
}

/// The installed runtime directory, when one is present.
fn installed_root() -> Option<PathBuf> {
    let root = RESOURCE_ROOT.get()?;
    let root = dunce::canonicalize(root).unwrap_or_else(|_| root.clone());
    is_runtime_root(&root).then_some(root)
}

fn node_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["node.exe"]
    } else {
        &["node"]
    }
}

fn is_runtime_root(root: &Path) -> bool {
    root.join("dist").join("sidecar.js").is_file()
}

fn candidate_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(root) = RESOURCE_ROOT.get() {
        roots.push(dunce::canonicalize(root).unwrap_or_else(|_| root.clone()));
    }
    #[cfg(debug_assertions)]
    {
        let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("services").join("harness");
        roots.push(dunce::canonicalize(&dev).unwrap_or(dev));
    }
    roots
}

/// `v22.19.0` becomes `(22, 19, 0)`.
pub(crate) fn parse_node_version(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.trim().trim_start_matches('v').split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
    Some((major, minor, patch))
}

pub(crate) fn probe_node(node: &Path) -> Option<String> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(known) = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(node) {
        return Some(known.clone());
    }
    let mut command = std::process::Command::new(node);
    command.arg("--version").stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let version = command
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|v| parse_node_version(v).is_some());
    // Cache only positive probes so a transient spawn failure or installing Node while open recovers without restart.
    if let Some(ref found) = version {
        cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(node.to_path_buf(), found.clone());
    }
    version
}

/// Locate the runtime. `Err` carries the reason, in words a person can act on.
pub fn locate() -> Result<HarnessInstall, String> {
    locate_with_source().map(|(install, _)| install)
}

/// The harness downloaded from GitHub wins when it is present and intact; otherwise the copy that shipped with the app
/// (or, in development builds, the checkout) runs. A downloaded runtime that fails its check is never started.
pub fn locate_with_source() -> Result<(HarnessInstall, HarnessSource), String> {
    let path_var = std::env::var_os("PATH");
    let mut downloaded_failure = None;
    if let Some((root, record)) = downloaded() {
        match locate_in(std::slice::from_ref(&root), path_var.as_deref(), probe_node, |root| {
            verify_downloaded(root, &record.manifest_sha256)
        }) {
            Ok(install) => return Ok((install, HarnessSource::Downloaded)),
            Err(reason) => {
                tracing::warn!("The downloaded Helios harness is not usable ({reason}); trying the bundled one.");
                downloaded_failure = Some(reason);
            }
        }
    }
    let installed = installed_root();
    locate_in(&candidate_roots(), path_var.as_deref(), probe_node, |root| {
        // The installed runtime must be the one this build shipped; a checkout (debug builds) is the developer's own.
        match &installed {
            Some(installed) if installed == root => verify_installed(root),
            _ => Ok(()),
        }
    })
    .map(|install| {
        let source =
            if installed.as_ref() == Some(&install.root) { HarnessSource::Bundled } else { HarnessSource::Checkout };
        (install, source)
    })
    .map_err(|reason| downloaded_failure.unwrap_or(reason))
}

pub(crate) fn locate_in(
    roots: &[PathBuf],
    path_var: Option<&std::ffi::OsStr>,
    node_version: impl Fn(&Path) -> Option<String>,
    verify: impl Fn(&Path) -> Result<(), String>,
) -> Result<HarnessInstall, String> {
    let root = roots
        .iter()
        .find(|root| is_runtime_root(root))
        .ok_or_else(|| "The Helios harness is not installed with this build.".to_string())?;
    verify(root)?;
    // A Node.js shipped next to the harness wins; otherwise the user's own install on PATH.
    let bundled = node_names().iter().map(|name| root.join(name)).find(|path| path.is_file());
    let node = bundled
        .or_else(|| {
            let path_var = path_var?;
            std::env::split_paths(path_var)
                .flat_map(|dir| node_names().iter().map(move |name| dir.join(name)).collect::<Vec<_>>())
                .find(|candidate| candidate.is_file())
        })
        .ok_or_else(|| {
            format!(
                "Node.js {}.{} or newer is required for the Helios harness and was not found.",
                MIN_NODE.0, MIN_NODE.1
            )
        })?;
    let version = node_version(&node).ok_or_else(|| format!("Could not run Node.js at {}.", node.display()))?;
    match parse_node_version(&version) {
        Some(found) if found >= MIN_NODE => {}
        _ => {
            return Err(format!(
                "Node.js {version} is too old for the Helios harness; {}.{} or newer is required.",
                MIN_NODE.0, MIN_NODE.1
            ))
        }
    }
    Ok(HarnessInstall {
        node,
        entry: root.join("dist").join("sidecar.js"),
        skills: root.join("skills"),
        root: root.clone(),
        node_version: version,
    })
}

pub fn status() -> HarnessStatus {
    match locate_with_source() {
        Ok((install, source)) => {
            let node = install.node_version.trim_start_matches('v').to_string();
            let record = downloaded().filter(|_| source == HarnessSource::Downloaded).map(|(_, record)| record);
            let detail = match (&source, &record) {
                (HarnessSource::Downloaded, Some(record)) => format!(
                    "The Helios harness is ready: latest GitHub build {} (Node.js {node}).",
                    &record.commit[..7]
                ),
                (HarnessSource::Checkout, _) => {
                    format!("The Helios harness is ready: development checkout (Node.js {node}).")
                }
                _ => format!("The Helios harness is ready: bundled build (Node.js {node})."),
            };
            HarnessStatus {
                found: true,
                detail,
                node_version: Some(install.node_version),
                source: Some(source),
                commit: record.as_ref().map(|r| r.commit[..7].to_string()),
                harness_version: record.map(|r| r.version),
            }
        }
        Err(reason) => HarnessStatus {
            found: false,
            node_version: None,
            detail: format!("{reason} Chats use Prime until then."),
            source: None,
            commit: None,
            harness_version: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime(dir: &Path) -> PathBuf {
        let root = dir.join("harness-runtime");
        std::fs::create_dir_all(root.join("dist")).unwrap();
        std::fs::write(root.join("dist").join("sidecar.js"), "x").unwrap();
        root
    }

    #[test]
    fn parses_node_versions() {
        assert_eq!(parse_node_version("v22.19.0\n"), Some((22, 19, 0)));
        assert_eq!(parse_node_version("v24.15.0"), Some((24, 15, 0)));
        assert_eq!(parse_node_version("v23.0.0-nightly2024"), Some((23, 0, 0)));
        assert_eq!(parse_node_version("nonsense"), None);
        assert_eq!(parse_node_version("v22"), None);
    }

    #[test]
    fn a_bundled_node_wins_over_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = runtime(dir.path());
        let bundled = root.join(node_names()[0]);
        std::fs::write(&bundled, "x").unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::write(elsewhere.path().join(node_names()[0]), "x").unwrap();
        let found = locate_in(
            std::slice::from_ref(&root),
            Some(elsewhere.path().as_os_str()),
            |_| Some("v22.19.0".into()),
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(found.node, bundled);
        assert_eq!(found.entry, root.join("dist").join("sidecar.js"));
        assert_eq!(found.skills, root.join("skills"));
    }

    #[test]
    fn falls_back_to_node_on_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = runtime(dir.path());
        let bin = tempfile::tempdir().unwrap();
        let node = bin.path().join(node_names()[0]);
        std::fs::write(&node, "x").unwrap();
        let found = locate_in(&[root], Some(bin.path().as_os_str()), |_| Some("v24.0.0".into()), |_| Ok(())).unwrap();
        assert_eq!(found.node, node);
        assert_eq!(found.node_version, "v24.0.0");
    }

    #[test]
    fn reports_each_way_the_runtime_can_be_unusable() {
        let dir = tempfile::tempdir().unwrap();
        assert!(locate_in(&[dir.path().join("none")], None, |_| None, |_| Ok(()))
            .unwrap_err()
            .contains("not installed"));

        let root = runtime(dir.path());
        assert!(locate_in(std::slice::from_ref(&root), None, |_| None, |_| Ok(()))
            .unwrap_err()
            .contains("was not found"));

        let bin = tempfile::tempdir().unwrap();
        std::fs::write(bin.path().join(node_names()[0]), "x").unwrap();
        let path = bin.path().as_os_str();
        assert!(locate_in(std::slice::from_ref(&root), Some(path), |_| None, |_| Ok(()))
            .unwrap_err()
            .contains("Could not run"));
        let old =
            locate_in(std::slice::from_ref(&root), Some(path), |_| Some("v20.11.1".into()), |_| Ok(())).unwrap_err();
        assert!(old.contains("too old") && old.contains("22.19"), "{old}");
        assert!(locate_in(&[root], Some(path), |_| Some("v22.18.9".into()), |_| Ok(())).is_err());
    }

    #[test]
    fn a_runtime_that_fails_its_check_is_never_probed() {
        let dir = tempfile::tempdir().unwrap();
        let root = runtime(dir.path());
        std::fs::write(root.join(node_names()[0]), "x").unwrap();
        let probed = std::cell::Cell::new(false);
        let error = locate_in(
            std::slice::from_ref(&root),
            None,
            |_| {
                probed.set(true);
                Some("v24.0.0".into())
            },
            |_| Err("changed".into()),
        )
        .unwrap_err();
        assert_eq!(error, "changed");
        assert!(!probed.get(), "node --version must not run from an unverified runtime");
    }

    /// Write a manifest the way `scripts/harness-build.mjs` does and return its digest.
    fn stage(root: &Path, files: &[(&str, &[u8])]) -> String {
        let mut listed = serde_json::Map::new();
        for (rel, bytes) in files {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, bytes).unwrap();
            listed.insert(
                (*rel).to_string(),
                serde_json::json!({ "size": bytes.len(), "sha256": hex::encode(Sha256::digest(bytes)) }),
            );
        }
        let manifest = serde_json::to_vec(&serde_json::json!({ "version": 1, "files": listed })).unwrap();
        std::fs::write(root.join(RUNTIME_MANIFEST), &manifest).unwrap();
        hex::encode(Sha256::digest(&manifest))
    }

    const FILES: &[(&str, &[u8])] = &[
        ("node.exe", b"node binary"),
        ("dist/sidecar.js", b"// sidecar"),
        ("node_modules/dep/index.js", b"module.exports = 1;"),
    ];

    #[test]
    fn the_runtime_this_build_shipped_passes_its_check() {
        let dir = tempfile::tempdir().unwrap();
        let digest = stage(dir.path(), FILES);
        verify_runtime(dir.path(), &digest).unwrap();
        verify_runtime(dir.path(), &digest.to_ascii_uppercase()).unwrap();
    }

    #[test]
    fn a_failed_check_is_made_again_once_the_runtime_is_rebuilt() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("runtime");
        let digest = stage(&root, FILES);
        let sidecar = root.join("dist").join("sidecar.js");
        // Same size, different bytes: only the hash check can refuse it.
        std::fs::write(&sidecar, b"// damaged").unwrap();
        assert!(verify_downloaded(&root, &digest).is_err());

        std::fs::write(&sidecar, b"// sidecar").unwrap();
        assert!(verify_downloaded(&root, &digest).is_err(), "the failure is remembered until the folder is rebuilt");
        forget_downloaded(&root);
        assert!(verify_downloaded(&root, &digest).is_ok());
    }

    #[test]
    fn every_way_the_runtime_can_differ_from_the_build_is_refused() {
        let check = |change: &dyn Fn(&Path, &str) -> String, expect: &str| {
            let dir = tempfile::tempdir().unwrap();
            let digest = stage(dir.path(), FILES);
            let digest = change(dir.path(), &digest);
            let error = verify_runtime(dir.path(), &digest).unwrap_err();
            assert!(error.contains(expect), "{expect}: {error}");
            assert!(error.contains("reinstall"), "{error}");
        };
        // Another build's runtime, or a rewritten file list.
        check(&|_, _| "0".repeat(64), "not the one this build");
        check(
            &|root, digest| {
                std::fs::write(root.join(RUNTIME_MANIFEST), b"{}").unwrap();
                digest.to_string()
            },
            "not the one this build",
        );
        check(
            &|root, digest| {
                std::fs::remove_file(root.join(RUNTIME_MANIFEST)).unwrap();
                digest.to_string()
            },
            "missing",
        );
        // A changed byte at the same size, a different size, a removed file, an added library.
        check(
            &|root, digest| {
                std::fs::write(root.join("dist/sidecar.js"), b"// sidecaR").unwrap();
                digest.to_string()
            },
            "dist/sidecar.js was changed",
        );
        check(
            &|root, digest| {
                std::fs::write(root.join("node.exe"), b"node").unwrap();
                digest.to_string()
            },
            "node.exe has the wrong size",
        );
        check(
            &|root, digest| {
                std::fs::remove_file(root.join("node_modules/dep/index.js")).unwrap();
                digest.to_string()
            },
            "missing node_modules/dep/index.js",
        );
        check(
            &|root, digest| {
                std::fs::write(root.join("version.dll"), b"planted").unwrap();
                digest.to_string()
            },
            "unexpected file version.dll",
        );
        // A file list from a future format is not trusted even when its digest matches.
        check(
            &|root, _| {
                let manifest = br#"{"version":2,"files":{}}"#;
                std::fs::write(root.join(RUNTIME_MANIFEST), manifest).unwrap();
                hex::encode(Sha256::digest(manifest))
            },
            "version 2",
        );
    }

    #[test]
    fn what_helios_ships_is_hashed_before_start_and_dependencies_in_the_background() {
        let dir = tempfile::tempdir().unwrap();
        let digest = stage(dir.path(), FILES);
        // A same-size change to a dependency: the pre-start check passes, the background one does not.
        std::fs::write(dir.path().join("node_modules/dep/index.js"), b"module.exports = 2;").unwrap();
        let tree = check_tree(dir.path(), &digest).unwrap();
        check_contents(&tree, |rel| !is_dependency(rel)).unwrap();
        assert!(check_contents(&tree, is_dependency).unwrap_err().contains("node_modules/dep/index.js was changed"));
        // A same-size change to Node.js itself is caught before anything runs.
        std::fs::write(dir.path().join("node.exe"), b"node binarY").unwrap();
        assert!(check_contents(&tree, |rel| !is_dependency(rel)).unwrap_err().contains("node.exe was changed"));
    }

    #[test]
    fn a_link_inside_the_runtime_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let digest = stage(dir.path(), FILES);
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("evil.js"), b"x").unwrap();
        #[cfg(windows)]
        let linked =
            std::os::windows::fs::symlink_file(outside.path().join("evil.js"), dir.path().join("dist/evil.js"));
        #[cfg(not(windows))]
        let linked = std::os::unix::fs::symlink(outside.path().join("evil.js"), dir.path().join("dist/evil.js"));
        if linked.is_err() {
            // Creating links needs Developer Mode or elevation on Windows; nothing to check without one.
            return;
        }
        assert!(verify_runtime(dir.path(), &digest).unwrap_err().contains("is a link"));
    }
}
