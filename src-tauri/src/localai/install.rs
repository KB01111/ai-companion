//! What the optional local AI pins, how an installed copy is checked against those pins, and the
//! resumable, checksum-verified downloads that put it there.
//!
//! Everything downloaded is named by SHA-256 in `local-ai.lock.json`, which is compiled in: the
//! llama.cpp release archive and every file taken from it, and each model file (fetched from a
//! fixed Hugging Face commit, so the URL cannot start serving something else). Nothing is trusted
//! because of where it came from.
use crate::error::{AppError, AppResult};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub const SERVER: &str = "llama-server.exe";
/// Space to leave free on the drive on top of a download, so the PC is not filled to the brim.
const DISK_MARGIN: u64 = 512 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub runtime: Runtime,
    pub default_model: String,
    pub models: Vec<ModelPin>,
}
#[derive(Deserialize)]
pub struct Runtime {
    pub name: String,
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub license: String,
    pub files: BTreeMap<String, FileHash>,
}
#[derive(Deserialize)]
pub struct FileHash {
    pub sha256: String,
    pub size: u64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPin {
    pub id: String,
    pub label: String,
    pub description: String,
    pub repo: String,
    /// A full commit of the Hugging Face repository, never a branch name.
    pub revision: String,
    pub file: String,
    pub sha256: String,
    pub size: u64,
    pub license: String,
    /// A rough amount of memory the model needs while it runs, for the user's information.
    pub memory_gb: u32,
    /// The prompt window the server is started with, in tokens. Never more than the model was
    /// trained for: the server would clamp it to that anyway, and the app plans against this number.
    pub context: u32,
}
impl ModelPin {
    pub fn url(&self) -> String {
        format!("https://huggingface.co/{}/resolve/{}/{}", self.repo, self.revision, self.file)
    }
}
impl Manifest {
    pub fn model(&self, id: &str) -> AppResult<&ModelPin> {
        self.models
            .iter()
            .find(|m| m.id == id)
            .ok_or_else(|| AppError::InvalidInput("That model is not one this app can install.".into()))
    }
}
pub fn manifest() -> &'static Manifest {
    static M: std::sync::LazyLock<Manifest> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("../../local-ai.lock.json")).expect("pinned local AI")
    });
    &M
}

pub fn root(profile: &Path) -> PathBuf {
    profile.join("local-ai")
}
pub fn runtime_dir(profile: &Path, r: &Runtime) -> PathBuf {
    root(profile).join("runtime").join(&r.version)
}
pub fn models_dir(profile: &Path) -> PathBuf {
    root(profile).join("models")
}
pub fn model_path(profile: &Path, pin: &ModelPin) -> PathBuf {
    models_dir(profile).join(&pin.file)
}

pub fn integrity(message: &str) -> AppError {
    AppError::Security(format!(
        "The local AI files did not pass their integrity check ({message}). Repair them to download them again."
    ))
}
pub fn download_failed() -> AppError {
    AppError::Io(
        "Could not finish the download. Check your connection and try again; what was already downloaded is kept."
            .into(),
    )
}
pub fn cancelled() -> AppError {
    AppError::InvalidInput("The download was cancelled. Choose it again to continue where it stopped.".into())
}
pub fn plain(path: &Path) -> AppResult<std::fs::Metadata> {
    crate::analysis::runtime::plain_metadata(path).map_err(|_| integrity("linked path"))
}

pub fn digest(path: &Path) -> AppResult<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(hex::encode(hash.finalize()))
}

/// Hosts a pinned download may be served from after redirects: GitHub's release assets and
/// Hugging Face with its file CDN.
pub fn host_allowed(host: &str) -> bool {
    const EXACT: [&str; 5] = [
        "github.com",
        "release-assets.githubusercontent.com",
        "objects.githubusercontent.com",
        "huggingface.co",
        "hf.co",
    ];
    EXACT.contains(&host) || host.ends_with(".hf.co") || host.ends_with(".huggingface.co")
}
/// The address a pin starts from must itself be one of the pinned sources, over HTTPS.
pub fn start_url_allowed(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some_and(host_allowed))
}

pub fn download_client() -> AppResult<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let allowed = attempt.previous().len() <= 4
                && attempt.url().scheme() == "https"
                && attempt.url().host_str().is_some_and(host_allowed);
            if allowed {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .connect_timeout(Duration::from_secs(20))
        // A model is gigabytes, so there is no limit on the whole transfer, only on silence.
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|_| download_failed())
}

