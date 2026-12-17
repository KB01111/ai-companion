//! The compiled manifest is the trust root, never an editable installed receipt or ambient Python.
use crate::error::{AppError, AppResult};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::LazyLock,
};
use tokio_util::sync::CancellationToken;

const MAX_EXPANDED: u64 = 512 * 1024 * 1024;
const MAX_FILES: usize = 20000;
const PATHS: &[u8] = b"python313.zip\n.\nLib\n";
const BOOTSTRAP: &[u8] = include_bytes!("bootstrap.py");
const HEADLESS_OVERLAYS: &[u8] = include_bytes!("../../../tools/analysis-headless/runtime-overlays.zip");
struct PendingDownload(PathBuf);
impl Drop for PendingDownload {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
pub fn access() -> std::sync::Arc<tokio::sync::RwLock<()>> {
    static ACCESS: LazyLock<std::sync::Arc<tokio::sync::RwLock<()>>> =
        LazyLock::new(|| std::sync::Arc::new(tokio::sync::RwLock::new(())));
    ACCESS.clone()
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub id: String,
    pub python_version: String,
    pub archives: Vec<Archive>,
    pub files: BTreeMap<String, Payload>,
    pub overlays: BTreeMap<String, Payload>,
}
#[derive(Deserialize)]
pub struct Archive {
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub destination: String,
    pub package: String,
}
#[derive(Deserialize, Clone)]
pub struct Payload {
    pub sha256: String,
    pub size: u64,
}
pub fn manifest() -> &'static Manifest {
    static M: LazyLock<Manifest> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../../analysis-runtime.lock.json")).expect("bundled runtime manifest")
    });
    &M
}
pub fn trust_identity() -> &'static str {
    static ID: LazyLock<String> = LazyLock::new(|| {
        let mut hash = Sha256::new();
        hash.update(include_bytes!("../../analysis-runtime.lock.json"));
        hash.update(BOOTSTRAP);
        hash.update(b"mxc-process-ui-disabled-2GiB-one-process-exact-files-enumerate-v2");
        hex::encode(hash.finalize())
    });
    &ID
}
pub fn location(profile: &Path) -> PathBuf {
    profile.join("analysis-runtime").join(&manifest().id)
}
fn invalid(message: &str) -> AppError {
    AppError::Security(format!("Analysis runtime integrity failed: {message}. Reinstall the optional runtime."))
}
pub fn check(cancel: &CancellationToken) -> AppResult<()> {
    if cancel.is_cancelled() {
        Err(AppError::InvalidInput("Analysis cancelled.".into()))
    } else {
        Ok(())
    }
}
pub fn safe_relative(raw: &str) -> AppResult<PathBuf> {
    if raw.is_empty() || raw.len() > 220 || raw.contains(['\\', ':', '\0']) || raw.chars().any(char::is_control) {
        return Err(invalid("unsafe payload path"));
    }
    for part in raw.split('/') {
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.ends_with(['.', ' '])
            || part.contains(['"', '<', '>', '|', '?', '*'])
            || [
                "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9",
                "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
            ]
            .contains(&stem.as_str())
        {
            return Err(invalid("unsafe payload path"));
        }
    }
    Ok(PathBuf::from(raw))
}
pub fn plain_metadata(path: &Path) -> AppResult<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(invalid("reparse point"));
        }
    }
    if metadata.file_type().is_symlink() {
        return Err(invalid("symbolic link"));
    }
    Ok(metadata)
}
pub fn lock(path: &Path) -> AppResult<File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1).custom_flags(0x02000000);
    }
    let file = options.open(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{
            Foundation::HANDLE,
            Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION},
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: live owned file handle and writable information buffer.
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
            .map_err(|_| invalid("file identity"))?;
        if file.metadata()?.is_file() && info.nNumberOfLinks != 1 {
            return Err(invalid("hard link"));
        }
    }
    Ok(file)
}
pub struct VerifiedRuntime {
    pub root: PathBuf,
    files: Vec<PathBuf>,
    directories: Vec<PathBuf>,
    _leases: Vec<File>,
}
impl VerifiedRuntime {
    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }
    pub fn directories(&self) -> &[PathBuf] {
        &self.directories
    }
}
pub fn deny_workspace_overlap(root: &Path, workspace: Option<&Path>) -> AppResult<()> {
    let Some(workspace) = workspace else {
        return Ok(());
    };
    let root = dunce::canonicalize(root)?;
    let workspace = dunce::canonicalize(workspace)?;
    #[cfg(windows)]
    fn child_of(child: &Path, parent: &Path) -> bool {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Globalization::{CompareStringOrdinal, CSTR_EQUAL};
        let child = child.as_os_str().encode_wide().collect::<Vec<_>>();
        let mut parent = parent.as_os_str().encode_wide().collect::<Vec<_>>();
        while parent.last().is_some_and(|c| *c == 92 || *c == 47) {
            parent.pop();
        }
        if child.len() < parent.len() || (child.len() > parent.len() && !matches!(child[parent.len()], 92 | 47)) {
            return false;
        }
        // SAFETY: immutable UTF-16 slices; ordinal case folding matches Windows path identity.
        unsafe { CompareStringOrdinal(&child[..parent.len()], &parent, true) == CSTR_EQUAL }
    }
    #[cfg(not(windows))]
    fn child_of(child: &Path, parent: &Path) -> bool {
        child.starts_with(parent)
    }
    if child_of(&root, &workspace) || child_of(&workspace, &root) {
        return Err(AppError::Security(
            "Analysis workspace overlaps the protected runtime namespace. Choose a separate workspace folder.".into(),
        ));
    }
    Ok(())
}
fn expected() -> BTreeMap<String, Payload> {
    let mut files = manifest().files.clone();
    files.extend(manifest().overlays.clone());
    for (name, bytes) in [("python313._pth", PATHS), ("bootstrap.py", BOOTSTRAP)] {
        files.insert(name.into(), Payload { sha256: hex::encode(Sha256::digest(bytes)), size: bytes.len() as u64 });
    }
    files
}
pub fn verify(root: &Path, cancel: &CancellationToken) -> AppResult<VerifiedRuntime> {
    if !root.is_dir() {
        return Err(AppError::InvalidInput(
            "Install the optional analysis runtime to run Python. Nothing is downloaded automatically.".into(),
        ));
    }
    // Lock ancestors as well as files so a rename/reparse replacement cannot alter the approved tree.
    let mut leases = Vec::new();
    for ancestor in [root.parent(), Some(root)].into_iter().flatten() {
        if !plain_metadata(ancestor)?.is_dir() {
            return Err(invalid("runtime directory"));
        }
        leases.push(lock(ancestor)?);
    }
    let expected = expected();
    let mut seen = BTreeSet::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        check(cancel)?;
        for entry in fs::read_dir(dir)? {
            check(cancel)?;
            let path = entry?.path();
            let meta = plain_metadata(&path)?;
            if leases.len() >= MAX_FILES * 2 {
                return Err(invalid("too many runtime entries"));
            }
            leases.push(lock(&path)?);
            if meta.is_dir() {
                pending.push(path);
                continue;
            }
            if !meta.is_file() {
                return Err(invalid("non-file payload"));
            }
            let name =
                path.strip_prefix(root).map_err(|_| invalid("payload escape"))?.to_string_lossy().replace('\\', "/");
            let payload = expected.get(&name).ok_or_else(|| invalid("unexpected file or startup injection"))?;
            if meta.len() != payload.size {
                return Err(invalid("changed library size"));
            }
            let mut hash = Sha256::new();
            let mut reader = leases.last().unwrap();
            let mut buffer = [0u8; 65536];
            loop {
                check(cancel)?;
                let n = reader.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                hash.update(&buffer[..n]);
            }
            if hex::encode(hash.finalize()) != payload.sha256 {
                return Err(invalid("changed interpreter/library bytes"));
            }
            seen.insert(name);
            if leases.len() > MAX_FILES * 2 {
                return Err(invalid("too many runtime entries"));
            }
        }
    }
    if seen.len() != expected.len() {
        return Err(invalid("missing runtime files"));
    }
    let root = dunce::canonicalize(root)?;
    let files = expected.keys().map(|name| root.join(name)).collect::<Vec<_>>();
    let mut directories = BTreeSet::from([root.clone()]);
    for file in &files {
        let mut parent = file.parent();
        while let Some(path) = parent {
            if !path.starts_with(&root) {
                break;
            }
            directories.insert(path.to_path_buf());
            parent = path.parent();
        }
    }
    Ok(VerifiedRuntime { root, files, directories: directories.into_iter().collect(), _leases: leases })
}

