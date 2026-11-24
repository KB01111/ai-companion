//! Profile-owned immutable blobs. Only native commands supply external paths.
use super::models::AssetRef;
use crate::error::{AppError, AppResult};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub const MAX_ASSET_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_INLINE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PdfState {
    Text,
    Visual,
    Described,
}
impl PdfState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Visual => "visual",
            Self::Described => "described",
        }
    }
}

pub fn import(
    conn: &Connection,
    profile: &Path,
    conversation: &str,
    filename: &str,
    source: impl Read,
) -> AppResult<AssetRef> {
    import_cancellable(conn, profile, conversation, filename, source, &tokio_util::sync::CancellationToken::new())
}
pub fn import_cancellable(
    conn: &Connection,
    profile: &Path,
    conversation: &str,
    filename: &str,
    source: impl Read,
    cancel: &tokio_util::sync::CancellationToken,
) -> AppResult<AssetRef> {
    if cancel.is_cancelled() {
        return Err(AppError::InvalidInput("Attachment import cancelled.".into()));
    }
    super::conversations::get(conn, conversation)?;
    if filename.is_empty() || filename.len() > 200 || filename.chars().any(|c| c.is_control() || "/\\:".contains(c)) {
        return Err(AppError::InvalidInput("Choose a simple filename without path characters.".into()));
    }
    let mime = mime_for(filename)?;
    let root = root(profile)?;
    let stage = root.join(format!(".stage-{}", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut out = fs::OpenOptions::new().create_new(true).write(true).open(&stage)?;
        let size = std::io::copy(&mut source.take(MAX_ASSET_BYTES + 1), &mut out)?;
        if size == 0 || size > MAX_ASSET_BYTES {
            return Err(AppError::InvalidInput("Attachments must be between 1 byte and 32 MiB.".into()));
        }
        out.flush()?;
        out.sync_all()?;
        drop(out);
        let bytes = fs::read(&stage)?;
        validate_bytes(mime, &bytes)?;
        if mime == "application/vnd.openxmlformats-officedocument.presentationml.presentation" {
            crate::documents::validate_pptx(&bytes, cancel)?;
        }
        let observation = if mime == "application/pdf" {
            let context = crate::documents::prepare_pdf(filename, &bytes, cancel)?;
            Some((context.text, Some(if context.requires_visual { PdfState::Visual } else { PdfState::Text })))
        } else if mime == "text/plain"
            || mime == "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            || mime == "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        {
            Some((crate::documents::extract(filename, mime, &bytes, cancel)?, None))
        } else {
            None
        };
        if cancel.is_cancelled() {
            return Err(AppError::InvalidInput("Attachment import cancelled.".into()));
        }
        let hash = hex::encode(Sha256::digest(&bytes));
        let target = blob_path(profile, &hash)?;
        if target.exists() {
            verify_file(&target, &hash, size)?;
        } else {
            super::recovery::replace_file(&stage, &target)?;
        }
        let asset = AssetRef {
            id: uuid::Uuid::new_v4().to_string(),
            conversation_id: conversation.into(),
            project_id: None,
            sha256: hash,
            mime: mime.into(),
            size,
            filename: filename.into(),
            provenance: "user".into(),
        };
        insert(conn, &asset)?;
        if let Some((text, state)) = observation {
            save_context_with_pdf_state(conn, &asset.id, &text, state)?;
        }
        Ok(asset)
    })();
    let _ = fs::remove_file(stage);
    result
}
pub fn context(conn: &Connection, id: &str) -> AppResult<Option<String>> {
    let text: Option<String> = conn
        .query_row("SELECT substr(observation,1,200001) FROM asset_context WHERE asset_id=?1", [id], |r| r.get(0))
        .optional()?;
    if text.as_ref().is_some_and(|s| s.len() > crate::documents::MAX_TEXT_BYTES) {
        return Err(AppError::Database("Attachment observation exceeds the supported text limit.".into()));
    }
    Ok(text)
}
pub fn save_context(conn: &Connection, id: &str, text: &str) -> AppResult<()> {
    save_context_with_pdf_state(conn, id, text, None)
}
pub(crate) fn pdf_state(conn: &Connection, id: &str) -> AppResult<Option<PdfState>> {
    let state: Option<String> = conn
        .query_row("SELECT pdf_state FROM asset_context WHERE asset_id=?1", [id], |r| r.get(0))
        .optional()?
        .flatten();
    state
        .map(|state| match state.as_str() {
            "text" => Ok(PdfState::Text),
            "visual" => Ok(PdfState::Visual),
            "described" => Ok(PdfState::Described),
            _ => Err(AppError::Database("Unsupported PDF observation state.".into())),
        })
        .transpose()
}
pub(crate) fn save_context_with_pdf_state(
    conn: &Connection,
    id: &str,
    text: &str,
    state: Option<PdfState>,
) -> AppResult<()> {
    if text.len() > crate::documents::MAX_TEXT_BYTES {
        return Err(AppError::InvalidInput("Attachment observation exceeds the text limit.".into()));
    }
    conn.execute("INSERT INTO asset_context(asset_id,observation,pdf_state) VALUES(?1,?2,?3) ON CONFLICT(asset_id) DO UPDATE SET observation=excluded.observation,pdf_state=excluded.pdf_state",params![id,text,state.map(PdfState::as_str)])?;
    Ok(())
}
pub fn read(conn: &Connection, profile: &Path, conversation: &str, id: &str) -> AppResult<Vec<u8>> {
    let asset = get(conn, conversation, id)?;
    verify_file(&blob_path(profile, &asset.sha256)?, &asset.sha256, asset.size)
}

