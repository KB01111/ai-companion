//! Finding the harness runtime: a Node.js executable and the built sidecar.
//!
//! Only fixed places are searched (the installed resource directory, and in debug builds the
//! repository checkout), so settings never hold a free-form executable path.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use serde::Serialize;
use specta::Type;

/// The harness uses `node:sqlite` and the permission model, available from this Node release.
pub const MIN_NODE: (u32, u32, u32) = (22, 19, 0);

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

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessStatus {
    pub found: bool,
    pub node_version: Option<String>,
    pub detail: String,
}

static RESOURCE_ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Records where the installer placed the bundled runtime (`<resources>/harness-runtime`).
pub fn set_resource_root(path: PathBuf) {
    let _ = RESOURCE_ROOT.set(path);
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

fn probe_node(node: &Path) -> Option<String> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(known) = cache.lock().unwrap().get(node) {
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
        cache.lock().unwrap().insert(node.to_path_buf(), found.clone());
    }
    version
}

/// Locate the runtime. `Err` carries the reason, in words a person can act on.
pub fn locate() -> Result<HarnessInstall, String> {
    locate_in(&candidate_roots(), std::env::var_os("PATH").as_deref(), probe_node)
}

pub(crate) fn locate_in(
    roots: &[PathBuf],
    path_var: Option<&std::ffi::OsStr>,
    node_version: impl Fn(&Path) -> Option<String>,
) -> Result<HarnessInstall, String> {
    let root = roots
        .iter()
        .find(|root| is_runtime_root(root))
        .ok_or_else(|| "The Helios harness is not installed with this build.".to_string())?;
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
    match locate() {
        Ok(install) => HarnessStatus {
            found: true,
            detail: format!("The Helios harness is ready (Node.js {}).", install.node_version.trim_start_matches('v')),
            node_version: Some(install.node_version),
        },
        Err(reason) => {
            HarnessStatus { found: false, node_version: None, detail: format!("{reason} Chats use Prime until then.") }
        }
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
        let found =
            locate_in(std::slice::from_ref(&root), Some(elsewhere.path().as_os_str()), |_| Some("v22.19.0".into()))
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
        let found = locate_in(&[root], Some(bin.path().as_os_str()), |_| Some("v24.0.0".into())).unwrap();
        assert_eq!(found.node, node);
        assert_eq!(found.node_version, "v24.0.0");
    }

    #[test]
    fn reports_each_way_the_runtime_can_be_unusable() {
        let dir = tempfile::tempdir().unwrap();
        assert!(locate_in(&[dir.path().join("none")], None, |_| None).unwrap_err().contains("not installed"));

        let root = runtime(dir.path());
        assert!(locate_in(std::slice::from_ref(&root), None, |_| None).unwrap_err().contains("was not found"));

        let bin = tempfile::tempdir().unwrap();
        std::fs::write(bin.path().join(node_names()[0]), "x").unwrap();
        let path = bin.path().as_os_str();
        assert!(locate_in(std::slice::from_ref(&root), Some(path), |_| None).unwrap_err().contains("Could not run"));
        let old = locate_in(std::slice::from_ref(&root), Some(path), |_| Some("v20.11.1".into())).unwrap_err();
        assert!(old.contains("too old") && old.contains("22.19"), "{old}");
        assert!(locate_in(&[root], Some(path), |_| Some("v22.18.9".into())).is_err());
    }
}
