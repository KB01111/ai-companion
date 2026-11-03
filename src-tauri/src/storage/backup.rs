//! Complete, versioned backups. Immutable blobs are installed before the database commit point.
use super::{assets, recovery};
use crate::error::{AppError, AppResult};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const MAX_DATABASE: u64 = 512 * 1024 * 1024;
const MAX_TOTAL: u64 = 2 * 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 10_002;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: u32,
    schema: i32,
    entries: BTreeMap<String, Entry>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    size: u64,
    sha256: String,
}
fn invalid() -> AppError {
    AppError::InvalidInput("Backup is incomplete, damaged or unsupported. Choose an original complete backup.".into())
}
fn zip_error(_: zip::result::ZipError) -> AppError {
    invalid()
}
fn hash_file(path: &Path) -> AppResult<Entry> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(Entry { size, sha256: hex::encode(hash.finalize()) })
}
fn hash_name(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn allowed(name: &str) -> bool {
    name == "database.sqlite" || name.strip_prefix("assets/").is_some_and(hash_name)
}

/// Startup/reset only, while no import or backup can still be running.
pub fn cleanup_staging(profile: &Path) -> AppResult<()> {
    let canonical = dunce::canonicalize(profile)?;
    for entry in fs::read_dir(profile)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.strip_prefix(".backup-stage-").is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
            && entry.file_type()?.is_dir()
            && !entry.file_type()?.is_symlink()
            && dunce::canonicalize(entry.path())?.starts_with(&canonical)
        {
            fs::remove_dir_all(entry.path())?;
        }
    }
    if profile.join("assets").exists() {
        for entry in fs::read_dir(assets::root(profile)?)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.strip_prefix(".stage-").is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
                && entry.file_type()?.is_file()
                && !entry.file_type()?.is_symlink()
                && dunce::canonicalize(entry.path())?.starts_with(&canonical)
            {
                fs::remove_file(entry.path())?;
            }
        }
    }
    Ok(())
}

