//! One-click install of the latest Helios harness from GitHub.
//!
//! [`KB01111/helios-piharness`](https://github.com/KB01111/helios-piharness) is the main agent
//! harness. The app ships a pinned copy, and this module lets the user replace it with the newest
//! commit of the default branch, in one click and without anything else installed:
//!
//! 1. resolve the newest commit and download its source archive (fixed GitHub hosts only, no redirects);
//! 2. unpack it safely, then add the Helios embedding layer (the stdin/stdout sidecar) unless the
//!    upstream tree already carries it;
//! 3. build it with `npm ci` and `npm run build`, using the Node.js on `PATH` or, on Windows, a pinned and
//!    checksum-verified Node.js that is downloaded once;
//! 4. stage a self-contained runtime exactly like `scripts/harness-build.mjs`, list every file with its
//!    SHA-256, and start the sidecar once to prove it speaks this app's protocol;
//! 5. only then switch `current.json` over to it. A failed or cancelled install leaves the previous
//!    runtime (or the bundled one) in place.
//!
//! Each build has its own directory in `<profile>/harness-runtime/`; `locate.rs` verifies it against the
//! manifest digest recorded in `current.json` before it ever runs.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{BufReader, Read, Write},
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use specta::Type;
use tokio::io::{AsyncBufReadExt, AsyncReadExt};
use tokio_util::sync::CancellationToken;

use super::{locate, protocol};

/// The repository the harness comes from.
pub const REPO: &str = "KB01111/helios-piharness";
const API_HOST: &str = "api.github.com";
const ARCHIVE_HOST: &str = "codeload.github.com";
const NODE_HOST: &str = "nodejs.org";

/// Node.js used to build when none is installed (Windows). Pinned and checked against these digests, which come from
/// <https://nodejs.org/dist/v22.23.5/SHASUMS256.txt>.
const NODE_VERSION: &str = "22.23.5";
const NODE_ZIP_X64_SHA256: &str = "4a191082e9706866830379d577d2cc8a50c776fcd9436a8d061b063ed0d9a0e3";
const NODE_ZIP_ARM64_SHA256: &str = "c1856817f611738c77534efbff8a5a17990593eab24046bc8d2c23a77a160d13";

const MAX_SOURCE_ARCHIVE_BYTES: u64 = 150 << 20;
const MAX_NODE_ARCHIVE_BYTES: u64 = 120 << 20;
const MAX_UNPACKED_BYTES: u64 = 600 << 20;
const MAX_FILES: usize = 40_000;
const BUILD_STEP_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const SMOKE_TIMEOUT: Duration = Duration::from_secs(90);
const CURRENT_FILE: &str = "current.json";
const MANIFEST_FILE: &str = "runtime-manifest.json";
const COMMIT_DIR_LEN: usize = 12;
const BUILD_SUFFIX_LEN: usize = 12;

/// The Helios embedding layer: the sidecar entry point and its protocol, session and host-tool bridge. They are
/// the vendored sources, so the installed build can never drift from what the tests exercise.
const EMBED_FILES: &[(&str, &str)] = &[
    ("src/sidecar.ts", include_str!("../../../../services/harness/src/sidecar.ts")),
    ("src/embedded/framing.ts", include_str!("../../../../services/harness/src/embedded/framing.ts")),
    ("src/embedded/host-tools.ts", include_str!("../../../../services/harness/src/embedded/host-tools.ts")),
    ("src/embedded/protocol.ts", include_str!("../../../../services/harness/src/embedded/protocol.ts")),
    ("src/embedded/session.ts", include_str!("../../../../services/harness/src/embedded/session.ts")),
    ("src/runtime/custom-provider.ts", include_str!("../../../../services/harness/src/runtime/custom-provider.ts")),
];
/// The small hooks the embedding layer needs inside upstream files (extra host tool packs, the custom provider,
/// the thinking level, read-only subagents). Regenerate it with `pnpm harness:embed-patch` after changing them.
const EMBED_PATCH: &str = include_str!("../../../harness-embed/helios-embed.patch");

// ---------------------------------------------------------------------------------------------------------------
// What is installed
// ---------------------------------------------------------------------------------------------------------------

/// `<profile>/harness-runtime/current.json`: which downloaded runtime is active and the digest it must match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InstalledRuntime {
    /// The full 40-character commit the runtime was built from.
    pub commit: String,
    /// `version` from the harness's `package.json`.
    pub version: String,
    /// The Node.js version staged next to the sidecar.
    pub node: String,
    /// SHA-256 of `runtime-manifest.json`, the file list the runtime is checked against before it starts.
    pub manifest_sha256: String,
    /// Whether the Helios embedding layer was added to the upstream sources.
    pub embedded: bool,
    /// Builds before this field was added used the short commit as their directory name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    build_dir: Option<String>,
}