pub async fn download(profile: &Path, cancel: &CancellationToken) -> AppResult<PathBuf> {
    let cache = profile.join("analysis-downloads");
    fs::create_dir_all(&cache)?;
    plain_metadata(&cache)?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .map_err(|_| invalid("download client"))?;
    for archive in &manifest().archives {
        check(cancel)?;
        let target = cache.join(safe_relative(&archive.name)?);
        if target.exists() && verify_archive(&target, archive).is_ok() {
            continue;
        }
        let url = url::Url::parse(&archive.url).map_err(|_| invalid("manifest URL"))?;
        if url.scheme() != "https"
            || ![Some("www.python.org"), Some("files.pythonhosted.org")].contains(&url.host_str())
        {
            return Err(invalid("manifest host"));
        }
        let mut response = tokio::select! {_ = cancel.cancelled()=>return Err(AppError::InvalidInput("Runtime installation cancelled.".into())),r=client.get(url).send()=>r.map_err(|_|AppError::Io("Could not download the optional runtime. Try again.".into()))?};
        if !response.status().is_success() {
            return Err(AppError::Io(
                "The pinned runtime download is unavailable. No alternative runtime will be used.".into(),
            ));
        }
        let temporary = cache.join(format!(".download-{}", uuid::Uuid::new_v4()));
        let _cleanup = PendingDownload(temporary.clone());
        let result=async {
            let mut file=fs::OpenOptions::new().create_new(true).write(true).open(&temporary)?;
            let mut count=0u64;
            while let Some(chunk)=tokio::select!{_ = cancel.cancelled()=>return Err(AppError::InvalidInput("Runtime installation cancelled.".into())),r=response.chunk()=>r.map_err(|_|AppError::Io("Runtime download stopped.".into()))?} {
                count+=chunk.len() as u64;
                if count>archive.size {return Err(invalid("download size"));}
                file.write_all(&chunk)?;
            }
            file.sync_all()?;drop(file);
            verify_archive(&temporary,archive)?;
            crate::storage::recovery::replace_file(&temporary,&target)
        }.await;
        let _ = fs::remove_file(&temporary);
        result?;
    }
    Ok(cache)
}
fn verify_archive(path: &Path, archive: &Archive) -> AppResult<()> {
    if !plain_metadata(path)?.is_file() || fs::metadata(path)?.len() != archive.size {
        return Err(invalid("archive size"));
    }
    let mut file = lock(path)?;
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash)?;
    if hex::encode(hash.finalize()) != archive.sha256 {
        return Err(invalid("archive checksum"));
    }
    Ok(())
}

