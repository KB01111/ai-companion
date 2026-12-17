//! In-app updates from the project's GitHub releases (Preview pre-releases included).
//!
//! Nothing here runs unless the user asks: `check` only reads release metadata, and `install`
//! is a separate command the interface calls after an explicit confirmation. The installer is
//! downloaded over HTTPS from the project's own release assets, its SHA-256 must match the
//! release's `SHA256SUMS.txt`, and only then is it launched. Preview builds are not
//! code-signed, so this is an integrity check against the release, not publisher
//! authentication.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use specta::Type;
use tauri::{AppHandle, Manager};

use crate::error::{AppError, AppResult};

const REPO: &str = "KB01111/ai-companion";
const RELEASES_URL: &str = "https://api.github.com/repos/KB01111/ai-companion/releases?per_page=15";
const ASSETS_URL: &str = "https://api.github.com/repos/KB01111/ai-companion/releases/assets";
static INSTALL_SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
const MAX_INSTALLER_BYTES: u64 = 600 * 1024 * 1024;
const MAX_NOTES_CHARS: usize = 2000;

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GithubUpdateStatus {
    pub available: bool,
    pub release_identity: Option<String>,
    pub version: Option<String>,
    pub notes: Option<String>,
    pub message: String,
}

#[derive(Debug, Deserialize)]
struct Release {
    id: u64,
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Debug, Clone, Deserialize)]
struct Asset {
    id: u64,
    name: String,
}

impl Asset {
    async fn download(&self, client: &reqwest::Client, failure: &str) -> AppResult<reqwest::Response> {
        // Download by ID: an asset with the same filename can replace this one after the check.
        let response = client
            .get(format!("{ASSETS_URL}/{}", self.id))
            .header("Accept", "application/octet-stream")
            .send()
            .await
            .map_err(|_| AppError::Internal(failure.into()))?;
        if matches!(response.status(), reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::GONE) {
            return Err(reviewed_release_unavailable());
        }
        response.error_for_status().map_err(|_| AppError::Internal(failure.into()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Nsis,
    Msi,
}

impl Kind {
    fn suffix(self) -> &'static str {
        match self {
            Kind::Nsis => ".exe",
            Kind::Msi => ".msi",
        }
    }
}

struct Candidate {
    identity: String,
    kind: Kind,
    version: semver::Version,
    notes: Option<String>,
    installer: Asset,
    sums: Asset,
}

fn client() -> AppResult<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent("Helios-AI-Updater")
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(900))
        .build()
        .map_err(|_| AppError::Internal("The update client could not be created.".into()))
}

/// The newest non-draft release that is newer than `current` and carries an installer of `kind`
/// plus its checksum file. Pre-releases count: Preview is the only channel there is.
fn pick(releases: Vec<Release>, current: &semver::Version, kind: Kind, reviewed: Option<&str>) -> Option<Candidate> {
    releases
        .into_iter()
        .filter(|r| !r.draft)
        .filter_map(|r| {
            let version = semver::Version::parse(r.tag_name.trim_start_matches('v')).ok()?;
            if &version <= current {
                return None;
            }
            let installer = r.assets.iter().find(|a| {
                let n = a.name.to_ascii_lowercase();
                n.ends_with(kind.suffix()) && (kind == Kind::Msi || n.contains("setup"))
            })?;
            let sums = r.assets.iter().find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"))?;
            let identity = format!("{}:{}:{}:{}", r.id, r.tag_name, installer.id, sums.id);
            if reviewed.is_some_and(|reviewed| reviewed != identity) {
                return None;
            }
            Some(Candidate {
                identity,
                kind,
                version,
                notes: r.body.map(|b| b.chars().take(MAX_NOTES_CHARS).collect()),
                installer: installer.clone(),
                sums: sums.clone(),
            })
        })
        .max_by(|a, b| a.version.cmp(&b.version))
}

/// `<hex>  <file name>` lines, as written by the release workflow.
fn expected_hash(sums: &str, file: &str) -> Option<String> {
    let mut entries = sums.lines().filter_map(|line| {
        let (hash, name) = line.split_once(char::is_whitespace)?;
        (hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| (hash, name.trim().trim_start_matches('*')))
    });
    entries
        .clone()
        .find(|(_, name)| *name == file)
        // GitHub uploaded older manifests' "Helios AI_" installers as "Helios.AI_".
        .or_else(|| {
            let suffix = file.strip_prefix("Helios.AI_")?;
            entries.find(|(_, name)| name.strip_prefix("Helios AI_") == Some(suffix))
        })
        .map(|(hash, _)| hash.to_ascii_lowercase())
}

fn kind_for_install() -> AppResult<Kind> {
    #[cfg(windows)]
    if let Some(kind) = registered_install_kind() {
        return Ok(kind);
    }
    Err(AppError::NotConfigured(
        "This copy does not match a registered Windows installation. Install an update manually from GitHub.".into(),
    ))
}