fn is_commit(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn runtimes_dir(profile: &Path) -> PathBuf {
    profile.join("harness-runtime")
}

fn is_build_dir(name: &str) -> bool {
    let (commit, suffix) = name.split_once('-').map_or((name, None), |(commit, suffix)| (commit, Some(suffix)));
    commit.len() == COMMIT_DIR_LEN
        && commit.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && suffix.is_none_or(|suffix| {
            suffix.len() == BUILD_SUFFIX_LEN && suffix.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
}

/// The active downloaded runtime: its directory and what `current.json` says about it. `None` when nothing has been
/// downloaded (or the record is unusable, in which case the bundled runtime is used).
pub fn current(profile: &Path) -> Option<(PathBuf, InstalledRuntime)> {
    let file = runtimes_dir(profile).join(CURRENT_FILE);
    if fs::metadata(&file).ok()?.len() > 64 * 1024 {
        return None;
    }
    let installed: InstalledRuntime = serde_json::from_slice(&fs::read(&file).ok()?).ok()?;
    if !is_commit(&installed.commit) || installed.manifest_sha256.len() != 64 {
        return None;
    }
    let prefix = &installed.commit[..COMMIT_DIR_LEN];
    let directory = installed.build_dir.as_deref().unwrap_or(prefix);
    if !directory.starts_with(prefix) || !is_build_dir(directory) {
        return None;
    }
    let root = runtimes_dir(profile).join(directory);
    root.join("dist").join("sidecar.js").is_file().then_some((root, installed))
}

// ---------------------------------------------------------------------------------------------------------------
// Progress
// ---------------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum InstallPhase {
    #[default]
    Idle,
    Checking,
    Downloading,
    Unpacking,
    Preparing,
    Building,
    Staging,
    Verifying,
    Done,
    Failed,
    Cancelled,
}

impl InstallPhase {
    pub fn is_running(self) -> bool {
        !matches!(self, Self::Idle | Self::Done | Self::Failed | Self::Cancelled)
    }
}

/// What the Settings page shows while (and after) an install runs.
#[derive(Debug, Clone, Default, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessInstallState {
    pub phase: InstallPhase,
    pub message: String,
    /// The commit being installed (or that was installed), in short form.
    pub commit: Option<String>,
    /// Why the install failed, in words a person can act on.
    pub error: Option<String>,
}

#[derive(Default)]
pub struct HarnessInstaller {
    state: Mutex<HarnessInstallState>,
    cancel: Mutex<Option<CancellationToken>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

type Progress = Arc<dyn Fn(InstallPhase, String) + Send + Sync>;

impl HarnessInstaller {
    pub fn state(&self) -> HarnessInstallState {
        lock(&self.state).clone()
    }

    fn set(&self, phase: InstallPhase, message: impl Into<String>) {
        let mut state = lock(&self.state);
        state.phase = phase;
        state.message = message.into();
        if phase.is_running() {
            state.error = None;
        }
    }

    /// Ask a running install to stop. The previous runtime stays active.
    pub fn cancel(&self) {
        if let Some(token) = lock(&self.cancel).as_ref() {
            token.cancel();
        }
    }

    /// Start installing the latest commit in the background. `force` rebuilds even when that commit is already installed
    /// (to repair a damaged runtime). Fails at once if an install is already running.
    pub fn start(self: &Arc<Self>, profile: PathBuf, force: bool) -> Result<(), String> {
        let token = {
            let mut slot = lock(&self.cancel);
            let mut state = lock(&self.state);
            if state.phase.is_running() {
                return Err("The harness is already being downloaded and built.".into());
            }
            *state = HarnessInstallState {
                phase: InstallPhase::Checking,
                message: "Checking GitHub for the latest harness…".into(),
                commit: None,
                error: None,
            };
            let token = CancellationToken::new();
            *slot = Some(token.clone());
            token
        };
        let this = self.clone();
        tokio::spawn(async move {
            let progress: Progress = {
                let this = this.clone();
                Arc::new(move |phase, message| this.set(phase, message))
            };
            let result = install_latest(&profile, force, &token, &progress, &this).await;
            let mut state = lock(&this.state);
            match result {
                Ok(done) => {
                    state.phase = InstallPhase::Done;
                    state.error = None;
                    state.commit = Some(done.commit[..7].to_string());
                    state.message = if done.rebuilt {
                        format!("Installed the latest harness ({}).", &done.commit[..7])
                    } else {
                        format!("The harness is already at the latest GitHub commit ({}).", &done.commit[..7])
                    };
                    tracing::info!("harness runtime {} installed (rebuilt: {})", done.commit, done.rebuilt);
                }
                Err(Stop::Cancelled) => {
                    state.phase = InstallPhase::Cancelled;
                    state.message = "Stopped. The previous harness is still in use.".into();
                }
                Err(Stop::Failed(reason)) => {
                    tracing::warn!("harness install failed: {reason}");
                    state.phase = InstallPhase::Failed;
                    state.message = "The harness could not be installed. The previous harness is still in use.".into();
                    state.error = Some(crate::security::redact::redact(&reason));
                }
            }
        });
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------------------------------------------

#[derive(Debug)]
enum Stop {
    Cancelled,
    Failed(String),
}

impl From<String> for Stop {
    fn from(reason: String) -> Self {
        Self::Failed(reason)
    }
}

impl From<&str> for Stop {
    fn from(reason: &str) -> Self {
        Self::Failed(reason.to_string())
    }
}

impl From<std::io::Error> for Stop {
    fn from(e: std::io::Error) -> Self {
        Self::Failed(format!("A file operation failed: {e}"))
    }
}

type Step<T> = Result<T, Stop>;

fn check(cancel: &CancellationToken) -> Step<()> {
    if cancel.is_cancelled() {
        Err(Stop::Cancelled)
    } else {
        Ok(())
    }
}

/// Run file work off the async threads. `work` should call [`check`] now and then.
async fn blocking<T: Send + 'static>(
    cancel: &CancellationToken,
    work: impl FnOnce(&CancellationToken) -> Step<T> + Send + 'static,
) -> Step<T> {
    let cancel = cancel.clone();
    tokio::task::spawn_blocking(move || work(&cancel))
        .await
        .map_err(|_| Stop::Failed("The install stopped unexpectedly.".into()))?
}

// ---------------------------------------------------------------------------------------------------------------
// Network
// ---------------------------------------------------------------------------------------------------------------

fn client(timeout: Duration) -> Step<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .user_agent(concat!("Helios-AI/", env!("CARGO_PKG_VERSION"), " (harness installer)"))
        .build()
        .map_err(|_| Stop::Failed("Could not prepare a secure download.".into()))
}

fn allowed(url: &str, host: &str) -> Step<url::Url> {
    let url = url::Url::parse(url).map_err(|_| Stop::Failed("A download address is invalid.".into()))?;
    if url.scheme() != "https" || url.host_str() != Some(host) {
        return Err(Stop::Failed(format!("Refused a download from an unexpected address ({url}).")));
    }
    Ok(url)
}

fn offline(what: &str) -> Stop {
    Stop::Failed(format!("Could not reach {what}. Check the internet connection and try again."))
}

/// The newest commit of the repository's default branch (40 hex characters).
pub async fn latest_commit(cancel: &CancellationToken) -> Result<String, String> {
    latest_commit_inner(cancel).await.map_err(|stop| match stop {
        Stop::Cancelled => "Cancelled.".to_string(),
        Stop::Failed(reason) => reason,
    })
}

async fn latest_commit_inner(cancel: &CancellationToken) -> Step<String> {
    let http = client(Duration::from_secs(20))?;
    let url = allowed(&format!("https://{API_HOST}/repos/{REPO}/commits/HEAD"), API_HOST)?;
    // This media type makes GitHub answer with the bare commit SHA.
    let request =
        http.get(url).header("Accept", "application/vnd.github.sha").header("X-GitHub-Api-Version", "2022-11-28");
    let response = tokio::select! {
        _ = cancel.cancelled() => return Err(Stop::Cancelled),
        response = request.send() => response.map_err(|_| offline("GitHub"))?,
    };
    let status = response.status();
    if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err("GitHub is limiting requests from this connection right now. Try again in a few minutes.".into());
    }
    if !status.is_success() {
        return Err(Stop::Failed(format!(
            "GitHub could not tell which harness version is the latest (HTTP {}).",
            status.as_u16()
        )));
    }
    let body = tokio::select! {
        _ = cancel.cancelled() => return Err(Stop::Cancelled),
        body = response.text() => body.map_err(|_| offline("GitHub"))?,
    };
    let sha = body.trim().to_ascii_lowercase();
    if is_commit(&sha) {
        Ok(sha)
    } else {
        Err("GitHub answered with something that is not a commit.".into())
    }
}

/// Download `url` (a fixed host only) to `dest`, returning its SHA-256. `describe` names the file in the progress text.
async fn download(
    url: &str,
    host: &str,
    dest: &Path,
    max: u64,
    describe: &str,
    cancel: &CancellationToken,
    progress: &Progress,
) -> Step<String> {
    let http = client(Duration::from_secs(30 * 60))?;
    let mut response = tokio::select! {
        _ = cancel.cancelled() => return Err(Stop::Cancelled),
        response = http.get(allowed(url, host)?).send() => response.map_err(|_| offline(host))?,
    };
    if !response.status().is_success() {
        return Err(Stop::Failed(format!("Downloading {describe} failed (HTTP {}).", response.status().as_u16())));
    }
    if response.content_length().is_some_and(|len| len > max) {
        return Err(Stop::Failed(format!("{describe} is larger than expected; it was not downloaded.")));
    }
    let total = response.content_length();
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = fs::File::create(dest)?;
    let mut hasher = Sha256::new();
    let mut count = 0u64;
    let mut reported = 0u64;
    loop {
        let chunk = tokio::select! {
            _ = cancel.cancelled() => return Err(Stop::Cancelled),
            chunk = response.chunk() => chunk.map_err(|_| Stop::Failed(format!("Downloading {describe} was interrupted.")))?,
        };
        let Some(chunk) = chunk else { break };
        count += chunk.len() as u64;
        if count > max {
            return Err(Stop::Failed(format!("{describe} is larger than expected; it was stopped.")));
        }
        hasher.update(&chunk);
        file.write_all(&chunk)?;
        if count - reported >= 512 * 1024 {
            reported = count;
            let mb = count as f64 / 1_048_576.0;
            progress(
                InstallPhase::Downloading,
                match total {
                    Some(total) => format!("Downloading {describe}… {mb:.1} of {:.1} MB", total as f64 / 1_048_576.0),
                    None => format!("Downloading {describe}… {mb:.1} MB"),
                },
            );
        }
    }
    file.sync_all()?;
    Ok(hex::encode(hasher.finalize()))
}

// ---------------------------------------------------------------------------------------------------------------
// Unpacking
// ---------------------------------------------------------------------------------------------------------------

/// A path inside an archive, with its first component (the archive's own top folder) removed. `None` for the top
/// folder itself. Anything that could leave the destination is refused.
fn archive_relative(raw: &Path) -> Step<Option<PathBuf>> {
    let mut parts = Vec::new();
    for (index, component) in raw.components().enumerate() {
        match component {
            Component::Normal(name) => {
                if index == 0 {
                    continue;
                }
                let name = name.to_str().ok_or("An archive entry has an unreadable name.")?;
                parts.push(name.to_string());
            }
            Component::CurDir => {}
            _ => return Err(Stop::Failed(format!("An archive entry points outside its folder ({}).", raw.display()))),
        }
    }
    if parts.is_empty() {
        return Ok(None);
    }
    crate::analysis::runtime::safe_relative(&parts.join("/"))
        .map(Some)
        .map_err(|_| Stop::Failed(format!("An archive entry has an unsafe name ({}).", raw.display())))
}

/// Unpack a GitHub source archive into `dest`, refusing links, special files, escapes and oversized trees.
fn unpack_tar_gz(archive: &Path, dest: &Path, cancel: &CancellationToken) -> Step<()> {
    let file = fs::File::open(archive)?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(BufReader::new(file)));
    fs::create_dir_all(dest)?;
    let (mut files, mut bytes) = (0usize, 0u64);
    for entry in tar.entries().map_err(|_| "The source archive is not readable.")? {
        check(cancel)?;
        let mut entry = entry.map_err(|_| "The source archive is damaged.")?;
        let kind = entry.header().entry_type();
        if kind.is_pax_global_extensions() || kind.is_pax_local_extensions() {
            continue;
        }
        let raw = entry.path().map_err(|_| "An archive entry has an unreadable name.")?.into_owned();
        let Some(relative) = archive_relative(&raw)? else { continue };
        let target = dest.join(&relative);
        if kind.is_dir() {
            fs::create_dir_all(&target)?;
        } else if kind.is_file() {
            files += 1;
            bytes += entry.header().size().unwrap_or(0);
            if files > MAX_FILES || bytes > MAX_UNPACKED_BYTES {
                return Err("The source archive is far larger than the harness; it was not unpacked.".into());
            }
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = fs::File::create(&target)?;
            std::io::copy(&mut entry, &mut out).map_err(|_| "The source archive is damaged.")?;
        } else {
            return Err(Stop::Failed(format!(
                "The source archive contains a link or special file ({}).",
                raw.display()
            )));
        }
    }
    Ok(())
}