pub fn root(profile: &Path) -> AppResult<PathBuf> {
    let root = profile.join("assets");
    if !root.exists() {
        fs::create_dir(&root)?;
    }
    if fs::symlink_metadata(&root)?.file_type().is_symlink()
        || !dunce::canonicalize(&root)?.starts_with(dunce::canonicalize(profile)?)
    {
        return Err(AppError::Security("Asset folder leaves the profile.".into()));
    }
    Ok(root)
}

pub fn blob_path(profile: &Path, hash: &str) -> AppResult<PathBuf> {
    if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) {
        return Err(AppError::Security("Invalid asset hash.".into()));
    }
    let path = root(profile)?.join(hash);
    if path.exists()
        && (fs::symlink_metadata(&path)?.file_type().is_symlink()
            || !dunce::canonicalize(&path)?.starts_with(dunce::canonicalize(profile)?))
    {
        return Err(AppError::Security("Asset file leaves the profile.".into()));
    }
    Ok(path)
}

pub fn verify_file(path: &Path, hash: &str, size: u64) -> AppResult<Vec<u8>> {
    if size == 0 || size > MAX_ASSET_BYTES || fs::metadata(path)?.len() != size {
        return Err(AppError::Database("Attachment is missing or damaged. Restore a complete backup.".into()));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(MAX_ASSET_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size || hex::encode(Sha256::digest(&bytes)) != hash {
        return Err(AppError::Database("Attachment checksum failed. Restore a complete backup.".into()));
    }
    Ok(bytes)
}

pub fn get(conn: &Connection, conversation: &str, id: &str) -> AppResult<AssetRef> {
    conn.query_row("SELECT id,conversation_id,project_id,sha256,mime,size,filename,provenance FROM assets WHERE id=?1 AND conversation_id=?2", params![id,conversation], |r| Ok(AssetRef {
        id:r.get(0)?, conversation_id:r.get(1)?, project_id:r.get(2)?, sha256:r.get(3)?, mime:r.get(4)?, size:r.get::<_, i64>(5)? as u64, filename:r.get(6)?, provenance:r.get(7)?
    })).optional()?.ok_or_else(|| AppError::NotFound("Attachment does not belong to this conversation.".into()))
}

fn insert(conn: &Connection, a: &AssetRef) -> AppResult<()> {
    conn.execute("INSERT INTO assets(id,conversation_id,project_id,sha256,mime,size,filename,provenance,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![a.id,a.conversation_id,a.project_id,a.sha256,a.mime,a.size as i64,a.filename,a.provenance,super::now_ms()])?;
    Ok(())
}

/// Called inside the fork transaction; a fresh reference grants only the new conversation access.
pub fn fork_parts(
    conn: &Connection,
    source: &str,
    target: &str,
    parts: &mut [super::models::MessagePart],
) -> AppResult<()> {
    use super::models::MessagePart;
    for part in parts {
        let asset = match part {
            MessagePart::Asset { asset } | MessagePart::Audio { asset, .. } => asset,
            MessagePart::Artifact { artifact } => &mut artifact.asset,
            _ => continue,
        };
        let mut owned = get(conn, source, &asset.id)?;
        owned.id = uuid::Uuid::new_v4().to_string();
        owned.conversation_id = target.into();
        owned.project_id = None;
        insert(conn, &owned)?;
        if let Some(text) = context(conn, &asset.id)? {
            save_context_with_pdf_state(conn, &owned.id, &text, pdf_state(conn, &asset.id)?)?;
        }
        *asset = owned;
    }
    Ok(())
}

pub fn validate_parts(conn: &Connection, conversation: &str, parts: &[super::models::MessagePart]) -> AppResult<()> {
    for asset in parts.iter().filter_map(|p| p.asset()) {
        if &get(conn, conversation, &asset.id)? != asset {
            return Err(AppError::Security("Attachment metadata does not match its owner.".into()));
        }
    }
    Ok(())
}

/// Only hash-named immutable blobs without any owner are eligible. Recovery copies retain blobs.
pub fn cleanup(conn: &Connection, profile: &Path) -> AppResult<()> {
    let candidates = cleanup_candidates(profile)?;
    cleanup_candidates_on(conn, profile, &candidates)
}

/// Blob hashes present on disk. Listing them needs no database access, so startup maintenance
/// does it before taking the connection and the first UI reads do not queue behind the scan.
pub fn cleanup_candidates(profile: &Path) -> AppResult<Vec<String>> {
    if cleanup_blocked(profile) {
        return Ok(Vec::new());
    }
    let mut hashes = Vec::new();
    for entry in fs::read_dir(root(profile)?)? {
        let entry = entry?;
        let hash = entry.file_name().to_string_lossy().into_owned();
        if hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()) && entry.file_type()?.is_file() {
            hashes.push(hash);
        }
    }
    Ok(hashes)
}

/// Removes the listed blobs that no asset row references. The reference check and the removal
/// stay under one connection so a concurrent attach of the same content cannot lose its blob.
pub fn cleanup_candidates_on(conn: &Connection, profile: &Path, hashes: &[String]) -> AppResult<()> {
    if cleanup_blocked(profile) {
        return Ok(());
    }
    for hash in hashes {
        let refs: i64 = conn.query_row("SELECT count(*) FROM assets WHERE sha256=?1", [hash], |r| r.get(0))?;
        if refs == 0 {
            fs::remove_file(blob_path(profile, hash)?)?;
        }
    }
    Ok(())
}

fn cleanup_blocked(profile: &Path) -> bool {
    profile.join("pre-restore.sqlite").exists()
        || profile.join("pre-upgrade.sqlite").exists()
        || profile.join("restore-transaction.json").exists()
        || profile.join("restore-pending.sqlite").exists()
}

pub(crate) fn mime_for(filename: &str) -> AppResult<&'static str> {
    match filename.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "txt" | "md" | "markdown" | "csv" | "json" | "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "log" | "css"
        | "html" | "xml" | "yaml" | "yml" | "toml" | "c" | "cpp" | "h" | "cs" | "go" | "java" | "sql" | "sh"
        | "ps1" => Ok("text/plain"),
        "docx" => Ok("application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
        "xlsx" => Ok("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
        "pptx" => Ok("application/vnd.openxmlformats-officedocument.presentationml.presentation"),
        "png" => Ok("image/png"),
        "jpg" | "jpeg" => Ok("image/jpeg"),
        "webp" => Ok("image/webp"),
        "pdf" => Ok("application/pdf"),
        "wav" => Ok("audio/wav"),
        "mp3" => Ok("audio/mpeg"),
        _ => Err(AppError::InvalidInput(
            "Supported attachments: UTF-8 text/source, CSV, DOCX, XLSX, PPTX, PNG, JPEG, WebP, PDF, WAV and MP3."
                .into(),
        )),
    }
}

fn validate_bytes(mime: &str, bytes: &[u8]) -> AppResult<()> {
    let valid = match mime {
        "text/plain" => std::str::from_utf8(bytes).is_ok() && !bytes.contains(&0),
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => bytes.starts_with(b"\xff\xd8\xff"),
        "image/webp" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
        "application/pdf" => bytes.starts_with(b"%PDF-"),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => bytes.starts_with(b"PK\x03\x04"),
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => bytes.starts_with(b"PK\x03\x04"),
        "audio/wav" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE"),
        "audio/mpeg" => bytes.starts_with(b"ID3") || (bytes.len() >= 2 && bytes[0] == 0xff && bytes[1] & 0xe0 == 0xe0),
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err(AppError::InvalidInput("Attachment contents do not match its supported file type.".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{conversations, Db};

    #[test]
    fn imported_blobs_are_owned_immutable_and_integrity_checked() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            conversations::create(c, "c", None, None, None)?;
            conversations::create(c, "other", None, None, None)?;
            let a = import(c, dir.path(), "c", "note.txt", &b"precious content"[..])?;
            assert_eq!(a.filename, "note.txt");
            assert_eq!(a.mime, "text/plain");
            assert_eq!(a.size, 16);
            assert_eq!(read(c, dir.path(), "c", &a.id)?, b"precious content");
            assert!(read(c, dir.path(), "other", &a.id).is_err());
            assert!(read(c, dir.path(), "c", "../../outside").is_err());
            std::fs::write(dir.path().join("assets").join(&a.sha256), b"tampered")?;
            assert!(read(c, dir.path(), "c", &a.id).is_err());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn invalid_imports_leave_no_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            conversations::create(c, "c", None, None, None)?;
            for (owner, name) in [("c", "../../outside"), ("missing", "note.txt"), ("c", "unsupported.bin")] {
                assert!(import(c, dir.path(), owner, name, &b"hello"[..]).is_err());
            }
            assert!(import(c, dir.path(), "c", "huge.txt", std::io::repeat(b'x').take(MAX_ASSET_BYTES + 1)).is_err());
            assert_eq!(c.query_row("SELECT count(*) FROM assets", [], |r| r.get::<_, i64>(0))?, 0);
            Ok(())
        })
        .unwrap();
    }
}