#[cfg(windows)]
fn registered_install_kind() -> Option<Kind> {
    use winreg::{enums::*, RegKey};

    const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let matches_location = |key: &RegKey| {
        key.get_value::<String, _>("InstallLocation")
            .ok()
            .filter(|path| !path.is_empty())
            .and_then(|path| std::path::Path::new(path.trim_matches('"')).canonicalize().ok())
            .is_some_and(|path| exe.parent() == Some(path.as_path()))
    };

    for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
        let access = KEY_READ | view;
        let user = RegKey::predef(HKEY_CURRENT_USER);
        if user
            .open_subkey_with_flags(format!(r"{UNINSTALL}\AI Companion"), access)
            .is_ok_and(|key| matches_location(&key))
        {
            return Some(Kind::Nsis);
        }
        let machine = RegKey::predef(HKEY_LOCAL_MACHINE);
        if let Ok(keys) = machine.open_subkey_with_flags(UNINSTALL, access) {
            for name in keys.enum_keys().flatten() {
                let Ok(key) = keys.open_subkey_with_flags(name, access) else { continue };
                if key.get_value::<u32, _>("WindowsInstaller").ok() == Some(1)
                    && key
                        .get_value::<String, _>("DisplayName")
                        .is_ok_and(|name| name == "Helios AI" || name == "AI Companion")
                    && matches_location(&key)
                {
                    return Some(Kind::Msi);
                }
            }
        }
    }
    None
}

async fn candidate(client: &reqwest::Client, reviewed: Option<&str>) -> AppResult<Option<Candidate>> {
    let kind = kind_for_install()?;
    let current = semver::Version::parse(env!("CARGO_PKG_VERSION"))
        .map_err(|_| AppError::Internal("The running version is not a valid version number.".into()))?;
    let response =
        client.get(RELEASES_URL).header("Accept", "application/vnd.github+json").send().await.map_err(|_| {
            AppError::Internal("GitHub could not be reached. Check your connection and try again.".into())
        })?;
    if !response.status().is_success() {
        return Err(AppError::Internal(format!("GitHub returned {} while looking for updates.", response.status())));
    }
    let releases: Vec<Release> =
        response.json().await.map_err(|_| AppError::Internal("GitHub returned an unreadable release list.".into()))?;
    Ok(pick(releases, &current, kind, reviewed))
}

pub async fn check() -> AppResult<GithubUpdateStatus> {
    Ok(match candidate(&client()?, None).await? {
        Some(c) => GithubUpdateStatus {
            available: true,
            release_identity: Some(c.identity),
            message: format!("Version {} is available.", c.version),
            version: Some(c.version.to_string()),
            notes: c.notes.filter(|n| !n.trim().is_empty()),
        },
        None => GithubUpdateStatus {
            available: false,
            release_identity: None,
            version: None,
            notes: None,
            message: "You are on the latest release.".into(),
        },
    })
}

fn reviewed_release_unavailable() -> AppError {
    AppError::NotFound(
        "The reviewed release is no longer available. Check GitHub for updates and confirm again.".into(),
    )
}

/// Download, verify and launch the installer, then end this process so it can replace the app.
/// The caller must already have confirmed with the user and made sure nothing is unsaved.
pub async fn install(app: &AppHandle, release_identity: &str) -> AppResult<()> {
    let slot = INSTALL_SLOT
        .try_acquire()
        .map_err(|_| AppError::InvalidInput("An update installation is already in progress.".into()))?;
    let client = client()?;
    let Some(c) = candidate(&client, Some(release_identity)).await? else {
        return Err(reviewed_release_unavailable());
    };
    let sums = c
        .sums
        .download(&client, "The release checksums could not be downloaded.")
        .await?
        .text()
        .await
        .map_err(|_| AppError::Internal("The release checksums could not be read.".into()))?;
    let expected = expected_hash(&sums, &c.installer.name)
        .ok_or_else(|| AppError::Security("The release checksums do not list the installer.".into()))?;

    let dir = app
        .path()
        .app_cache_dir()
        .map_err(|_| AppError::Io("The update folder could not be located.".into()))?
        .join("updates");
    std::fs::create_dir_all(&dir)?;
    // Old downloads are never reused: every install starts from a clean folder.
    for entry in std::fs::read_dir(&dir)?.flatten() {
        let _ = std::fs::remove_file(entry.path());
    }
    let path = dir.join(format!("helios-update{}", c.kind.suffix()));

    let mut response = c.installer.download(&client, "The update could not be downloaded.").await?;
    if response.content_length().is_some_and(|n| n > MAX_INSTALLER_BYTES) {
        return Err(AppError::Security("The update installer is larger than expected.".into()));
    }
    let mut file = std::fs::File::create(&path)?;
    let mut hasher = Sha256::new();
    let mut size = 0u64;
    {
        use std::io::Write;
        while let Some(chunk) =
            response.chunk().await.map_err(|_| AppError::Internal("The update download was interrupted.".into()))?
        {
            size += chunk.len() as u64;
            if size > MAX_INSTALLER_BYTES {
                drop(file);
                let _ = std::fs::remove_file(&path);
                return Err(AppError::Security("The update installer is larger than expected.".into()));
            }
            hasher.update(&chunk);
            file.write_all(&chunk)?;
        }
        file.flush()?;
    }
    drop(file);
    if hex::encode(hasher.finalize()) != expected {
        let _ = std::fs::remove_file(&path);
        return Err(AppError::Security(
            "The downloaded update does not match the release checksum, so it was discarded.".into(),
        ));
    }

    let runtime = app.state::<crate::agent::runtime::AgentRuntime>();
    runtime.prepare_exit().await?;
    if let Err(error) = launch(&path) {
        runtime.resume_after_failed_exit();
        return Err(error);
    }
    tracing::info!("update installer from {REPO} {} launched; exiting", c.version);
    // Keep other invocations out of the download folder until the process exits.
    slot.forget();
    app.exit(0);
    Ok(())
}

