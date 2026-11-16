//! Download, verify and unpack a pinned driver; verify it again before every launch.
use super::*;
use crate::automation::runtime::{digest, safe};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

fn denied() -> AppError {
    AppError::Security("The computer-use driver failed verification. Remove it and install it again.".into())
}
fn failed() -> AppError {
    AppError::InvalidInput(
        "The computer-use driver could not be downloaded. Check your connection and try again.".into(),
    )
}

/// GitHub release downloads redirect to its asset storage. Follow only those hops, only over HTTPS.
fn redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let allowed = attempt.previous().len() < 5
            && attempt.url().scheme() == "https"
            && matches!(
                attempt.url().host_str(),
                Some("github.com" | "objects.githubusercontent.com" | "release-assets.githubusercontent.com")
            );
        if allowed {
            attempt.follow()
        } else {
            attempt.stop()
        }
    })
}

/// Checks that exactly the pinned files are installed, unmodified, and returns the executable.
pub fn verify(profile: &Path, id: DriverId, token: &CancellationToken) -> AppResult<PathBuf> {
    let m = manifest(id);
    let dir = location(profile, id);
    for p in [root(profile), root(profile).join(id.key()), dir.clone()] {
        safe(&p).map_err(|_| denied())?;
    }
    let mut installed = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(&dir).map_err(|_| denied())? {
        let path = entry?.path();
        safe(&path).map_err(|_| denied())?;
        if !path.is_file() {
            return Err(denied());
        }
        installed.insert(path.file_name().ok_or_else(denied)?.to_string_lossy().into_owned());
    }
    if installed != m.files.keys().cloned().collect() {
        return Err(denied());
    }
    for (name, hash) in &m.files {
        let path = dir.join(name);
        if std::fs::metadata(&path)?.len() != hash.size || digest(&path, token)? != hash.sha256 {
            return Err(denied());
        }
    }
    Ok(dir.join(&m.executable))
}