/// Unpack the Node.js zip into `dest` (dropping its top folder).
fn unpack_zip(archive: &Path, dest: &Path, cancel: &CancellationToken) -> Step<()> {
    let mut zip =
        zip::ZipArchive::new(fs::File::open(archive)?).map_err(|_| "The Node.js download is not a valid archive.")?;
    fs::create_dir_all(dest)?;
    let (mut files, mut bytes) = (0usize, 0u64);
    for index in 0..zip.len() {
        check(cancel)?;
        let mut entry = zip.by_index(index).map_err(|_| "The Node.js download is damaged.")?;
        let Some(name) = entry.enclosed_name() else {
            return Err("The Node.js download contains an unsafe path.".into());
        };
        let Some(relative) = archive_relative(&name)? else { continue };
        let target = dest.join(&relative);
        if entry.is_dir() {
            fs::create_dir_all(&target)?;
            continue;
        }
        files += 1;
        bytes += entry.size();
        if files > MAX_FILES || bytes > MAX_UNPACKED_BYTES {
            return Err("The Node.js download is far larger than expected; it was not unpacked.".into());
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = fs::File::create(&target)?;
        std::io::copy(&mut entry, &mut out).map_err(|_| "The Node.js download is damaged.")?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// The Helios embedding layer
// ---------------------------------------------------------------------------------------------------------------

struct Hunk {
    old: Vec<String>,
    new: Vec<String>,
}

struct FilePatch {
    path: String,
    hunks: Vec<Hunk>,
}

fn parse_hunk_start(header: &str) -> Option<usize> {
    let old = header.strip_prefix("@@ -")?.split(' ').next()?;
    old.split(',').next()?.parse().ok()
}

/// Parse a unified diff made with `git diff` that only modifies existing files.
fn parse_patch(patch: &str) -> Result<Vec<FilePatch>, String> {
    let mut files: Vec<FilePatch> = Vec::new();
    for line in patch.lines() {
        if line.starts_with("diff --git ") {
            files.push(FilePatch { path: String::new(), hunks: Vec::new() });
        } else if let Some(path) = line.strip_prefix("+++ b/") {
            files.last_mut().ok_or("patch: file header outside a file")?.path = path.to_string();
        } else if line.starts_with("--- /dev/null") || line.starts_with("+++ /dev/null") {
            return Err("patch: adding or removing whole files is not supported".into());
        } else if line.starts_with("@@ ") {
            parse_hunk_start(line).ok_or("patch: bad hunk header")?;
            files.last_mut().ok_or("patch: hunk outside a file")?.hunks.push(Hunk { old: Vec::new(), new: Vec::new() });
        } else if let Some(hunk) = files.last_mut().and_then(|f| f.hunks.last_mut()) {
            if line.starts_with('\\') {
                continue;
            }
            match line.chars().next() {
                Some('+') => hunk.new.push(line[1..].to_string()),
                Some('-') => hunk.old.push(line[1..].to_string()),
                Some(' ') => {
                    hunk.old.push(line[1..].to_string());
                    hunk.new.push(line[1..].to_string());
                }
                None => {
                    hunk.old.push(String::new());
                    hunk.new.push(String::new());
                }
                _ => return Err("patch: unexpected line".into()),
            }
        }
    }
    if files.iter().any(|f| f.path.is_empty() || f.hunks.is_empty()) {
        return Err("patch: a file has no changes".into());
    }
    Ok(files)
}

fn matches_at(lines: &[String], at: usize, block: &[String]) -> bool {
    at + block.len() <= lines.len()
        && lines[at..at + block.len()].iter().zip(block).all(|(a, b)| a.trim_end() == b.trim_end())
}

/// Apply each hunk to its unique context. Upstream can insert lines between hooks.
fn apply_hunks(content: &str, hunks: &[Hunk]) -> Result<String, usize> {
    let mut lines: Vec<String> = content.replace("\r\n", "\n").split('\n').map(str::to_string).collect();
    for (number, hunk) in hunks.iter().enumerate() {
        let mut matches = (0..lines.len()).filter(|&at| matches_at(&lines, at, &hunk.old));
        let at = matches.next().ok_or(number + 1)?;
        if matches.next().is_some() {
            return Err(number + 1);
        }
        lines.splice(at..at + hunk.old.len(), hunk.new.iter().cloned());
    }
    Ok(lines.join("\n"))
}

fn apply_patch(root: &Path, patch: &str) -> Result<(), String> {
    for file in parse_patch(patch)? {
        let relative =
            crate::analysis::runtime::safe_relative(&file.path).map_err(|_| "patch: unsafe path".to_string())?;
        let target = root.join(relative);
        let original =
            fs::read_to_string(&target).map_err(|_| format!("{} is missing from the upstream sources", file.path))?;
        let patched = apply_hunks(&original, &file.hunks).map_err(|hunk| {
            format!("the Helios changes to {} (part {hunk}) no longer fit the upstream version", file.path)
        })?;
        fs::write(&target, patched).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Add the embedding layer to a freshly unpacked upstream tree. Returns whether it had to be added; an upstream that
/// already has `src/sidecar.ts` is used as it is.
fn embed_helios_layer(src: &Path) -> Step<bool> {
    if src.join("src").join("sidecar.ts").exists() {
        return Ok(false);
    }
    apply_patch(src, EMBED_PATCH).map_err(|reason| {
        Stop::Failed(format!(
            "The newest harness on GitHub can't be combined with Helios yet: {reason}. The harness that came with the app stays in use."
        ))
    })?;
    for (relative, text) in EMBED_FILES {
        let target = src.join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(target, text)?;
    }
    Ok(true)
}

// ---------------------------------------------------------------------------------------------------------------
// Build tools
// ---------------------------------------------------------------------------------------------------------------

struct Toolchain {
    node: PathBuf,
    npm_cli: PathBuf,
    version: String,
}

fn node_exe() -> &'static str {
    if cfg!(windows) {
        "node.exe"
    } else {
        "node"
    }
}

fn npm_cli_beside(node: &Path) -> Option<PathBuf> {
    // `node.exe` and `node_modules/npm` sit together on Windows; on other systems npm lives in `../lib`.
    let dir = node.parent()?;
    [dir.join("node_modules"), dir.join("..").join("lib").join("node_modules")]
        .into_iter()
        .map(|base| base.join("npm").join("bin").join("npm-cli.js"))
        .find(|script| script.is_file())
}

fn usable(node: &Path) -> Option<Toolchain> {
    let version = locate::probe_node(node)?;
    let parsed = locate::parse_node_version(&version)?;
    (parsed >= locate::MIN_NODE).then_some(())?;
    let npm_cli = npm_cli_beside(node)?;
    Some(Toolchain { node: node.to_path_buf(), npm_cli, version })
}

fn node_on_path() -> Option<Toolchain> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(node_exe()))
        .filter(|node| node.is_file())
        .find_map(|node| usable(&node))
}

/// A Node.js with npm that can build the harness: the user's own, or a pinned one downloaded once (Windows).
async fn toolchain(profile: &Path, cancel: &CancellationToken, progress: &Progress) -> Step<Toolchain> {
    progress(InstallPhase::Preparing, "Looking for Node.js…".into());
    if let Some(found) = blocking(cancel, |_| Ok(node_on_path())).await? {
        return Ok(found);
    }
    if !cfg!(windows) {
        return Err(Stop::Failed(format!(
            "Node.js {}.{} or newer is needed to build the harness. Install it from nodejs.org and try again.",
            locate::MIN_NODE.0,
            locate::MIN_NODE.1
        )));
    }
    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    let expected = if arch == "arm64" { NODE_ZIP_ARM64_SHA256 } else { NODE_ZIP_X64_SHA256 };
    let home = runtimes_dir(profile).join("node").join(format!("v{NODE_VERSION}-{arch}"));
    let existing = {
        let node = home.join(node_exe());
        blocking(cancel, move |_| Ok(usable(&node))).await?
    };
    if let Some(found) = existing {
        return Ok(found);
    }
    let work = runtimes_dir(profile).join(".work").join(format!("node-{}", uuid::Uuid::new_v4().simple()));
    let zip = work.join("node.zip");
    let url = format!("https://{NODE_HOST}/dist/v{NODE_VERSION}/node-v{NODE_VERSION}-win-{arch}.zip");
    let result = async {
        let digest = download(&url, NODE_HOST, &zip, MAX_NODE_ARCHIVE_BYTES, "Node.js", cancel, progress).await?;
        if !digest.eq_ignore_ascii_case(expected) {
            return Err(Stop::Failed(
                "The downloaded Node.js did not match its published checksum, so it was not used.".into(),
            ));
        }
        progress(InstallPhase::Preparing, "Unpacking Node.js…".into());
        let (zip, unpacked, target) = (zip.clone(), work.join("node"), home.clone());
        blocking(cancel, move |cancel| {
            unpack_zip(&zip, &unpacked, cancel)?;
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let _ = fs::remove_dir_all(&target);
            fs::rename(&unpacked, &target)?;
            Ok(())
        })
        .await?;
        let node = home.join(node_exe());
        blocking(cancel, move |_| {
            usable(&node).ok_or_else(|| Stop::Failed("The downloaded Node.js could not be started.".into()))
        })
        .await
    }
    .await;
    let _ = fs::remove_dir_all(&work);
    result
}

/// The last words of a failed tool, for the error text.
fn tail(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim();
    let start = text.char_indices().rev().nth(1500).map_or(0, |(i, _)| i);
    text[start..].to_string()
}

async fn run_npm(tools: &Toolchain, args: &[&str], cwd: &Path, label: &str, cancel: &CancellationToken) -> Step<()> {
    let mut command = tokio::process::Command::new(&tools.node);
    command.arg(&tools.npm_cli).args(args).current_dir(cwd);
    let node_dir = tools.node.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut paths = vec![node_dir];
    if let Some(existing) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&existing));
    }
    if let Ok(joined) = std::env::join_paths(paths) {
        command.env("PATH", joined);
    }
    command
        .env("npm_config_audit", "false")
        .env("npm_config_fund", "false")
        .env("npm_config_update_notifier", "false")
        .env("npm_config_progress", "false")
        .env("npm_config_loglevel", "error")
        .env("CI", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let child = command.spawn().map_err(|e| Stop::Failed(format!("Could not start Node.js for {label}: {e}")))?;
    let output = tokio::select! {
        _ = cancel.cancelled() => return Err(Stop::Cancelled),
        output = tokio::time::timeout(BUILD_STEP_TIMEOUT, child.wait_with_output()) => match output {
            Err(_) => return Err(Stop::Failed(format!("{label} took longer than {} minutes and was stopped.", BUILD_STEP_TIMEOUT.as_secs() / 60))),
            Ok(output) => output.map_err(|e| Stop::Failed(format!("{label} stopped unexpectedly: {e}")))?,
        },
    };
    if output.status.success() {
        return Ok(());
    }
    let detail = if output.stderr.is_empty() { tail(&output.stdout) } else { tail(&output.stderr) };
    Err(Stop::Failed(format!(
        "{label} failed{}. {detail}",
        output.status.code().map_or(String::new(), |c| format!(" (exit code {c})"))
    )))
}