/// Free bytes on the drive that holds `path` (or its nearest existing parent).
#[cfg(windows)]
pub fn free_space(path: &Path) -> Option<u64> {
    use ::windows::{core::PCWSTR, Win32::Storage::FileSystem::GetDiskFreeSpaceExW};
    use std::os::windows::ffi::OsStrExt;
    let mut existing = path;
    while !existing.exists() {
        existing = existing.parent()?;
    }
    let wide: Vec<u16> = existing.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut available = 0u64;
    // SAFETY: `wide` is NUL-terminated and outlives the call; the out pointer is a live local.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut available), None, None) }.ok()?;
    Some(available)
}
#[cfg(not(windows))]
pub fn free_space(_path: &Path) -> Option<u64> {
    None
}
fn ensure_room(path: &Path, needed: u64) -> AppResult<()> {
    match free_space(path) {
        Some(free) if free < needed.saturating_add(DISK_MARGIN) => Err(AppError::Io(format!(
            "There is not enough free disk space. About {} GB more is needed here; free some space and try again.",
            (needed + DISK_MARGIN - free).div_ceil(1_000_000_000)
        ))),
        _ => Ok(()),
    }
}

/// Download `url` into `part`, continuing a partly downloaded file when there is one, and leave
/// there only bytes whose SHA-256 and length equal the pin. A wrong download is deleted; a download
/// that was only interrupted or cancelled is kept so the next attempt continues from it.
/// `progress` receives the bytes in the file so far.
pub async fn fetch(
    client: &reqwest::Client,
    url: &str,
    part: &Path,
    sha256: &str,
    size: u64,
    cancel: &AtomicBool,
    progress: &(dyn Fn(u64) + Sync),
) -> AppResult<()> {
    use reqwest::header::{CONTENT_RANGE, RANGE};
    let mut resume_from = match std::fs::symlink_metadata(part) {
        Ok(meta) if !meta.file_type().is_symlink() && meta.is_file() && meta.len() <= size => {
            plain(part)?;
            meta.len()
        }
        Ok(_) => {
            plain(part).and_then(|_| std::fs::remove_file(part).map_err(Into::into))?;
            0
        }
        Err(_) => 0,
    };
    if resume_from == size && size > 0 {
        // Everything arrived before, only the last step did not happen.
        if digest(part)? == sha256 {
            progress(size);
            return Ok(());
        }
        std::fs::remove_file(part)?;
        resume_from = 0;
    }
    ensure_room(part, size - resume_from)?;
    for _ in 0..2 {
        let mut request = client.get(url);
        if resume_from > 0 {
            request = request.header(RANGE, format!("bytes={resume_from}-"));
        }
        let mut response = request.send().await.map_err(|_| download_failed())?;
        let status = response.status();
        if resume_from > 0 && status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            std::fs::remove_file(part)?;
            resume_from = 0;
            continue;
        }
        // A server that ignores the range answers 200 with the whole file: start over then.
        let resumed = resume_from > 0 && status == reqwest::StatusCode::PARTIAL_CONTENT;
        if resumed {
            let starts_here = response
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.starts_with(&format!("bytes {resume_from}-")));
            if !starts_here {
                return Err(download_failed());
            }
        } else if !status.is_success() || status == reqwest::StatusCode::PARTIAL_CONTENT {
            return Err(download_failed());
        }
        let start = if resumed { resume_from } else { 0 };
        if response.content_length().is_some_and(|n| n != size - start) {
            return Err(download_failed());
        }
        let mut hash = Sha256::new();
        if resumed {
            let mut file = std::fs::File::open(part)?;
            let mut buffer = vec![0u8; 1 << 20];
            loop {
                let n = file.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                hash.update(&buffer[..n]);
            }
        }
        let mut file =
            if resumed { std::fs::OpenOptions::new().append(true).open(part)? } else { std::fs::File::create(part)? };
        let mut total = start;
        progress(total);
        while let Some(chunk) = response.chunk().await.map_err(|_| download_failed())? {
            if cancel.load(Ordering::Relaxed) {
                let _ = file.sync_all();
                return Err(cancelled());
            }
            total += chunk.len() as u64;
            if total > size {
                drop(file);
                let _ = std::fs::remove_file(part);
                return Err(integrity("download size"));
            }
            hash.update(&chunk);
            file.write_all(&chunk)?;
            progress(total);
        }
        file.sync_all()?;
        drop(file);
        if total != size {
            // Cut short, not wrong: keep it to continue from.
            return Err(download_failed());
        }
        if hex::encode(hash.finalize()) != sha256 {
            let _ = std::fs::remove_file(part);
            return Err(integrity("download checksum"));
        }
        return Ok(());
    }
    Err(download_failed())
}