fn launch(path: &std::path::Path) -> AppResult<()> {
    use std::process::Command;
    let mut command = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("msi")) {
        let mut c = Command::new("msiexec");
        c.arg("/i").arg(path).args(["/passive", "AUTOLAUNCHAPP=1"]);
        c
    } else {
        // /P passive progress, /UPDATE keeps settings, /R relaunches the app afterwards.
        let mut c = Command::new(path);
        c.args(["/P", "/UPDATE", "/R"]);
        c
    };
    command.spawn().map(|_| ()).map_err(|_| AppError::Io("The update installer could not be started.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, draft: bool, assets: &[&str]) -> Release {
        Release {
            id: 1,
            tag_name: tag.into(),
            draft,
            body: None,
            assets: assets.iter().enumerate().map(|(i, n)| Asset { id: i as u64 + 1, name: (*n).into() }).collect(),
        }
    }

    const FULL: [&str; 3] = ["Helios AI_9.9.9_x64-setup.exe", "Helios AI_9.9.9_x64_en-US.msi", "SHA256SUMS.txt"];

    #[test]
    fn picks_the_newest_newer_release_and_skips_drafts_and_older() {
        let current = semver::Version::parse("0.3.18").unwrap();
        let picked = pick(
            vec![
                release("v0.3.19", false, &FULL),
                release("v0.4.0", true, &FULL),
                release("v0.3.20", false, &FULL),
                release("v0.3.18", false, &FULL),
            ],
            &current,
            Kind::Nsis,
            None,
        )
        .unwrap();
        assert_eq!(picked.version.to_string(), "0.3.20");
        assert!(picked.installer.name.ends_with("-setup.exe"));
        assert_eq!(picked.sums.name, "SHA256SUMS.txt");
    }

    #[test]
    fn needs_the_installer_and_its_checksums() {
        let current = semver::Version::parse("0.3.18").unwrap();
        assert!(
            pick(vec![release("v0.3.19", false, &["Helios AI_x64-setup.exe"])], &current, Kind::Nsis, None).is_none()
        );
        assert!(pick(vec![release("v0.3.19", false, &FULL)], &current, Kind::Msi, None)
            .unwrap()
            .installer
            .name
            .ends_with(".msi"));
    }

    #[test]
    fn reads_the_expected_hash_for_one_file() {
        let h = "A".repeat(64);
        let sums = format!("{h}  Helios AI_9.9.9_x64-setup.exe\n{}  other.msi\n", "b".repeat(64));
        assert_eq!(expected_hash(&sums, "Helios AI_9.9.9_x64-setup.exe"), Some("a".repeat(64)));
        assert_eq!(expected_hash(&sums, "missing.exe"), None);
        assert_eq!(expected_hash("short  file.exe", "file.exe"), None);
    }

    #[test]
    fn matches_legacy_manifest_names_for_both_installers_and_prefers_the_uploaded_name() {
        for legacy in &FULL[..2] {
            let uploaded = legacy.replace(' ', ".");
            let legacy_hash = "a".repeat(64);
            let uploaded_hash = "b".repeat(64);
            let old_manifest = format!("{legacy_hash}  {legacy}\r\n");
            assert_eq!(expected_hash(&old_manifest, &uploaded), Some(legacy_hash));
            let new_manifest = format!("{old_manifest}{uploaded_hash}  {uploaded}\n");
            assert_eq!(expected_hash(&new_manifest, &uploaded), Some(uploaded_hash));
        }
    }

    #[test]
    fn installs_only_the_reviewed_release_and_rejects_replaced_assets_and_drafts() {
        let current = semver::Version::parse("0.3.18").unwrap();
        let reviewed = pick(vec![release("v0.3.19", false, &FULL)], &current, Kind::Nsis, None).unwrap();
        let select = |releases| pick(releases, &current, Kind::Nsis, Some(&reviewed.identity));
        assert_eq!(
            select(vec![release("v0.3.20", false, &FULL), release("v0.3.19", false, &FULL)]).unwrap().version,
            reviewed.version
        );
        let mut replaced = release("v0.3.19", false, &FULL);
        replaced.assets[0].id += 10;
        assert!(select(vec![replaced, release("v0.3.20", false, &FULL)]).is_none());
        assert!(select(vec![release("v0.3.19", true, &FULL)]).is_none());
    }
}