// ---------------------------------------------------------------------------------------------------------------
// Staging the runtime
// ---------------------------------------------------------------------------------------------------------------

fn copy_tree(from: &Path, to: &Path, cancel: &CancellationToken) -> Step<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        check(cancel)?;
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_symlink() {
            return Err(Stop::Failed(format!(
                "The build produced a link ({}), which is not allowed.",
                entry.path().display()
            )));
        } else if kind.is_dir() {
            copy_tree(&entry.path(), &target, cancel)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Dot-named npm metadata is not needed at run time (same rule as `scripts/harness-build.mjs`).
fn remove_dot_entries(dir: &Path) -> Step<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let dotted = entry.file_name().to_string_lossy().starts_with('.');
        let kind = entry.file_type()?;
        if dotted {
            if kind.is_dir() {
                fs::remove_dir_all(entry.path())?;
            } else {
                fs::remove_file(entry.path())?;
            }
        } else if kind.is_dir() {
            remove_dot_entries(&entry.path())?;
        }
    }
    Ok(())
}

#[derive(Serialize)]
struct ManifestOut {
    version: u32,
    files: BTreeMap<String, ManifestFileOut>,
}

#[derive(Serialize)]
struct ManifestFileOut {
    size: u64,
    sha256: String,
}

fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(hex::encode(hasher.finalize()));
        }
        hasher.update(&buffer[..read]);
    }
}