fn apply_headless_overlays(stage: &Path, mut total: u64, cancel: &CancellationToken) -> AppResult<()> {
    let manifest = manifest();
    let mut zip =
        zip::ZipArchive::new(std::io::Cursor::new(HEADLESS_OVERLAYS)).map_err(|_| invalid("headless archive"))?;
    if zip.len() != manifest.overlays.len() || manifest.overlays.is_empty() {
        return Err(invalid("headless archive member count"));
    }
    for (name, payload) in &manifest.overlays {
        check(cancel)?;
        let relative = safe_relative(name)?;
        let original = manifest.files.get(name).ok_or_else(|| invalid("headless archive member"))?;
        total = total
            .checked_sub(original.size)
            .and_then(|bytes| bytes.checked_add(payload.size))
            .filter(|bytes| *bytes <= MAX_EXPANDED)
            .ok_or_else(|| invalid("expanded bytes"))?;
        let mut entry = zip.by_name(name.as_str()).map_err(|_| invalid("headless archive member"))?;
        if entry.is_dir() || entry.is_symlink() || entry.encrypted() || entry.size() != payload.size {
            return Err(invalid("headless archive member metadata"));
        }
        let target = stage.join(relative);
        fs::remove_file(&target)?;
        let mut out = fs::OpenOptions::new().write(true).create_new(true).open(target)?;
        if std::io::copy(&mut entry.by_ref().take(payload.size + 1), &mut out)? != payload.size {
            return Err(invalid("headless archive member size"));
        }
    }
    Ok(())
}

pub fn install_archives(profile: &Path, archives: &Path, cancel: &CancellationToken) -> AppResult<()> {
    let parent = profile.join("analysis-runtime");
    fs::create_dir_all(&parent)?;
    plain_metadata(&parent)?;
    let stage = parent.join(format!(".install-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&stage)?;
    let result = (|| {
        let mut count = 0usize;
        let mut total = 0u64;
        let mut seen = BTreeSet::new();
        for archive in &manifest().archives {
            check(cancel)?;
            let path = archives.join(&archive.name);
            verify_archive(&path, archive)?;
            let mut zip = zip::ZipArchive::new(lock(&path)?).map_err(|_| invalid("archive format"))?;
            for n in 0..zip.len() {
                check(cancel)?;
                let mut entry = zip.by_index(n).map_err(|_| invalid("archive entry"))?;
                if entry.is_symlink() || entry.encrypted() {
                    return Err(invalid("linked/encrypted archive entry"));
                }
                if entry.is_dir() {
                    continue;
                }
                let name = entry.name().map_err(|_| invalid("entry name"))?.into_owned();
                let relative = safe_relative(&name)?;
                if archive.destination.is_empty() && name == "python313._pth" {
                    continue;
                }
                let name =
                    if archive.destination.is_empty() { name } else { format!("{}/{name}", archive.destination) };
                let target = stage.join(&archive.destination).join(relative);
                count += 1;
                total = total.checked_add(entry.size()).ok_or_else(|| invalid("expanded bytes"))?;
                if count > MAX_FILES || total > MAX_EXPANDED || !seen.insert(name.to_ascii_lowercase()) {
                    return Err(invalid("expanded bytes/files/duplicate path"));
                }
                fs::create_dir_all(target.parent().unwrap())?;
                let mut out = fs::OpenOptions::new().write(true).create_new(true).open(target)?;
                let actual = std::io::copy(&mut entry.by_ref().take(MAX_EXPANDED + 1), &mut out)?;
                if actual != entry.size() {
                    return Err(invalid("entry size"));
                }
            }
        }
        apply_headless_overlays(&stage, total, cancel)?;
        fs::write(stage.join("python313._pth"), PATHS)?;
        fs::write(stage.join("bootstrap.py"), BOOTSTRAP)?;
        drop(verify(&stage, cancel)?);
        check(cancel)?;
        let destination = location(profile);
        if destination.exists() {
            plain_metadata(&destination)?;
            // No execution may overlap installation: the command uses shared global job admission.
            fs::remove_dir_all(&destination)?;
        }
        fs::rename(&stage, destination)?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(stage);
    result
}
