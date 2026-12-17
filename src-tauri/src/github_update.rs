//! In-app updates from the project's GitHub releases (Preview pre-releases included).
//!
//! Nothing here runs unless the user asks: `check` only reads release metadata, and `install`
//! is a separate command the interface calls after an explicit confirmation. The installer is
//! downloaded over HTTPS from the project's own release assets, its SHA-256 must match the
//! release's `SHA256SUMS.txt`, and only then is it launched. Preview builds are not
//! code-signed, so this is an integrity check against the release, not publisher
//! authentication.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use specta::Type;
use tauri::{AppHandle, Manager};

use crate::error::{AppError, AppResult};

const REPO: &str = "KB01111/ai-companion";
const RELEASES_URL: &str = "https://api.github.com/repos/KB01111/ai-companion/releases?per_page=15";
const ASSET_PREFIX: &str = "https://github.com/KB01111/ai-companion/releases/download/";
const MAX_INSTALLER_BYTES: u64 = 600 * 1024 * 1024;
const MAX_NOTES_CHARS: usize = 2000;

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GithubUpdateStatus {
    pub available: bool,
    pub version: Option<String>,
    pub notes: Option<String>,
    pub message: String,
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Debug, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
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
fn pick(releases: Vec<Release>, current: &semver::Version, kind: Kind) -> Option<Candidate> {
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
            Some(Candidate {
                version,
                notes: r.body.map(|b| b.chars().take(MAX_NOTES_CHARS).collect()),
                installer: Asset {
                    name: installer.name.clone(),
                    browser_download_url: installer.browser_download_url.clone(),
                },
                sums: Asset { name: sums.name.clone(), browser_download_url: sums.browser_download_url.clone() },
            })
        })
        .max_by(|a, b| a.version.cmp(&b.version))
}

/// `<hex>  <file name>` lines, as written by the release workflow.
fn expected_hash(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, name) = line.split_once(char::is_whitespace)?;
        (name.trim().trim_start_matches('*') == file && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

fn kind_for_install() -> Kind {
    // A per-user (NSIS) install lives under %LOCALAPPDATA%; anything else came from the MSI.
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let exe = std::env::current_exe().ok();
    match (local, exe) {
        (Some(local), Some(exe)) if exe.starts_with(&local) => Kind::Nsis,
        (None, _) | (_, None) => Kind::Nsis,
        _ => Kind::Msi,
    }
}

async fn candidate(client: &reqwest::Client) -> AppResult<Option<Candidate>> {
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
    Ok(pick(releases, &current, kind_for_install()))
}

pub async fn check() -> AppResult<GithubUpdateStatus> {
    Ok(match candidate(&client()?).await? {
        Some(c) => GithubUpdateStatus {
            available: true,
            message: format!("Version {} is available.", c.version),
            version: Some(c.version.to_string()),
            notes: c.notes.filter(|n| !n.trim().is_empty()),
        },
        None => GithubUpdateStatus {
            available: false,
            version: None,
            notes: None,
            message: "You are on the latest release.".into(),
        },
    })
}

fn allowed(url: &str) -> bool {
    url.starts_with(ASSET_PREFIX)
}

async fn download_text(client: &reqwest::Client, url: &str) -> AppResult<String> {
    let response = client
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|_| AppError::Internal("The release checksums could not be downloaded.".into()))?;
    response.text().await.map_err(|_| AppError::Internal("The release checksums could not be read.".into()))
}

/// Download, verify and launch the installer, then end this process so it can replace the app.
/// The caller must already have confirmed with the user and made sure nothing is unsaved.
pub async fn install(app: &AppHandle) -> AppResult<()> {
    let client = client()?;
    let Some(c) = candidate(&client).await? else {
        return Err(AppError::NotFound("There is no newer release to install.".into()));
    };
    if !allowed(&c.installer.browser_download_url) || !allowed(&c.sums.browser_download_url) {
        return Err(AppError::Security("The release assets are not hosted by the project's GitHub releases.".into()));
    }
    let sums = download_text(&client, &c.sums.browser_download_url).await?;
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
    let path = dir.join(&c.installer.name);

    let mut response = client
        .get(&c.installer.browser_download_url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|_| AppError::Internal("The update could not be downloaded.".into()))?;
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
    app.exit(0);
    Ok(())
}

fn launch(path: &std::path::Path) -> AppResult<()> {
    use std::process::Command;
    let mut command = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("msi")) {
        let mut c = Command::new("msiexec");
        c.arg("/i").arg(path).arg("/passive");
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
            tag_name: tag.into(),
            draft,
            body: None,
            assets: assets
                .iter()
                .map(|n| Asset { name: (*n).into(), browser_download_url: format!("{ASSET_PREFIX}{tag}/{n}") })
                .collect(),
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
        )
        .unwrap();
        assert_eq!(picked.version.to_string(), "0.3.20");
        assert!(picked.installer.name.ends_with("-setup.exe"));
        assert_eq!(picked.sums.name, "SHA256SUMS.txt");
    }

    #[test]
    fn needs_the_installer_and_its_checksums() {
        let current = semver::Version::parse("0.3.18").unwrap();
        assert!(pick(vec![release("v0.3.19", false, &["Helios AI_x64-setup.exe"])], &current, Kind::Nsis).is_none());
        assert!(pick(vec![release("v0.3.19", false, &FULL)], &current, Kind::Msi)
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
    fn only_the_projects_release_assets_are_allowed() {
        assert!(allowed("https://github.com/KB01111/ai-companion/releases/download/v1/x.exe"));
        assert!(!allowed("https://github.com/evil/ai-companion/releases/download/v1/x.exe"));
        assert!(!allowed("http://github.com/KB01111/ai-companion/releases/download/v1/x.exe"));
    }
}