/// Write `runtime-manifest.json` (every file with its size and SHA-256, in the format `locate.rs` reads) and return
/// the SHA-256 of that file.
fn write_manifest(stage: &Path, cancel: &CancellationToken) -> Step<String> {
    let mut files = BTreeMap::new();
    let mut pending = vec![(stage.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = pending.pop() {
        for entry in fs::read_dir(&dir)? {
            check(cancel)?;
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "A file in the build has a name that is not valid Unicode.")?;
            let relative = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                return Err(Stop::Failed(format!("The staged runtime contains a link ({relative}).")));
            } else if kind.is_dir() {
                pending.push((entry.path(), relative));
            } else if kind.is_file() {
                if relative != MANIFEST_FILE {
                    files.insert(
                        relative,
                        ManifestFileOut { size: entry.metadata()?.len(), sha256: hash_file(&entry.path())? },
                    );
                }
            } else {
                return Err(Stop::Failed(format!("The staged runtime contains an unsupported entry ({relative}).")));
            }
        }
    }
    let mut bytes = serde_json::to_vec_pretty(&ManifestOut { version: 1, files }).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    fs::write(stage.join(MANIFEST_FILE), &bytes)?;
    Ok(hex::encode(Sha256::digest(&bytes)))
}

/// Start the staged sidecar once, under the same restrictions a real run uses, and require its `ready` line at this
/// app's protocol version. A build that can't do that is never activated.
async fn smoke_test(stage: &Path, node: &Path, scratch: &Path, cancel: &CancellationToken) -> Step<()> {
    fs::create_dir_all(scratch)
        .map_err(|error| Stop::Failed(format!("Could not prepare the harness startup check: {error}")))?;
    let mut command = tokio::process::Command::new(node);
    command
        .arg("--permission")
        .arg(format!("--allow-fs-read={}", stage.display()))
        .arg(format!("--allow-fs-read={}", scratch.display()))
        .arg(format!("--allow-fs-write={}", scratch.display()))
        .arg("--max-old-space-size=768")
        .arg(stage.join("dist").join("sidecar.js"))
        .env_clear()
        .env("HELIOS_HARNESS_DATA_DIR", scratch)
        .env("HELIOS_HARNESS_SKILLS_DIR", stage.join("skills"))
        .env("NODE_ENV", "production")
        .env("NODE_NO_WARNINGS", "1")
        .env("TEMP", scratch)
        .env("TMP", scratch)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for name in ["SystemRoot", "SYSTEMROOT", "windir"] {
        if let Ok(value) = std::env::var(name) {
            command.env(name, value);
        }
    }
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let mut child = command.spawn().map_err(|e| Stop::Failed(format!("The new harness could not be started: {e}")))?;
    let _stdin = child.stdin.take();
    let stdout = child.stdout.take().ok_or("The new harness has no output.")?;
    let mut stderr = child.stderr.take().ok_or("The new harness has no error output.")?;
    let mut lines = tokio::io::BufReader::new(stdout).lines();
    let first = tokio::select! {
        _ = cancel.cancelled() => return Err(Stop::Cancelled),
        line = tokio::time::timeout(SMOKE_TIMEOUT, lines.next_line()) => line,
    };
    let verdict = match first {
        Ok(Ok(Some(line))) => match serde_json::from_str::<serde_json::Value>(&line) {
            Ok(value) if value["type"] == "ready" && value["protocol"] == protocol::PROTOCOL_VERSION => Ok(()),
            Ok(value) if value["type"] == "ready" => Err(format!(
                "The newest harness speaks protocol {} but this version of Helios speaks {}. Update Helios AI to use it.",
                value["protocol"], protocol::PROTOCOL_VERSION
            )),
            _ => Err("The new harness started but did not say it was ready.".to_string()),
        },
        Ok(_) => Err("The new harness stopped right after starting.".to_string()),
        Err(_) => Err("The new harness did not start in time.".to_string()),
    };
    let _ = child.kill().await;
    if let Err(reason) = verdict {
        let mut buffer = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(2), stderr.read_to_end(&mut buffer)).await;
        let detail = tail(&buffer);
        return Err(Stop::Failed(if detail.is_empty() { reason } else { format!("{reason} {detail}") }));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// The install
// ---------------------------------------------------------------------------------------------------------------

struct Installed {
    commit: String,
    rebuilt: bool,
}

async fn install_latest(
    profile: &Path,
    force: bool,
    cancel: &CancellationToken,
    progress: &Progress,
    installer: &HarnessInstaller,
) -> Step<Installed> {
    progress(InstallPhase::Checking, "Checking GitHub for the latest harness…".into());
    let commit = latest_commit_inner(cancel).await?;
    lock(&installer.state).commit = Some(commit[..7].to_string());
    if !force {
        if let Some((root, installed)) = current(profile) {
            if installed.commit == commit {
                // Only a runtime that still passes its whole check counts as installed; a damaged one is rebuilt.
                progress(InstallPhase::Checking, "Checking the installed harness…".into());
                let digest = installed.manifest_sha256.clone();
                match blocking(cancel, move |_| Ok(locate::verify_runtime(&root, &digest))).await? {
                    Ok(()) => return Ok(Installed { commit, rebuilt: false }),
                    Err(reason) => tracing::warn!("the installed harness failed its check, so it is rebuilt: {reason}"),
                }
            }
        }
    }

    // Build the source under `.work`. Only `current.json` makes a verified runtime active.
    let base = runtimes_dir(profile);
    let work = base.join(".work").join(&commit[..COMMIT_DIR_LEN]);
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work)?;
    let result = build(profile, &commit, &work, cancel, progress).await;
    let _ = fs::remove_dir_all(&work);
    if work.parent().is_some_and(|dir| fs::read_dir(dir).is_ok_and(|mut d| d.next().is_none())) {
        let _ = fs::remove_dir(base.join(".work"));
    }
    result.map(|()| Installed { commit, rebuilt: true })
}