pub async fn install(profile: &Path, id: DriverId, token: &CancellationToken) -> AppResult<()> {
    let m = manifest(id);
    let destination = location(profile, id);
    if destination.exists() {
        return verify(profile, id, token).map(|_| ());
    }
    let parent = root(profile).join(id.key());
    std::fs::create_dir_all(&parent)?;
    safe(&root(profile))?;
    safe(&parent)?;
    let stage = parent.join(format!("pending-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&stage)?;
    let result = async {
        let archive = stage.join("download");
        download(m, &archive, token).await?;
        let stage = stage.clone();
        let token = token.clone();
        tokio::task::spawn_blocking(move || unpack(id, &archive, &stage, &token)).await.map_err(|_| failed())??;
        Ok::<_, AppError>(())
    }
    .await;
    let result = result.and_then(|()| {
        std::fs::rename(&stage, &destination)?;
        Ok(())
    });
    if stage.exists() {
        let _ = std::fs::remove_dir_all(&stage);
    }
    result?;
    verify(profile, id, token).map(|_| ())
}

/// Removes the installed driver and its private home (its settings, caches and state).
pub fn remove(profile: &Path, id: DriverId) -> AppResult<()> {
    let dir = root(profile).join(id.key());
    if !dir.exists() {
        return Ok(());
    }
    safe(&root(profile))?;
    safe(&dir)?;
    std::fs::remove_dir_all(&dir).map_err(|error| match error.raw_os_error() {
        // ERROR_ACCESS_DENIED / ERROR_SHARING_VIOLATION: a running driver holds its files open.
        Some(5 | 32) => AppError::InvalidInput(
            "The driver files are still in use. Use Force exit in Settings > Agent > Computer use, then try again."
                .into(),
        ),
        _ => error.into(),
    })
}

async fn download(m: &DriverManifest, to: &Path, token: &CancellationToken) -> AppResult<()> {
    let client = reqwest::Client::builder()
        .redirect(redirects())
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|_| failed())?;
    let response = tokio::select! {biased;_=token.cancelled()=>return Err(failed()),r=client.get(&m.url).send()=>r.map_err(|_|failed())?};
    if !response.status().is_success() || response.content_length().is_some_and(|n| n != m.size) {
        return Err(failed());
    }
    let mut file = std::fs::File::create(to)?;
    let (mut size, mut hash) = (0u64, Sha256::new());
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
    Ok(())
}

/// Extracts exactly the pinned files into `stage`, bounded by their pinned sizes, and checks each
/// hash. Links, directories and anything not pinned are never written.
fn unpack(id: DriverId, archive: &Path, stage: &Path, token: &CancellationToken) -> AppResult<()> {
    let m = manifest(id);
    let mut written = std::collections::BTreeSet::new();
    let mut write = |name: &str, reader: &mut dyn Read| -> AppResult<()> {
        let Some(hash) = m.files.get(name) else { return Ok(()) };
        if !written.insert(name.to_string()) {
            return Err(denied());
        }
        let path = stage.join(crate::analysis::runtime::safe_relative(name).map_err(|_| denied())?);
        let mut out = std::fs::File::create(&path)?;
        let copied = std::io::copy(&mut reader.take(hash.size + 1), &mut out)?;
        drop(out);
        if copied != hash.size || digest(&path, token)? != hash.sha256 {
            return Err(denied());
        }
        Ok(())
    };
    match m.format {
        ArchiveFormat::Exe => {
            let mut file = std::fs::File::open(archive)?;
            write(&m.executable, &mut file)?;
        }
        ArchiveFormat::Zip => {
            let mut zip = zip::ZipArchive::new(std::fs::File::open(archive)?).map_err(|_| denied())?;
            if zip.len() > m.files.len() + 32 {
                return Err(denied());
            }
            for name in m.files.keys() {
                let mut entry = zip.by_name(name).map_err(|_| denied())?;
                if !entry.is_file() {
                    return Err(denied());
                }
                write(name, &mut entry)?;
            }
        }
        ArchiveFormat::TarGz => {
            let gz = flate2::read::GzDecoder::new(std::fs::File::open(archive)?);
            let mut tar = tar::Archive::new(gz);
            for (count, entry) in tar.entries().map_err(|_| denied())?.enumerate() {
                if count > m.files.len() + 32 || token.is_cancelled() {
                    return Err(denied());
                }
                let mut entry = entry.map_err(|_| denied())?;
                if entry.header().entry_type() != tar::EntryType::Regular {
                    continue;
                }
                let name = entry.path().map_err(|_| denied())?.to_string_lossy().trim_start_matches("./").to_string();
                write(&name, &mut entry)?;
            }
        }
    }
    if written.len() != m.files.len() {
        return Err(denied());
    }
    std::fs::remove_file(archive)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_install(profile: &Path, id: DriverId) {
        // Writes files whose names match the pin but whose content does not.
        let dir = location(profile, id);
        std::fs::create_dir_all(&dir).unwrap();
        for name in manifest(id).files.keys() {
            std::fs::write(dir.join(name), b"tampered").unwrap();
        }
    }

    #[test]
    fn tampered_or_extra_files_never_verify() {
        let profile = tempfile::tempdir().unwrap();
        let token = CancellationToken::new();
        assert!(verify(profile.path(), DriverId::AgentDesktop, &token).is_err(), "nothing installed");
        fake_install(profile.path(), DriverId::AgentDesktop);
        assert!(matches!(verify(profile.path(), DriverId::AgentDesktop, &token), Err(AppError::Security(_))));
        remove(profile.path(), DriverId::AgentDesktop).unwrap();
        assert!(!root(profile.path()).join("agent-desktop").exists());
    }

    #[test]
    fn a_tar_member_that_does_not_match_its_pin_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("download");
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            std::fs::File::create(&archive).unwrap(),
            flate2::Compression::fast(),
        ));
        let body = b"not the pinned agent-desktop";
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        builder.append_data(&mut header, "agent-desktop.exe", &body[..]).unwrap();
        builder.into_inner().unwrap().finish().unwrap();
        let stage = dir.path().join("stage");
        std::fs::create_dir(&stage).unwrap();
        let result = unpack(DriverId::AgentDesktop, &archive, &stage, &CancellationToken::new());
        assert!(matches!(result, Err(AppError::Security(_))));
    }
}
