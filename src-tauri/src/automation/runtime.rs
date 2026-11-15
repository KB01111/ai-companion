//! Pinned optional managed runtime; never falls back to a user's browser.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::{Path, PathBuf},
};
#[derive(Deserialize)]
pub struct Manifest {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub files: BTreeMap<String, FileHash>,
}
#[derive(Deserialize)]
pub struct FileHash {
    pub sha256: String,
    pub size: u64,
}
pub fn manifest() -> &'static Manifest {
    static M: std::sync::LazyLock<Manifest> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("../../browser-runtime.lock.json")).expect("pinned managed browser")
    });
    &M
}
pub fn location(profile: &Path) -> PathBuf {
    profile.join("browser-runtime").join(&manifest().version)
}
pub fn session_directory(profile: &Path) -> AppResult<PathBuf> {
    let root = profile.join("browser-sessions");
    std::fs::create_dir_all(&root)?;
    safe(&root)?;
    if !dunce::canonicalize(&root)?.starts_with(dunce::canonicalize(profile)?) {
        return Err(denied());
    }
    let directory = root.join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&directory)?;
    Ok(directory)
}
/// Refuses symlinks and reparse points (junctions), so a verified path cannot be redirected.
pub(crate) fn safe(path: &Path) -> AppResult<()> {
    let m = std::fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(denied());
        }
    }
    if m.file_type().is_symlink() {
        return Err(denied());
    }
    Ok(())
}
pub(crate) fn digest(path: &Path, token: &CancellationToken) -> AppResult<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        if token.is_cancelled() {
            return Err(failed());
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}
pub fn verify(profile: &Path, token: &CancellationToken) -> AppResult<PathBuf> {
    if manifest().files.is_empty() || manifest().sha256.len() != 64 {
        return Err(denied());
    }
    let root = location(profile);
    safe(&profile.join("browser-runtime"))?;
    safe(&root)?;
    fn inventory(root: &Path, dir: &Path, files: &mut std::collections::BTreeSet<String>) -> AppResult<()> {
        if files.len() > 5000 {
            return Err(denied());
        }
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            safe(&path)?;
            if path.is_dir() {
                inventory(root, &path, files)?
            } else {
                files.insert(path.strip_prefix(root).map_err(|_| denied())?.to_string_lossy().replace('\\', "/"));
            }
        }
        Ok(())
    }
    let mut installed = std::collections::BTreeSet::new();
    inventory(&root, &root, &mut installed)?;
    if installed != manifest().files.keys().cloned().collect() {
        return Err(denied());
    }
    for (name, hash) in &manifest().files {
        let path = root.join(crate::analysis::runtime::safe_relative(name)?);
        let mut parent = path.parent();
        while let Some(p) = parent {
            if p == root {
                break;
            }
            safe(p)?;
            parent = p.parent();
        }
        safe(&path)?;
        if std::fs::metadata(&path)?.len() != hash.size || digest(&path, token)? != hash.sha256 {
            return Err(denied());
        }
    }
    Ok(root.join("chrome-win64/chrome.exe"))
}
pub async fn install(profile: &Path, token: &CancellationToken) -> AppResult<()> {
    let m = manifest();
    let root = profile.join("browser-runtime");
    std::fs::create_dir_all(&root)?;
    safe(&root)?;
    let stage = root.join(format!("pending-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&stage)?;
    let result = async {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(300))
            .build()
            .map_err(|_| failed())?;
        let response = tokio::select!{biased;_=token.cancelled()=>return Err(failed()),response=client.get(&m.url).send()=>response.map_err(|_|failed())?};
        if !response.status().is_success() || response.content_length().is_some_and(|n| n != m.size) {
            return Err(failed());
        }
        let archive = stage.join("download.zip");
        let mut file = std::fs::File::create(&archive)?;
        let mut size = 0u64;
        let mut hash = Sha256::new();
        use futures_util::StreamExt;
        let mut stream = response.bytes_stream();
        loop {
            let chunk = tokio::select! {biased;_=token.cancelled()=>return Err(failed()),r=stream.next()=>r};
            let Some(chunk) = chunk else { break };
            let chunk = chunk.map_err(|_| failed())?;
            size += chunk.len() as u64;
            if size > m.size {
                return Err(denied());
            }
            hash.update(&chunk);
            file.write_all(&chunk)?;
        }
        drop(file);
        if size != m.size || hex::encode(hash.finalize()) != m.sha256 {
            return Err(denied());
        }
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&archive)?).map_err(|_| failed())?;
        if zip.len() > m.files.len() + 100 {
            return Err(denied());
        }
        for (name, hash) in &m.files {
            if token.is_cancelled() {
                return Err(failed());
            }
            let mut entry = zip.by_name(name).map_err(|_| denied())?;
            if entry.size() != hash.size {
                return Err(denied());
            }
            let path = stage.join(crate::analysis::runtime::safe_relative(name)?);
            std::fs::create_dir_all(path.parent().ok_or_else(failed)?)?;
            let mut out = std::fs::File::create(&path)?;
            std::io::copy(&mut (&mut entry).take(hash.size + 1), &mut out)?;
            drop(out);
            if digest(&path, token)? != hash.sha256 {
                return Err(denied());
            }
        }
        std::fs::remove_file(&archive)?;
        let destination = location(profile);
        if destination.exists() {
            return Err(AppError::InvalidInput(
                "Browser runtime already exists. Remove or repair it with the app closed before reinstalling.".into(),
            ));
        }
        std::fs::rename(&stage, &destination)?;
        Ok(())
    }
    .await;
    if stage.exists() {
        let _ = std::fs::remove_dir_all(&stage);
    }
    result
}