async fn build(profile: &Path, commit: &str, work: &Path, cancel: &CancellationToken, progress: &Progress) -> Step<()> {
    let short = &commit[..7];
    let tools = toolchain(profile, cancel, progress).await?;

    let archive = work.join("source.tar.gz");
    let url = format!("https://{ARCHIVE_HOST}/{REPO}/tar.gz/{commit}");
    download(&url, ARCHIVE_HOST, &archive, MAX_SOURCE_ARCHIVE_BYTES, &format!("harness {short}"), cancel, progress)
        .await?;

    progress(InstallPhase::Unpacking, format!("Unpacking harness {short}…"));
    let src = work.join("src");
    let embedded = {
        let (archive, src) = (archive.clone(), src.clone());
        blocking(cancel, move |cancel| {
            unpack_tar_gz(&archive, &src, cancel)?;
            for required in ["package.json", "package-lock.json", "tsconfig.build.json"] {
                if !src.join(required).is_file() {
                    return Err(Stop::Failed(format!(
                        "The harness on GitHub has no {required}, so it can't be built."
                    )));
                }
            }
            embed_helios_layer(&src)
        })
        .await?
    };
    let _ = fs::remove_file(&archive);

    progress(InstallPhase::Building, "Installing build dependencies (this takes a minute)…".into());
    run_npm(&tools, &["ci", "--ignore-scripts"], &src, "Installing the harness's build dependencies", cancel).await?;
    progress(InstallPhase::Building, "Building the harness…".into());
    run_npm(&tools, &["run", "build"], &src, "Building the harness", cancel).await?;
    if !src.join("dist").join("sidecar.js").is_file() {
        return Err(
            "The build finished but produced no sidecar. The harness on GitHub may not support Helios yet.".into()
        );
    }

    progress(InstallPhase::Staging, "Installing runtime dependencies…".into());
    let stage = RuntimeStage::new(profile, commit)?;
    let root = stage.directory.as_path();
    let package: serde_json::Value = {
        let text = fs::read_to_string(src.join("package.json"))?;
        serde_json::from_str(&text).map_err(|_| "The harness's package.json is not valid.")?
    };
    let version =
        package["version"].as_str().unwrap_or("0.0.0").chars().filter(|c| !c.is_control()).take(40).collect::<String>();
    {
        let (src, stage) = (src.clone(), root.to_path_buf());
        blocking(cancel, move |cancel| {
            copy_tree(&src.join("dist"), &stage.join("dist"), cancel)?;
            if src.join("skills").is_dir() {
                copy_tree(&src.join("skills"), &stage.join("skills"), cancel)?;
            } else {
                fs::create_dir_all(stage.join("skills"))?;
            }
            for file in ["package.json", "package-lock.json", ".npmrc"] {
                if src.join(file).is_file() {
                    fs::copy(src.join(file), stage.join(file))?;
                }
            }
            Ok(())
        })
        .await?;
    }
    run_npm(
        &tools,
        &["ci", "--omit=dev", "--omit=optional", "--ignore-scripts"],
        root,
        "Installing the harness's runtime dependencies",
        cancel,
    )
    .await?;

    progress(InstallPhase::Staging, "Packaging the runtime…".into());
    let manifest_sha256 = {
        let (stage, node) = (root.to_path_buf(), tools.node.clone());
        let (version, node_version, commit) = (version.clone(), tools.version.clone(), commit.to_string());
        blocking(cancel, move |cancel| {
            fs::copy(&node, stage.join(node_exe()))?;
            let info = serde_json::json!({ "harness": version, "node": node_version, "commit": commit });
            fs::write(
                stage.join("runtime.json"),
                serde_json::to_string_pretty(&info).map_err(|e| e.to_string())? + "\n",
            )?;
            remove_dot_entries(&stage)?;
            write_manifest(&stage, cancel)
        })
        .await?
    };

    progress(InstallPhase::Verifying, "Checking that the new harness starts…".into());
    smoke_test(root, &root.join(node_exe()), &work.join("scratch"), cancel).await?;

    check(cancel)?;
    let record = InstalledRuntime {
        commit: commit.to_string(),
        version,
        node: tools.version.clone(),
        manifest_sha256,
        embedded,
        build_dir: None,
    };
    let profile = profile.to_path_buf();
    blocking(cancel, move |cancel| stage.activate(&profile, record, cancel)).await
}

/// Keep in-flight candidates out of the launch sweep until activation or cleanup.
static BUILD_FOLDERS: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

struct RuntimeStage {
    directory: PathBuf,
    active: bool,
}

impl RuntimeStage {
    fn new(profile: &Path, commit: &str) -> Step<Self> {
        let mut builds = lock(&BUILD_FOLDERS);
        let base = runtimes_dir(profile);
        fs::create_dir_all(&base)?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let directory = base.join(format!("{}-{}", &commit[..COMMIT_DIR_LEN], &id[..BUILD_SUFFIX_LEN]));
        fs::create_dir(&directory)?;
        builds.insert(directory.clone());
        Ok(Self { directory, active: false })
    }

    fn activate(mut self, profile: &Path, mut record: InstalledRuntime, cancel: &CancellationToken) -> Step<()> {
        let _builds = lock(&BUILD_FOLDERS);
        check(cancel)?;
        let name = self.directory.file_name().and_then(|name| name.to_str()).ok_or("Invalid harness build name.")?;
        record.build_dir = Some(name.to_string());
        let bytes = serde_json::to_vec_pretty(&record).map_err(|error| error.to_string())?;
        // The startup check already used this directory. Switch only the selection file so Windows can
        // keep its executable handles and running chats can keep using the previous build.
        crate::storage::recovery::atomic_write(&runtimes_dir(profile).join(CURRENT_FILE), &bytes)
            .map_err(|error| Stop::Failed(format!("Could not activate the selected harness: {error}")))?;
        self.active = true;
        Ok(())
    }
}

impl Drop for RuntimeStage {
    fn drop(&mut self) {
        if !self.active {
            let _ = fs::remove_dir_all(&self.directory);
        }
        lock(&BUILD_FOLDERS).remove(&self.directory);
    }
}