/// Check the installed server program and its libraries against the pin. Returns the program.
pub fn verify_runtime(profile: &Path, r: &Runtime) -> AppResult<PathBuf> {
    if !r.files.contains_key(SERVER) || r.sha256.len() != 64 {
        return Err(integrity("pin"));
    }
    let directory = runtime_dir(profile, r);
    if !directory.is_dir() {
        return Err(AppError::NotConfigured("The local AI server is not installed.".into()));
    }
    for folder in [root(profile), root(profile).join("runtime"), directory.clone()] {
        if !plain(&folder)?.is_dir() {
            return Err(integrity("program folder"));
        }
    }
    let mut installed = BTreeSet::new();
    for entry in std::fs::read_dir(&directory)? {
        let path = entry?.path();
        if !plain(&path)?.is_file() {
            return Err(integrity("unexpected entry"));
        }
        installed.insert(path.file_name().unwrap_or_default().to_string_lossy().into_owned());
    }
    if installed != r.files.keys().cloned().collect() {
        return Err(integrity("unexpected or missing file"));
    }
    for (name, hash) in &r.files {
        let path = directory.join(name);
        if std::fs::metadata(&path)?.len() != hash.size || digest(&path)? != hash.sha256 {
            return Err(integrity("changed file"));
        }
    }
    Ok(directory.join(SERVER))
}

/// Download the pinned archive, check it, and install only the pinned files from it.
pub async fn install_runtime(
    profile: &Path,
    r: &Runtime,
    client: &reqwest::Client,
    cancel: &AtomicBool,
    progress: &(dyn Fn(u64) + Sync),
) -> AppResult<()> {
    let base = root(profile).join("runtime");
    std::fs::create_dir_all(&base)?;
    plain(&root(profile))?;
    plain(&base)?;
    // A fixed name so an interrupted download of the same archive continues; anything else is stale.
    let archive = base.join("download.zip.part");
    let stage = base.join(format!("pending-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&stage)?;
    let result = async {
        fetch(client, &r.url, &archive, &r.sha256, r.size, cancel, progress).await?;
        let files = stage.join("files");
        std::fs::create_dir(&files)?;
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&archive)?).map_err(|_| integrity("archive"))?;
        for (name, expected) in &r.files {
            let relative = crate::analysis::runtime::safe_relative(name)?;
            if relative.components().count() != 1 {
                return Err(integrity("pin"));
            }
            let mut entry = zip.by_name(name).map_err(|_| integrity("archive entry"))?;
            if entry.size() != expected.size {
                return Err(integrity("archive entry size"));
            }
            let path = files.join(relative);
            let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
            std::io::copy(&mut (&mut entry).take(expected.size + 1), &mut out)?;
            out.sync_all()?;
            drop(out);
            if digest(&path)? != expected.sha256 {
                return Err(integrity("archive entry checksum"));
            }
        }
        let destination = runtime_dir(profile, r);
        if destination.exists() {
            plain(&destination)?;
            std::fs::remove_dir_all(&destination)?;
        }
        std::fs::rename(&files, &destination)?;
        Ok(())
    }
    .await;
    let _ = std::fs::remove_dir_all(&stage);
    if result.is_ok() {
        let _ = std::fs::remove_file(&archive);
    }
    result
}

/// What was last seen of a model file once it passed its full check. While size and modification
/// time are unchanged the multi-gigabyte file is not read again at every start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct Stamp {
    pub size: u64,
    pub modified_ms: u128,
}
pub fn stamp_of(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
    meta.is_file().then_some(Stamp { size: meta.len(), modified_ms: modified })
}

/// Make sure a model file is the pinned one. `trusted` is the stamp recorded when it last passed.
pub fn verify_model(profile: &Path, pin: &ModelPin, trusted: Option<Stamp>) -> AppResult<(PathBuf, Stamp)> {
    let path = model_path(profile, pin);
    let dir = models_dir(profile);
    if !path.exists() {
        return Err(AppError::NotConfigured(format!("The model {} is not downloaded.", pin.label)));
    }
    plain(&root(profile))?;
    plain(&dir)?;
    if !plain(&path)?.is_file() {
        return Err(integrity("model file"));
    }
    let stamp = stamp_of(&path).ok_or_else(|| integrity("model file"))?;
    if stamp.size != pin.size {
        return Err(integrity("model size"));
    }
    if trusted != Some(stamp) && digest(&path)? != pin.sha256 {
        return Err(integrity("model checksum"));
    }
    Ok((path, stamp))
}

/// Download one model into the models folder, resuming a partial file. Returns its stamp.
pub async fn install_model(
    profile: &Path,
    pin: &ModelPin,
    client: &reqwest::Client,
    cancel: &AtomicBool,
    progress: &(dyn Fn(u64) + Sync),
) -> AppResult<Stamp> {
    let dir = models_dir(profile);
    std::fs::create_dir_all(&dir)?;
    plain(&root(profile))?;
    plain(&dir)?;
    let part = dir.join(format!("{}.part", pin.file));
    fetch(client, &pin.url(), &part, &pin.sha256, pin.size, cancel, progress).await?;
    let destination = model_path(profile, pin);
    if destination.exists() {
        plain(&destination)?;
        std::fs::remove_file(&destination)?;
    }
    std::fs::rename(&part, &destination)?;
    stamp_of(&destination).ok_or_else(|| integrity("model file"))
}