struct Scratch(PathBuf);
impl Scratch {
    fn new(profile: &Path) -> AppResult<Self> {
        let path = profile.join(format!(".backup-stage-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        if fs::symlink_metadata(&self.0).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink()) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

fn referenced(conn: &Connection) -> AppResult<BTreeMap<String, u64>> {
    let version: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version < 4 {
        return Ok(BTreeMap::new());
    }
    let mut stmt = conn.prepare("SELECT DISTINCT sha256,size FROM assets")?;
    let values =
        stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
    let mut refs = BTreeMap::new();
    for (hash, size) in values {
        if !hash_name(&hash) || size <= 0 || size as u64 > assets::MAX_ASSET_BYTES {
            return Err(invalid());
        }
        if refs.insert(hash, size as u64).is_some_and(|v| v != size as u64) {
            return Err(invalid());
        }
    }
    Ok(refs)
}

/// Rechecked immediately before the restore database commit point and during crash recovery.
pub fn verify_assets(conn: &Connection, profile: &Path) -> AppResult<()> {
    for (hash, size) in referenced(conn)? {
        assets::verify_file(&assets::blob_path(profile, &hash)?, &hash, size)?;
    }
    Ok(())
}

pub fn write_complete(conn: &Connection, profile: &Path, target: &Path) -> AppResult<()> {
    let scratch = Scratch::new(profile)?;
    let snapshot = scratch.0.join("database.sqlite");
    recovery::backup_to(conn, &snapshot)?;
    let snapshot_conn = Connection::open_with_flags(&snapshot, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let schema = recovery::validate(&snapshot_conn)?;
    let refs = referenced(&snapshot_conn)?;
    if refs.len() + 2 > MAX_ENTRIES {
        return Err(invalid());
    }
    let database = hash_file(&snapshot)?;
    if database.size > MAX_DATABASE {
        return Err(invalid());
    }
    let mut total = database.size;
    let mut manifest = Manifest { format: 1, schema, entries: BTreeMap::from([("database.sqlite".into(), database)]) };
    let temporary = target.with_file_name(format!(".transfer-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut zip = ZipWriter::new(File::create(&temporary)?);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        zip.start_file("database.sqlite", options).map_err(zip_error)?;
        std::io::copy(&mut File::open(&snapshot)?, &mut zip)?;
        for (hash, size) in refs {
            total = total.checked_add(size).ok_or_else(invalid)?;
            if total > MAX_TOTAL {
                return Err(invalid());
            }
            let bytes = assets::verify_file(&assets::blob_path(profile, &hash)?, &hash, size)?;
            let name = format!("assets/{hash}");
            zip.start_file(&name, options).map_err(zip_error)?;
            zip.write_all(&bytes)?;
            manifest.entries.insert(name, Entry { size, sha256: hash });
        }
        zip.start_file("manifest.json", options).map_err(zip_error)?;
        zip.write_all(&serde_json::to_vec(&manifest)?)?;
        let file = zip.finish().map_err(zip_error)?;
        file.sync_all()?;
        drop(file);
        recovery::replace_file(&temporary, target)
    })();
    let _ = fs::remove_file(temporary);
    result
}

pub fn stage_complete(profile: &Path, source: &Path) -> AppResult<()> {
    if profile.join("restore-transaction.json").exists() {
        return Err(AppError::InvalidInput(
            "Restart to finish the pending restore before choosing another backup.".into(),
        ));
    }
    let mut source_file = File::open(source)?;
    if source_file.metadata()?.len() > MAX_TOTAL + 16 * 1024 * 1024 {
        return Err(invalid());
    }
    let mut header = [0; 16];
    source_file.read_exact(&mut header)?;
    if &header == b"SQLite format 3\0" {
        return recovery::stage_restore(profile, source);
    }
    let mut zip = ZipArchive::new(File::open(source)?).map_err(zip_error)?;
    if zip.len() < 2 || zip.len() > MAX_ENTRIES {
        return Err(invalid());
    }
    let mut seen = HashSet::new();
    let mut total = 0u64;
    for index in 0..zip.len() {
        let file = zip.by_index(index).map_err(zip_error)?;
        let name = file.name().map_err(zip_error)?.into_owned();
        if !seen.insert(name.clone())
            || (name != "manifest.json" && !allowed(&name))
            || file.is_dir()
            || file.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000)
        {
            return Err(invalid());
        }
        total = total.checked_add(file.size()).ok_or_else(invalid)?;
        if total > MAX_TOTAL + 4 * 1024 * 1024 {
            return Err(invalid());
        }
    }
    let manifest: Manifest = {
        let file = zip.by_name("manifest.json").map_err(zip_error)?;
        if file.size() > 4 * 1024 * 1024 {
            return Err(invalid());
        }
        let mut bytes = Vec::new();
        file.take(4 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > 4 * 1024 * 1024 {
            return Err(invalid());
        }
        serde_json::from_slice(&bytes).map_err(|_| invalid())?
    };
    if manifest.format != 1
        || manifest.entries.len() + 1 != zip.len()
        || !manifest.entries.contains_key("database.sqlite")
    {
        return Err(invalid());
    }
    let scratch = Scratch::new(profile)?;
    fs::create_dir(scratch.0.join("assets"))?;
    for (name, expected) in &manifest.entries {
        if !allowed(name) || !hash_name(&expected.sha256) || !seen.contains(name) {
            return Err(invalid());
        }
        let limit = if name == "database.sqlite" { MAX_DATABASE } else { assets::MAX_ASSET_BYTES };
        if expected.size == 0 || expected.size > limit {
            return Err(invalid());
        }
        if let Some(hash) = name.strip_prefix("assets/") {
            if hash != expected.sha256 {
                return Err(invalid());
            }
        }
        let file = zip.by_name(name).map_err(zip_error)?;
        if file.size() != expected.size {
            return Err(invalid());
        }
        // `name` is either our literal database name or assets/<64 lowercase hex>, never a path supplied unchecked.
        let destination = scratch.0.join(name);
        let mut output = fs::OpenOptions::new().create_new(true).write(true).open(&destination)?;
        let copied = std::io::copy(&mut file.take(limit + 1), &mut output)?;
        output.sync_all()?;
        drop(output);
        let actual = hash_file(&destination)?;
        if copied != expected.size || actual.sha256 != expected.sha256 {
            return Err(invalid());
        }
    }
    let database = scratch.0.join("database.sqlite");
    let conn = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if recovery::validate(&conn)? != manifest.schema {
        return Err(invalid());
    }
    let refs = referenced(&conn)?;
    if refs.len() + 1 != manifest.entries.len() {
        return Err(invalid());
    }
    verify_assets(&conn, &scratch.0)?;
    drop(conn);
    // New immutable files may become harmless orphans on a crash. The current DB and its blobs stay valid.
    // The existing recovery journal commits the new database only after every referenced blob is durable.
    for (hash, size) in refs {
        let destination = assets::blob_path(profile, &hash)?;
        if destination.exists() {
            assets::verify_file(&destination, &hash, size)?;
        } else {
            recovery::atomic_copy(&scratch.0.join("assets").join(&hash), &destination)?;
        }
    }
    recovery::stage_restore(profile, &database)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{assets, conversations, recovery, Db};
    #[test]
    fn startup_removes_only_owned_abandoned_staging() {
        let dir = tempfile::tempdir().unwrap();
        let stage = dir.path().join(format!(".backup-stage-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&stage).unwrap();
        fs::write(stage.join("database.sqlite"), b"private content").unwrap();
        let assets = assets::root(dir.path()).unwrap();
        let import = assets.join(format!(".stage-{}", uuid::Uuid::new_v4()));
        fs::write(&import, b"private bytes").unwrap();
        let unrelated = dir.path().join(".backup-stage-personal");
        fs::create_dir(&unrelated).unwrap();
        cleanup_staging(dir.path()).unwrap();
        assert!(!stage.exists());
        assert!(!import.exists());
        assert!(unrelated.exists());
    }
    #[test]
    fn full_backup_restores_blob_bytes_and_preserves_old_recovery() {
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let db = Db::open(&source.path().join("companion.db")).unwrap();
        let a = db
            .with(|c| {
                conversations::create(c, "source", None, None, None)?;
                assets::import(c, source.path(), "source", "notes.txt", &b"keep these bytes"[..])
            })
            .unwrap();
        let backup = source.path().join("complete.zip");
        db.with(|c| write_complete(c, source.path(), &backup)).unwrap();
        assert_eq!(&std::fs::read(&backup).unwrap()[..2], b"PK");
        let old = Db::open(&target.path().join("companion.db")).unwrap();
        let old_asset = old
            .with(|c| {
                conversations::create(c, "old", None, None, None)?;
                assets::import(c, target.path(), "old", "old.txt", &b"original"[..])
            })
            .unwrap();
        drop(old);
        stage_complete(target.path(), &backup).unwrap();
        assert!(recovery::apply_staged_restore_with(target.path(), || Err(AppError::Io(
            "injected crash after database install".into()
        )))
        .is_err());
        recovery::apply_staged_restore(target.path()).unwrap();
        let restored = Db::open(&target.path().join("companion.db")).unwrap();
        assert_eq!(restored.with(|c| assets::read(c, target.path(), "source", &a.id)).unwrap(), b"keep these bytes");
        let recovery = Db::open(&target.path().join("pre-restore.sqlite")).unwrap();
        assert_eq!(recovery.with(|c| assets::read(c, target.path(), "old", &old_asset.id)).unwrap(), b"original");
    }
    #[test]
    fn refuses_missing_blobs_before_writing_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        let a = db
            .with(|c| {
                conversations::create(c, "c", None, None, None)?;
                assets::import(c, dir.path(), "c", "n.txt", &b"data"[..])
            })
            .unwrap();
        std::fs::remove_file(dir.path().join("assets").join(a.sha256)).unwrap();
        assert!(db.with(|c| write_complete(c, dir.path(), &dir.path().join("bad.zip"))).is_err());
        assert!(!dir.path().join("bad.zip").exists());
    }

    #[test]
    fn rejects_tampering_traversal_missing_entries_and_future_archive_versions() {
        let source = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            conversations::create(c, "source", None, None, None)?;
            assets::import(c, source.path(), "source", "n.txt", &b"keep"[..])?;
            write_complete(c, source.path(), &source.path().join("valid.zip"))
        })
        .unwrap();
        for attack in ["traversal", "blob", "missing", "future"] {
            let destination = tempfile::tempdir().unwrap();
            let old = Db::open(&destination.path().join("companion.db")).unwrap();
            old.with(|c| {
                conversations::create(c, "original", None, None, None)?;
                Ok(())
            })
            .unwrap();
            drop(old);
            let mut reader = ZipArchive::new(File::open(source.path().join("valid.zip")).unwrap()).unwrap();
            let path = source.path().join(format!("{attack}.zip"));
            let mut writer = ZipWriter::new(File::create(&path).unwrap());
            let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            for index in 0..reader.len() {
                let mut file = reader.by_index(index).unwrap();
                let name = file.name().unwrap().into_owned();
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes).unwrap();
                if attack == "missing" && name.starts_with("assets/") {
                    continue;
                }
                if attack == "blob" && name.starts_with("assets/") {
                    bytes = b"evil".to_vec();
                }
                if attack == "future" && name == "manifest.json" {
                    let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                    value["format"] = 99.into();
                    bytes = serde_json::to_vec(&value).unwrap();
                }
                writer.start_file(name, options).unwrap();
                writer.write_all(&bytes).unwrap();
            }
            if attack == "traversal" {
                writer.start_file("../escaped.txt", options).unwrap();
                writer.write_all(b"bad").unwrap();
            }
            writer.finish().unwrap();
            assert!(stage_complete(destination.path(), &path).is_err(), "{attack}");
            assert!(!destination.path().join("restore-pending.sqlite").exists());
            let untouched = Db::open(&destination.path().join("companion.db")).unwrap();
            assert!(untouched.with(|c| conversations::get(c, "original")).is_ok());
        }
    }
}
