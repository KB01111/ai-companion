//! Optional third-party computer-use drivers: agent-desktop and Cua Driver for native apps,
//! agent-browser for web pages.
//!
//! Each driver is a pinned, hash-verified release binary installed only when the user asks. It
//! runs as a local MCP server with its own private home folder (so its state, caches and settings
//! never mix with the user's), inside a Job Object that dies with the run. The model only ever
//! sees a curated subset of each driver's tools, described by us, with argument rules applied
//! before anything reaches the driver (see `catalog`).
use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::{Path, PathBuf},
};

pub mod catalog;
pub mod install;
pub mod session;
pub mod tool;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum DriverId {
    AgentDesktop,
    CuaDriver,
    AgentBrowser,
}

impl DriverId {
    pub const ALL: [DriverId; 3] = [DriverId::AgentDesktop, DriverId::CuaDriver, DriverId::AgentBrowser];
    pub fn key(self) -> &'static str {
        match self {
            DriverId::AgentDesktop => "agent-desktop",
            DriverId::CuaDriver => "cua-driver",
            DriverId::AgentBrowser => "agent-browser",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            DriverId::AgentDesktop => "agent-desktop",
            DriverId::CuaDriver => "Cua Driver",
            DriverId::AgentBrowser => "agent-browser",
        }
    }
}

#[derive(Debug, Deserialize)]
pub enum ArchiveFormat {
    #[serde(rename = "tar.gz")]
    TarGz,
    #[serde(rename = "zip")]
    Zip,
    /// The download is the executable itself.
    #[serde(rename = "exe")]
    Exe,
}

#[derive(Debug, Deserialize)]
pub struct FileHash {
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Deserialize)]
pub struct DriverManifest {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub format: ArchiveFormat,
    pub license: String,
    pub source: String,
    pub executable: String,
    pub args: Vec<String>,
    pub files: BTreeMap<String, FileHash>,
}

fn manifests() -> &'static BTreeMap<String, DriverManifest> {
    static M: std::sync::LazyLock<BTreeMap<String, DriverManifest>> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("../../../computer-drivers.lock.json")).expect("pinned computer-use drivers")
    });
    &M
}

pub fn manifest(id: DriverId) -> &'static DriverManifest {
    manifests().get(id.key()).expect("every driver is pinned")
}

fn root(profile: &Path) -> PathBuf {
    profile.join("computer-drivers")
}

/// Where the verified files of the pinned version live.
pub fn location(profile: &Path, id: DriverId) -> PathBuf {
    root(profile).join(id.key()).join(&manifest(id).version)
}

/// The driver's private home: its USERPROFILE, APPDATA, LOCALAPPDATA and TEMP all point here.
pub fn home(profile: &Path, id: DriverId) -> PathBuf {
    root(profile).join(id.key()).join("home")
}

/// The complete environment a driver process gets. Nothing else is inherited: no PATH, no user
/// profile, no credentials from the app's own environment.
pub fn environment(profile: &Path, id: DriverId) -> AppResult<Vec<(OsString, OsString)>> {
    let home = home(profile, id);
    let (roaming, local, temp) = (home.join("AppData/Roaming"), home.join("AppData/Local"), home.join("Temp"));
    for dir in [&home, &roaming, &local, &temp] {
        std::fs::create_dir_all(dir)?;
        super::runtime::safe(dir)?;
    }
    let mut env: Vec<(OsString, OsString)> = Vec::new();
    for name in ["SystemRoot", "windir", "SystemDrive", "PROCESSOR_ARCHITECTURE", "NUMBER_OF_PROCESSORS"] {
        if let Some(value) = std::env::var_os(name) {
            env.push((name.into(), value));
        }
    }
    env.push(("USERPROFILE".into(), home.clone().into()));
    env.push(("APPDATA".into(), roaming.into()));
    env.push(("LOCALAPPDATA".into(), local.into()));
    env.push(("TEMP".into(), temp.clone().into()));
    env.push(("TMP".into(), temp.into()));
    if id == DriverId::AgentBrowser {
        // agent-browser drives the app's own pinned Chrome for Testing in a throwaway profile; it
        // never downloads a browser or attaches to the user's Chrome.
        let chrome = super::runtime::location(profile).join("chrome-win64/chrome.exe");
        if !chrome.is_file() {
            return Err(AppError::NotConfigured(
                "agent-browser needs the browser runtime. Install it under Settings > Agent > Computer use first."
                    .into(),
            ));
        }
        env.push(("AGENT_BROWSER_EXECUTABLE_PATH".into(), chrome.into()));
    }
    Ok(env)
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DriverStatus {
    pub id: DriverId,
    pub label: String,
    pub version: String,
    pub license: String,
    pub source: String,
    pub download_bytes: u64,
    pub installed: bool,
}

/// Cheap status for the settings page. Presence only; every launch re-verifies hashes.
pub fn status(profile: &Path) -> Vec<DriverStatus> {
    DriverId::ALL
        .into_iter()
        .map(|id| {
            let m = manifest(id);
            DriverStatus {
                id,
                label: id.label().into(),
                version: m.version.clone(),
                license: m.license.clone(),
                source: m.source.clone(),
                download_bytes: m.size,
                installed: location(profile, id).join(&m.executable).is_file(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_driver_is_pinned_to_a_github_release_with_hashed_files() {
        for id in DriverId::ALL {
            let m = manifest(id);
            let url = url::Url::parse(&m.url).unwrap();
            assert_eq!((url.scheme(), url.host_str()), ("https", Some("github.com")), "{}", id.key());
            assert_eq!(m.sha256.len(), 64);
            assert!(m.files.contains_key(&m.executable), "{} executable is hashed", id.key());
            for (name, file) in &m.files {
                crate::analysis::runtime::safe_relative(name).unwrap();
                assert_eq!(file.sha256.len(), 64);
                assert!(file.size > 0);
            }
            assert_eq!(m.args, ["mcp"]);
        }
    }

    #[test]
    fn drivers_get_a_private_home_and_no_inherited_environment() {
        let profile = tempfile::tempdir().unwrap();
        let env = environment(profile.path(), DriverId::AgentDesktop).unwrap();
        let get = |k: &str| env.iter().find(|(name, _)| name == k).map(|(_, v)| PathBuf::from(v));
        assert_eq!(get("USERPROFILE").unwrap(), home(profile.path(), DriverId::AgentDesktop));
        assert!(get("LOCALAPPDATA").unwrap().starts_with(home(profile.path(), DriverId::AgentDesktop)));
        assert!(get("PATH").is_none());
        // The browser driver refuses to start without the app's own browser runtime.
        assert!(matches!(environment(profile.path(), DriverId::AgentBrowser), Err(AppError::NotConfigured(_))));
    }
}