/// Removes the build folders that `current.json` does not point to: earlier installs, and builds that were replaced
/// while a chat still ran from them. Run once at launch. A chat only ever uses the build `current.json` points to, and
/// that one is never removed, so nothing that is running can lose its files.
pub fn remove_stale_builds(profile: &Path) {
    let building = lock(&BUILD_FOLDERS);
    let Ok(entries) = fs::read_dir(runtimes_dir(profile)) else {
        return;
    };
    let active = current(profile).map(|(root, _)| root);
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type().is_ok_and(|k| k.is_dir())
            && is_build_dir(&name)
            && active.as_ref() != Some(&path)
            && !building.contains(&path)
            && fs::remove_dir_all(&path).is_ok()
        {
            locate::forget_downloaded(&path);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Update check
// ---------------------------------------------------------------------------------------------------------------

/// How the installed harness compares with GitHub.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessUpdate {
    /// Short commit of the newest harness on GitHub.
    pub latest: String,
    /// Short commit of the downloaded harness in use, if one was downloaded.
    pub installed: Option<String>,
    /// Whether the downloaded harness is the newest one.
    pub up_to_date: bool,
}

pub async fn check_update(profile: &Path) -> Result<HarnessUpdate, String> {
    let latest = latest_commit(&CancellationToken::new()).await?;
    let installed = current(profile).map(|(_, installed)| installed.commit);
    Ok(HarnessUpdate {
        latest: latest[..7].to_string(),
        up_to_date: installed.as_deref() == Some(latest.as_str()),
        installed: installed.map(|commit| commit[..7].to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hunks(patch: &str) -> Vec<Hunk> {
        parse_patch(patch).unwrap().remove(0).hunks
    }

    const PATCH: &str = "diff --git a/a.ts b/a.ts\nindex 1..2 100644\n--- a/a.ts\n+++ b/a.ts\n@@ -3,3 +3,4 @@ x\n three\n-four\n+FOUR\n+four and a half\n five\n";

    #[test]
    fn a_hunk_applies_where_it_says() {
        let out = apply_hunks("one\ntwo\nthree\nfour\nfive\nsix\n", &hunks(PATCH)).unwrap();
        assert_eq!(out, "one\ntwo\nthree\nFOUR\nfour and a half\nfive\nsix\n");
    }

    #[test]
    fn a_hunk_still_applies_after_upstream_moved_it() {
        let out = apply_hunks("new\nnew\nnew\nnew\none\ntwo\nthree\nfour\nfive\nsix\n", &hunks(PATCH)).unwrap();
        assert!(out.contains("three\nFOUR\nfour and a half\nfive"), "{out}");
        assert!(out.starts_with("new\nnew\nnew\nnew\none"));
    }

    #[test]
    fn crlf_files_are_patched_as_lf() {
        let out = apply_hunks("one\r\ntwo\r\nthree\r\nfour\r\nfive\r\n", &hunks(PATCH)).unwrap();
        assert!(!out.contains('\r'));
        assert!(out.contains("FOUR"));
    }

    #[test]
    fn a_changed_upstream_line_refuses_the_patch() {
        assert_eq!(apply_hunks("one\ntwo\nthree\nCHANGED\nfive\n", &hunks(PATCH)).unwrap_err(), 1);
    }

    #[test]
    fn duplicate_upstream_context_refuses_the_patch() {
        let content = "one\ntwo\nthree\nfour\nfive\nthree\nfour\nfive\n";
        assert_eq!(apply_hunks(content, &hunks(PATCH)).unwrap_err(), 1);
    }

    #[test]
    fn several_hunks_keep_their_offsets() {
        let patch = "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -1,2 +1,3 @@\n a\n+a2\n b\n@@ -5,2 +6,2 @@\n e\n-f\n+F\n";
        let out = apply_hunks("a\nb\nc\nd\ne\nf\n", &hunks(patch)).unwrap();
        assert_eq!(out, "a\na2\nb\nc\nd\ne\nF\n");
    }

    #[test]
    fn whole_file_patches_are_not_supported() {
        assert!(parse_patch("diff --git a/x b/x\n--- /dev/null\n+++ b/x\n@@ -0,0 +1 @@\n+x\n").is_err());
    }

    /// The patch must describe exactly the hooks the vendored harness carries. Upstream is not vendored, so
    /// `pnpm harness:embed-patch` records a SHA-256 of the patch and of every hooked file in `checksums.json`; this
    /// fails when one of them changes without the others being regenerated.
    #[test]
    fn the_embed_patch_matches_the_vendored_harness() {
        #[derive(Deserialize)]
        struct Checksums {
            patch: String,
            hooked: BTreeMap<String, String>,
        }
        let digest = |text: &str| hex::encode(Sha256::digest(text.replace("\r\n", "\n")));
        let vendored: &[(&str, &str)] = &[
            ("src/index.ts", include_str!("../../../../services/harness/src/index.ts")),
            (
                "src/contracts/harness-port.ts",
                include_str!("../../../../services/harness/src/contracts/harness-port.ts"),
            ),
            (
                "src/harness/conversation-svc.ts",
                include_str!("../../../../services/harness/src/harness/conversation-svc.ts"),
            ),
            ("src/tools/subagent.tools.ts", include_str!("../../../../services/harness/src/tools/subagent.tools.ts")),
        ];
        let recorded: Checksums = serde_json::from_str(include_str!("../../../harness-embed/checksums.json")).unwrap();
        assert_eq!(digest(EMBED_PATCH), recorded.patch, "helios-embed.patch changed; run `pnpm harness:embed-patch`");
        assert_eq!(recorded.hooked.len(), vendored.len(), "checksums.json lists a different set of hooked files");
        for (path, text) in vendored {
            let expected = digest(text);
            assert_eq!(
                recorded.hooked.get(*path),
                Some(&expected),
                "services/harness/{path} changed; run `pnpm harness:embed-patch`"
            );
        }
        let files = parse_patch(EMBED_PATCH).unwrap();
        assert_eq!(files.len(), vendored.len(), "the patch touches a different set of files than the vendored hooks");
        for file in files {
            let (_, text) = vendored
                .iter()
                .find(|(path, _)| *path == file.path)
                .unwrap_or_else(|| panic!("{} is not a vendored hook", file.path));
            let lines: Vec<String> = text.replace("\r\n", "\n").split('\n').map(str::to_string).collect();
            for (number, hunk) in file.hunks.iter().enumerate() {
                let hit = (0..lines.len()).any(|at| matches_at(&lines, at, &hunk.new));
                assert!(
                    hit,
                    "hunk {} of {} is not in services/harness; run `pnpm harness:embed-patch`",
                    number + 1,
                    file.path
                );
            }
        }
    }

    #[test]
    fn the_embedding_layer_is_added_unless_upstream_has_it() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src").join("sidecar.ts"), "upstream").unwrap();
        assert!(!embed_helios_layer(dir.path()).unwrap());
        assert_eq!(fs::read_to_string(dir.path().join("src").join("sidecar.ts")).unwrap(), "upstream");
    }

    #[test]
    fn an_upstream_that_no_longer_fits_is_refused_with_a_clear_reason() {
        let dir = tempfile::tempdir().unwrap();
        for hunk in parse_patch(EMBED_PATCH).unwrap() {
            let path = dir.path().join(&hunk.path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "export const unrelated = 1;\n").unwrap();
        }
        match embed_helios_layer(dir.path()) {
            Err(Stop::Failed(reason)) => assert!(reason.contains("can't be combined with Helios yet"), "{reason}"),
            other => panic!("expected a refusal, got {:?}", other.map(|_| ())),
        }
        assert!(!dir.path().join("src").join("sidecar.ts").exists(), "nothing is added when the hooks do not fit");
    }

    #[test]
    fn archive_paths_cannot_escape() {
        assert_eq!(archive_relative(Path::new("top/src/index.ts")).unwrap(), Some(PathBuf::from("src/index.ts")));
        assert_eq!(archive_relative(Path::new("top/")).unwrap(), None);
        assert!(archive_relative(Path::new("top/../evil.txt")).is_err());
        assert!(archive_relative(Path::new("/abs/evil.txt")).is_err());
        assert!(archive_relative(Path::new("top/C:evil.txt")).is_err());
    }

    fn tarball(entries: &[(&str, &[u8], tar::EntryType)]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, data, kind) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(*kind);
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            // Raw name, so even `..` can be written for the test.
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_cksum();
            builder.append(&header, *data).unwrap();
        }
        let tar = builder.into_inner().unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn a_source_archive_unpacks_without_its_top_folder() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.tar.gz");
        fs::write(
            &archive,
            tarball(&[
                ("top/", b"", tar::EntryType::Directory),
                ("top/package.json", b"{}", tar::EntryType::Regular),
                ("top/src/a.ts", b"a", tar::EntryType::Regular),
            ]),
        )
        .unwrap();
        let out = dir.path().join("out");
        unpack_tar_gz(&archive, &out, &CancellationToken::new()).unwrap();
        assert_eq!(fs::read_to_string(out.join("src").join("a.ts")).unwrap(), "a");
        assert!(out.join("package.json").is_file());
    }

    #[test]
    fn a_traversing_or_linking_archive_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        for (name, kind) in [("top/../evil.txt", tar::EntryType::Regular), ("top/link", tar::EntryType::Symlink)] {
            let archive = dir.path().join("bad.tar.gz");
            fs::write(&archive, tarball(&[(name, b"x", kind)])).unwrap();
            assert!(unpack_tar_gz(&archive, &out, &CancellationToken::new()).is_err(), "{name}");
        }
        assert!(!dir.path().join("evil.txt").exists());
    }

    #[test]
    fn the_manifest_we_write_is_the_one_the_locator_checks() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("dist")).unwrap();
        fs::create_dir_all(dir.path().join("node_modules").join("dep")).unwrap();
        fs::write(dir.path().join(node_exe()), b"node").unwrap();
        fs::write(dir.path().join("dist").join("sidecar.js"), b"// sidecar").unwrap();
        fs::write(dir.path().join("node_modules").join("dep").join("index.js"), b"1").unwrap();
        let digest = write_manifest(dir.path(), &CancellationToken::new()).unwrap();
        locate::verify_runtime(dir.path(), &digest).unwrap();
        fs::write(dir.path().join("dist").join("sidecar.js"), b"// sidecaR").unwrap();
        assert!(locate::verify_runtime(dir.path(), &digest).is_err());
    }

    #[test]
    fn dot_entries_are_removed_from_the_stage() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("node_modules").join(".bin")).unwrap();
        fs::write(dir.path().join(".npmrc"), "x").unwrap();
        fs::write(dir.path().join("node_modules").join(".package-lock.json"), "x").unwrap();
        fs::write(dir.path().join("node_modules").join("keep.js"), "x").unwrap();
        remove_dot_entries(dir.path()).unwrap();
        assert!(!dir.path().join(".npmrc").exists());
        assert!(!dir.path().join("node_modules").join(".bin").exists());
        assert!(!dir.path().join("node_modules").join(".package-lock.json").exists());
        assert!(dir.path().join("node_modules").join("keep.js").is_file());
    }

    fn record(commit: &str) -> InstalledRuntime {
        InstalledRuntime {
            commit: commit.into(),
            version: "0.1.0".into(),
            node: "v22.23.5".into(),
            manifest_sha256: "a".repeat(64),
            embedded: true,
            build_dir: None,
        }
    }

    fn staged(profile: &Path, commit: &str, body: &str) -> RuntimeStage {
        let stage = RuntimeStage::new(profile, commit).unwrap();
        let root = &stage.directory;
        fs::create_dir(root.join("dist")).unwrap();
        fs::write(root.join("dist/sidecar.js"), body).unwrap();
        stage
    }

    fn activate_fixture(profile: &Path, commit: &str, body: &str) -> PathBuf {
        let stage = staged(profile, commit, body);
        let root = stage.directory.clone();
        stage.activate(profile, record(commit), &CancellationToken::new()).unwrap();
        root
    }

    #[test]
    fn activation_switches_current_and_keeps_the_previous_build() {
        let profile = tempfile::tempdir().unwrap();
        let (first, second) = ("1".repeat(40), "2".repeat(40));

        let first_folder = activate_fixture(profile.path(), &first, "one");
        let (root, installed) = current(profile.path()).unwrap();
        assert_eq!(installed.commit, first);
        assert_eq!(fs::read_to_string(root.join("dist").join("sidecar.js")).unwrap(), "one");

        activate_fixture(profile.path(), &second, "two");
        let (root, installed) = current(profile.path()).unwrap();
        assert_eq!(installed.commit, second);
        assert_eq!(fs::read_to_string(root.join("dist").join("sidecar.js")).unwrap(), "two");
        assert!(first_folder.exists(), "a chat may still be running from the previous build");

        // A repair can start while a chat still uses the previous copy of the same commit.
        let previous = root;
        activate_fixture(profile.path(), &second, "three");
        let (root, _) = current(profile.path()).unwrap();
        assert_eq!(fs::read_to_string(root.join("dist").join("sidecar.js")).unwrap(), "three");
        assert_ne!(root, previous);
        assert_eq!(fs::read_to_string(previous.join("dist").join("sidecar.js")).unwrap(), "two");
    }

    #[test]
    fn launch_removes_the_builds_current_does_not_point_to() {
        let profile = tempfile::tempdir().unwrap();
        let (first, second) = ("1".repeat(40), "2".repeat(40));
        let old = activate_fixture(profile.path(), &first, "one");
        activate_fixture(profile.path(), &second, "two");
        let pending = staged(profile.path(), &second, "three");

        remove_stale_builds(profile.path());

        assert!(!old.exists());
        assert!(pending.directory.is_dir());
        let (root, installed) = current(profile.path()).unwrap();
        assert_eq!(installed.commit, second);
        assert_eq!(fs::read_to_string(root.join("dist").join("sidecar.js")).unwrap(), "two");
    }

    #[test]
    fn legacy_downloaded_runtime_is_still_selected() {
        let profile = tempfile::tempdir().unwrap();
        let commit = "1".repeat(40);
        let base = runtimes_dir(profile.path());
        let old_root = base.join(&commit[..COMMIT_DIR_LEN]);
        fs::create_dir_all(old_root.join("dist")).unwrap();
        fs::write(old_root.join("dist/sidecar.js"), "previous runtime").unwrap();
        fs::write(base.join(CURRENT_FILE), serde_json::to_vec(&record(&commit)).unwrap()).unwrap();

        remove_stale_builds(profile.path());

        assert_eq!(current(profile.path()).unwrap().0, old_root);
    }

    #[cfg(windows)]
    #[test]
    fn failed_activation_leaves_the_previous_runtime_selected() {
        use std::os::windows::fs::OpenOptionsExt;

        let profile = tempfile::tempdir().unwrap();
        let commit = "1".repeat(40);
        let previous = activate_fixture(profile.path(), &commit, "previous runtime");
        let selection = runtimes_dir(profile.path()).join(CURRENT_FILE);
        let _read_lease = fs::OpenOptions::new().read(true).share_mode(1).open(selection).unwrap();
        let next = staged(profile.path(), &commit, "replacement");
        let next_root = next.directory.clone();

        assert!(next.activate(profile.path(), record(&commit), &CancellationToken::new()).is_err());
        assert_eq!(current(profile.path()).unwrap().0, previous);
        assert!(!next_root.exists());
    }

    #[test]
    fn a_broken_record_means_nothing_is_installed() {
        let profile = tempfile::tempdir().unwrap();
        assert!(current(profile.path()).is_none());
        fs::create_dir_all(runtimes_dir(profile.path())).unwrap();
        fs::write(runtimes_dir(profile.path()).join(CURRENT_FILE), b"not json").unwrap();
        assert!(current(profile.path()).is_none());
        // A record that points at a missing build is ignored too.
        fs::write(
            runtimes_dir(profile.path()).join(CURRENT_FILE),
            serde_json::to_vec(&record(&"3".repeat(40))).unwrap(),
        )
        .unwrap();
        assert!(current(profile.path()).is_none());
        // And a commit that is not 40 hex characters can never name a folder.
        fs::write(
            runtimes_dir(profile.path()).join(CURRENT_FILE),
            serde_json::to_vec(&record("../../../etc")).unwrap(),
        )
        .unwrap();
        assert!(current(profile.path()).is_none());
    }

    #[test]
    fn only_fixed_https_hosts_are_downloaded_from() {
        assert!(allowed("https://codeload.github.com/KB01111/helios-piharness/tar.gz/abc", ARCHIVE_HOST).is_ok());
        assert!(allowed("http://codeload.github.com/x", ARCHIVE_HOST).is_err());
        assert!(allowed("https://evil.example/x", ARCHIVE_HOST).is_err());
        assert!(allowed("https://codeload.github.com.evil.example/x", ARCHIVE_HOST).is_err());
    }

    #[test]
    fn commits_are_forty_lowercase_hex_characters() {
        assert!(is_commit(&"a".repeat(40)));
        assert!(!is_commit(&"A".repeat(40)));
        assert!(!is_commit("abc"));
        assert!(!is_commit(&"g".repeat(40)));
    }

    /// The whole pipeline against GitHub: `cargo test live_install -- --ignored --nocapture`. Needs the network and Node.js
    /// 22.19+ with npm (or, on Windows, it downloads one).
    #[tokio::test]
    #[ignore = "downloads and builds the real harness"]
    async fn live_install_from_github() {
        let profile = tempfile::tempdir().unwrap();
        let installer = Arc::new(HarnessInstaller::default());
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let progress: Progress = {
            let seen = seen.clone();
            Arc::new(move |phase, message| {
                println!("[{phase:?}] {message}");
                lock(&seen).push(format!("{phase:?}"));
            })
        };
        let cancel = CancellationToken::new();
        let done = install_latest(profile.path(), false, &cancel, &progress, &installer).await;
        let done = match done {
            Ok(done) => done,
            Err(Stop::Failed(reason)) => panic!("install failed: {reason}"),
            Err(Stop::Cancelled) => panic!("cancelled"),
        };
        assert!(done.rebuilt);
        let (root, record) = current(profile.path()).expect("an active runtime");
        assert_eq!(record.commit, done.commit);
        println!(
            "installed {} (harness {}, node {}, embedded {})",
            record.commit, record.version, record.node, record.embedded
        );
        // The recorded digest is the one the locator verifies, so the app would start it.
        locate::verify_runtime(&root, &record.manifest_sha256).unwrap();
        // A second run finds nothing to do.
        let again = install_latest(profile.path(), false, &cancel, &progress, &installer).await.ok().unwrap();
        assert!(!again.rebuilt);
    }
}
