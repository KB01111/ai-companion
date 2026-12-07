//! Validated, atomic data transfers. Paths only come from native dialogs or the resolved profile.

use super::{Db, MIGRATIONS};
use crate::error::{AppError, AppResult};
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

pub struct DataProfile(pub PathBuf);

const RESTORE_TRANSACTION: &str = "restore-transaction.json";

#[derive(serde::Serialize, serde::Deserialize)]
struct RestoreTransaction {
    stage_sha256: String,
    primary_sha256: String,
}

fn file_hash(path: &Path) -> AppResult<String> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    Ok(hex::encode(hash.finalize()))
}

fn finish_restore(profile: &Path) -> AppResult<()> {
    for name in [
        "restore-ready.sqlite",
        "restore-ready.sqlite-wal",
        "restore-ready.sqlite-shm",
        "restore-pending.sqlite",
        "restore-pending.sqlite-wal",
        "restore-pending.sqlite-shm",
        RESTORE_TRANSACTION,
    ] {
        let path = profile.join(name);
        if path.exists() {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

/// Once this record exists the original recovery copy is immutable for this transaction.
fn resume_restore(profile: &Path) -> AppResult<bool> {
    let journal = profile.join(RESTORE_TRANSACTION);
    if !journal.exists() {
        return Ok(false);
    }
    let transaction: RestoreTransaction = serde_json::from_slice(&fs::read(journal)?)?;
    let primary = profile.join("companion.db");
    if primary.exists() && file_hash(&primary)? == transaction.primary_sha256 {
        let installed = Connection::open_with_flags(&primary, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        super::backup::verify_assets(&installed, profile)?;
        drop(installed);
        finish_restore(profile)?;
        return Ok(true);
    }
    let stage = profile.join("restore-pending.sqlite");
    let ready = profile.join("restore-ready.sqlite");
    if !stage.exists()
        || !ready.exists()
        || file_hash(&stage)? != transaction.stage_sha256
        || file_hash(&ready)? != transaction.primary_sha256
    {
        return Err(AppError::Database("Pending restore files changed. Preserve the data folder and recovery copy; close other apps and retry recovery.".into()));
    }
    let prepared = Connection::open_with_flags(&ready, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    validate(&prepared)?;
    super::backup::verify_assets(&prepared, profile)?;
    drop(prepared);
    for suffix in ["-wal", "-shm"] {
        let sidecar = profile.join(format!("companion.db{suffix}"));
        if sidecar.exists() {
            fs::remove_file(sidecar)?;
        }
    }
    replace_file(&ready, &primary)?;
    finish_restore(profile)?;
    Ok(true)
}

fn temporary(target: &Path) -> PathBuf {
    target.with_file_name(format!(".transfer-{}.tmp", uuid::Uuid::new_v4()))
}

pub fn replace_file(source: &Path, target: &Path) -> AppResult<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH};
        let from: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
        let to: Vec<u16> = target.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: both `from` and `to` are NUL-terminated UTF-16 buffers alive for the duration of `MoveFileExW`.
        unsafe {
            MoveFileExW(
                windows::core::PCWSTR(from.as_ptr()),
                windows::core::PCWSTR(to.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        }
        .map_err(|e| AppError::Internal(format!("Could not replace data file: {e}")))?;
    }
    #[cfg(not(windows))]
    fs::rename(source, target)?;
    Ok(())
}

pub fn atomic_write(target: &Path, content: &[u8]) -> AppResult<()> {
    let temp = temporary(target);
    let result = (|| {
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
        file.write_all(content)?;
        file.sync_all()?;
        drop(file);
        replace_file(&temp, target)
    })();
    let _ = fs::remove_file(temp);
    result
}

pub(super) fn atomic_copy(source: &Path, target: &Path) -> AppResult<()> {
    let temp = temporary(target);
    let result = (|| {
        let mut dest = fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
        std::io::copy(&mut fs::File::open(source)?, &mut dest)?;
        dest.sync_all()?;
        drop(dest);
        replace_file(&temp, target)
    })();
    let _ = fs::remove_file(temp);
    result
}

pub fn validate(conn: &Connection) -> AppResult<i32> {
    let integrity: String = conn.pragma_query_value(None, "integrity_check", |r| r.get(0))?;
    if integrity != "ok" {
        return Err(AppError::Database("Backup failed its integrity check.".into()));
    }
    let version: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if !(1..=MIGRATIONS.last().unwrap().version).contains(&version) {
        return Err(AppError::Database(
            "Unsupported backup schema. Use a backup from this version or upgrade the app.".into(),
        ));
    }
    // Reject unrelated or incomplete SQLite files before touching the primary.
    for statement in [
        "SELECT id,title,provider,model,model_settings_json,workspace_path,archived,created_at,updated_at FROM conversations LIMIT 0",
        "SELECT id,conversation_id,parent_id,role,content_json,search_text,status,stop_reason,provider,model,usage_json,error_text,created_at FROM messages LIMIT 0",
        "SELECT key,value_json,updated_at FROM settings LIMIT 0",
        "SELECT provider,fetched_at,models_json FROM model_cache LIMIT 0",
        "SELECT id,conversation_id,assistant_message_id,provider,model,status,error_text,started_at,finished_at FROM runs LIMIT 0",
        "SELECT id,run_id,conversation_id,tool_call_id,tool_name,params_hash,summary,state,requested_at,expires_at,decided_at FROM approvals LIMIT 0",
        "SELECT id,run_id,conversation_id,tool_call_id,tool_name,args_summary,status,error_text,started_at,finished_at FROM tool_executions LIMIT 0",
        "SELECT id,at,kind,run_id,subject,detail_json FROM audit_log LIMIT 0",
    ] {
        conn.prepare(statement)?;
    }
    let expected = Connection::open_in_memory()?;
    for migration in MIGRATIONS.iter().filter(|m| m.version <= version) {
        expected.execute_batch(migration.sql)?;
    }
    if trigger_schema(conn)? != trigger_schema(&expected)? {
        return Err(AppError::Database("Backup has an unsupported schema (unexpected triggers).".into()));
    }
    if table_schema(conn)? != table_schema(&expected)? {
        return Err(AppError::Database(
            "Backup table schema does not match its version. Use an original app backup.".into(),
        ));
    }
    Ok(version)
}

fn table_schema(conn: &Connection) -> AppResult<Vec<(String, String)>> {
    let mut stmt = conn
        .prepare("SELECT name,sql FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")?;
    let rows = stmt
        .query_map([], |r| {
            let sql: String = r.get(1)?;
            Ok((r.get(0)?, sql.split_whitespace().collect::<Vec<_>>().join(" ")))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn trigger_schema(conn: &Connection) -> AppResult<Vec<(String, String, String)>> {
    let mut statement =
        conn.prepare("SELECT name,tbl_name,sql FROM sqlite_master WHERE type='trigger' ORDER BY name")?;
    let rows = statement
        .query_map([], |row| {
            let sql: String = row.get(2)?;
            // App source checkouts may use either line ending. All other trigger
            // bytes must match the shipped migration, including its complete body.
            Ok((row.get(0)?, row.get(1)?, sql.replace("\r\n", "\n")))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn backup_to(conn: &Connection, target: &Path) -> AppResult<()> {
    if let Some(source) = conn.path().filter(|v| !v.is_empty()) {
        if target.exists() && dunce::canonicalize(target)? == dunce::canonicalize(source)? {
            return Err(AppError::InvalidInput("Choose a different file from the active database.".into()));
        }
    }
    let temp = temporary(target);
    let result = (|| {
        let mut dest = Connection::open(&temp)?;
        rusqlite::backup::Backup::new(conn, &mut dest)?.run_to_completion(128, Duration::from_millis(5), None)?;
        validate(&dest)?;
        drop(dest);
        fs::OpenOptions::new().write(true).open(&temp)?.sync_all()?;
        replace_file(&temp, target)
    })();
    let _ = fs::remove_file(temp);
    result
}

pub fn stage_restore(profile: &Path, source: &Path) -> AppResult<()> {
    if profile.join(RESTORE_TRANSACTION).exists() {
        return Err(AppError::Database("A restore is already being installed. Close other apps using this data folder and restart to finish it before choosing another backup.".into()));
    }
    let source = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    validate(&source)?;
    super::backup::verify_assets(&source, profile)?;
    backup_to(&source, &profile.join("restore-pending.sqlite"))?;
    drop(source);
    // Explicit recovery replaces an earlier pending reset, including a damaged reset stage.
    let reset = profile.join("reset-pending.sqlite");
    if reset.exists() {
        fs::remove_file(reset)?;
    }
    Ok(())
}

pub fn stage_reset(profile: &Path) -> AppResult<()> {
    let empty = Db::open_in_memory()?;
    empty.with(|c| backup_to(c, &profile.join("reset-pending.sqlite")))
}

pub fn apply_staged_reset(profile: &Path) -> AppResult<()> {
    let staged = profile.join("reset-pending.sqlite");
    if !staged.exists() {
        return Ok(());
    }
    super::backup::cleanup_staging(profile)?;
    let conn = Connection::open_with_flags(&staged, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    validate(&conn)?;
    drop(conn);
    let scratch = profile.join("sandbox");
    if scratch.exists() && !dunce::canonicalize(&scratch)?.starts_with(dunce::canonicalize(profile)?) {
        return Err(AppError::Security("Scratch folder leaves the data profile.".into()));
    }
    // Fixed internal names only, all rooted in the resolved profile. Never follow a scratch symlink.
    for name in [
        "companion.db-wal",
        "companion.db-shm",
        "pre-restore.sqlite",
        "pre-restore.sqlite-wal",
        "pre-restore.sqlite-shm",
        "pre-upgrade.sqlite",
        "pre-upgrade.sqlite-wal",
        "pre-upgrade.sqlite-shm",
        "restore-pending.sqlite",
        "restore-pending.sqlite-wal",
        "restore-pending.sqlite-shm",
        "restore-ready.sqlite",
        "restore-ready.sqlite-wal",
        "restore-ready.sqlite-shm",
        RESTORE_TRANSACTION,
        ".window-state.json",
        "window-state.json",
    ] {
        let path = profile.join(name);
        if path.exists() {
            fs::remove_file(path)?;
        }
    }
    // Rotated upgrade backups (`pre-upgrade-<unix_ms>.sqlite`) hold the same user data as the latest one.
    for entry in fs::read_dir(profile)? {
        let path = entry?.path();
        let rotated = path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
            n.strip_prefix("pre-upgrade-")
                .and_then(|rest| rest.strip_suffix(".sqlite"))
                .is_some_and(|stamp| !stamp.is_empty() && stamp.bytes().all(|b| b.is_ascii_digit()))
        });
        if rotated && path.is_file() {
            fs::remove_file(path)?;
        }
    }
    if scratch.exists() {
        fs::remove_dir_all(scratch)?;
    }
    for name in ["assets", "vectors", "prime-checkpoints"] {
        let folder = profile.join(name);
        if folder.exists() {
            if fs::symlink_metadata(&folder)?.file_type().is_symlink()
                || !dunce::canonicalize(&folder)?.starts_with(dunce::canonicalize(profile)?)
            {
                return Err(AppError::Security(format!("{name} folder leaves the data profile.")));
            }
            fs::remove_dir_all(folder)?;
        }
    }
    for entry in fs::read_dir(profile)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(".transfer-")
            && (name.ends_with(".tmp") || name.ends_with(".tmp-wal") || name.ends_with(".tmp-shm"))
            && entry.file_type()?.is_file()
        {
            fs::remove_file(entry.path())?;
        }
    }
    replace_file(&staged, &profile.join("companion.db"))
}

/// Operational metadata expires after 90 days; conversation/messages are never aged out.
pub fn retain_operational(conn: &Connection, now: i64) -> AppResult<()> {
    let before = now - 90 * 24 * 60 * 60 * 1000;
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM audit_log WHERE at < ?1 OR run_id IN (SELECT id FROM runs WHERE started_at < ?1 AND status != 'running')",[before])?;
    tx.execute("DELETE FROM approvals WHERE (requested_at < ?1 OR run_id IN (SELECT id FROM runs WHERE started_at < ?1)) AND run_id NOT IN (SELECT id FROM runs WHERE status='running')",[before])?;
    tx.execute("DELETE FROM tool_executions WHERE (started_at < ?1 OR run_id IN (SELECT id FROM runs WHERE started_at < ?1)) AND run_id NOT IN (SELECT id FROM runs WHERE status='running')",[before])?;
    tx.execute("DELETE FROM runs WHERE started_at < ?1 AND status != 'running'", [before])?;
    tx.execute(
        "DELETE FROM schedule_runs WHERE created_at < ?1 AND status NOT IN ('claimed','running','awaitingApproval')",
        [before],
    )?;
    tx.execute(
        "DELETE FROM run_queue WHERE updated_at < ?1 AND state IN ('done','failed','cancelled','interrupted')",
        [before],
    )?;
    tx.execute(
        // Damaged records are never swept: json_extract would fail on them, and they are kept for recovery.
        "DELETE FROM capability_jobs WHERE updated_at < ?1 AND CASE WHEN json_valid(state_json) THEN json_extract(state_json,'$.status') != 'running' ELSE 0 END",
        [before],
    )?;
    tx.commit()?;
    Ok(())
}

/// One sweep per day while the tray app lives; never replay missed sweeps after sleep.
pub async fn maintain_operational(db: Db) {
    let daily = Duration::from_secs(24 * 60 * 60);
    let mut ticks = tokio::time::interval_at(tokio::time::Instant::now() + daily, daily);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        ticks.tick().await;
        if let Err(error) = db.call(|c| retain_operational(c, super::now_ms())).await {
            super::diagnostics::record(error.code());
            tracing::warn!(code=?error.code(),"operational retention failed; retrying next day");
        }
    }
}

/// Runs before the primary connection is opened, including recovery from a corrupt primary.
pub fn apply_staged_restore(profile: &Path) -> AppResult<()> {
    apply_staged_restore_with(profile, || Ok(()))
}

pub(super) fn apply_staged_restore_with(
    profile: &Path,
    after_install: impl FnOnce() -> AppResult<()>,
) -> AppResult<()> {
    if resume_restore(profile)? {
        return Ok(());
    }
    let staged = profile.join("restore-pending.sqlite");
    if !staged.exists() {
        return Ok(());
    }
    // The stage stays immutable across crashes; migrations/permission clearing use a disposable copy.
    let source = Connection::open_with_flags(&staged, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    validate(&source)?;
    let working = temporary(&staged);
    backup_to(&source, &working)?;
    drop(source);
    let result = apply_restore_copy(profile, &staged, &working, after_install);
    for suffix in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{suffix}", working.display()));
    }
    result
}

fn apply_restore_copy(
    profile: &Path,
    staged: &Path,
    working: &Path,
    after_install: impl FnOnce() -> AppResult<()>,
) -> AppResult<()> {
    let db = Db::open(working)?;
    db.with(|c| {
        validate(c)?;
        super::backup::verify_assets(c, profile)?;
        clear_restored_permissions(c)?;
        Ok(())
    })?;
    let primary = profile.join("companion.db");
    if primary.exists() {
        let recovery = profile.join("pre-restore.sqlite");
        // A previous interrupted recovery must not leave a journal beside the new recovery copy.
        for suffix in ["-wal", "-shm"] {
            let path = profile.join(format!("pre-restore.sqlite{suffix}"));
            if path.exists() {
                fs::remove_file(path)?;
            }
        }
        // Even a failed SQLite validation may mutate SHM. Preserve original bytes before opening it.
        atomic_copy(&primary, &recovery)?;
        for suffix in ["-wal", "-shm"] {
            let sidecar = profile.join(format!("companion.db{suffix}"));
            if sidecar.exists() {
                atomic_copy(&sidecar, &profile.join(format!("pre-restore.sqlite{suffix}")))?;
            }
        }
        let current = Connection::open(&primary)?;
        if validate(&current).is_ok() {
            backup_to(&current, &recovery)?;
            current.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
            for suffix in ["-wal", "-shm"] {
                let path = profile.join(format!("pre-restore.sqlite{suffix}"));
                if path.exists() {
                    fs::remove_file(path)?;
                }
            }
        }
        drop(current);
    }
    // Build the replacement fully before removing stale primary sidecars.
    let ready = profile.join("restore-ready.sqlite");
    db.with(|c| backup_to(c, &ready))?;
    drop(db);
    let transaction = RestoreTransaction { stage_sha256: file_hash(staged)?, primary_sha256: file_hash(&ready)? };
    atomic_write(&profile.join(RESTORE_TRANSACTION), &serde_json::to_vec(&transaction)?)?;
    for suffix in ["-wal", "-shm"] {
        let file = profile.join(format!("companion.db{suffix}"));
        if file.exists() {
            fs::remove_file(file)?;
        }
    }
    replace_file(&ready, &primary)?;
    after_install()?;
    finish_restore(profile)
}

fn clear_restored_permissions(c: &mut Connection) -> AppResult<()> {
    let tx = c.transaction()?;
    tx.execute("UPDATE conversations SET workspace_path=NULL", [])?;
    tx.execute("DELETE FROM approvals", [])?;
    tx.execute("DELETE FROM tool_executions", [])?;
    for (table,sql) in [
        ("mcp_connectors","UPDATE mcp_connectors SET config_json=json_set(config_json,'$.enabled',json('false'))"),
        ("plugins","UPDATE plugins SET enabled=0"),
        ("local_schedules","UPDATE local_schedules SET config_json=json_set(config_json,'$.paused',json('true'),'$.catchUp',json('false'))"),
        ("schedule_runs","UPDATE schedule_runs SET status=CASE WHEN status IN ('claimed','running','awaitingApproval') THEN 'interruptedInspect' ELSE status END,job_id=NULL"),
        ("vector_sync_state","INSERT INTO vector_sync_state(key,value) VALUES('remote_paused','1') ON CONFLICT(key) DO UPDATE SET value='1'"),
        ("prime_runtime_sessions","UPDATE prime_runtime_sessions SET state='invalid',revision=revision+1,error_text='Host authority changed by restore' WHERE state<>'invalid'"),
        ("agent_profiles","UPDATE agent_profiles SET remote_embeddings_enabled=0,sync_enabled=0,revision=revision+1"),
        ("memory_transfer_grants","DELETE FROM memory_transfer_grants"),
        ("run_queue","DELETE FROM run_queue"),
    ] {
        let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",[table],|r|r.get(0))?;
        if exists{tx.execute(sql,[])?;}
    }
    let memory_consent_columns: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('memories') WHERE name='remote_embedding_eligible')",
        [],
        |row| row.get(0),
    )?;
    if memory_consent_columns {
        tx.execute("UPDATE memories SET remote_embedding_eligible=0,sync_eligible=0", [])?;
    }
    let coding_exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='coding_workspaces')",
        [],
        |row| row.get(0),
    )?;
    if coding_exists {
        super::coding_workspaces::invalidate_restored(&tx)?;
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_memory_data_does_not_restore_network_transfer_consent() {
        let db = crate::storage::Db::open_in_memory().unwrap();
        db.with(|conn| {
            crate::storage::conversations::create(conn,"c",None,None,None)?;
            conn.execute("INSERT INTO memories(id,scope,body,status,profile_id,remote_embedding_eligible,sync_eligible,updated_at) VALUES('m','profile','Keep approved local data','approved','personal',1,1,1)",[])?;
            conn.execute("UPDATE agent_profiles SET remote_embeddings_enabled=1,sync_enabled=1 WHERE id='personal'",[])?;
            conn.execute("INSERT INTO memory_transfer_grants(profile_id,memory_id,memory_revision,kind,destination_hash,record_hash,review_hash,updated_at) VALUES('personal','m',1,'embedding',?1,?1,?1,1)",["a".repeat(64)])?;
            clear_restored_permissions(conn)?;
            assert_eq!(conn.query_row("SELECT count(*) FROM memory_transfer_grants",[],|row|row.get::<_,i64>(0))?,0);
            assert_eq!(conn.query_row("SELECT remote_embeddings_enabled+sync_enabled FROM agent_profiles WHERE id='personal'",[],|row|row.get::<_,i64>(0))?,0);
            assert_eq!(conn.query_row("SELECT remote_embedding_eligible+sync_eligible FROM memories WHERE id='m'",[],|row|row.get::<_,i64>(0))?,0);
            assert_eq!(conn.query_row("SELECT body FROM memories WHERE id='m' AND status='approved'",[],|row|row.get::<_,String>(0))?,"Keep approved local data");
            Ok(())
        }).unwrap();
    }
    #[test]
    fn restore_pauses_vector_upload_until_credentials_are_reconfirmed() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            clear_restored_permissions(c)?;
            let paused: String =
                c.query_row("SELECT value FROM vector_sync_state WHERE key='remote_paused'", [], |r| r.get(0))?;
            assert_eq!(paused, "1");
            Ok(())
        })
        .unwrap();
    }
    #[test]
    fn restore_invalidates_prime_state_without_replaying_or_erasing_saved_history() {
        use crate::storage::{
            audit,
            prime_sessions::{self, Checkpoint, Scope},
        };
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            conversations::create(c, "prime-owner", None, None, None)?;
            c.execute("INSERT INTO messages(id,conversation_id,role,status,created_at) VALUES('prime-answer','prime-owner','assistant','running',0)", [])?;
            audit::run_started(c, "prime-run", "prime-owner", "prime-answer", "openai", "model")?;
            let scope = Scope { conversation_id: "prime-owner", branch_id: "branch", profile_id: "personal", workspace_id: "scratch", runtime_id: "runtime" };
            prime_sessions::begin(c, &scope, "prime-run", "session", "prime-answer")?;
            c.execute("UPDATE messages SET status='complete' WHERE id='prime-answer'", [])?;
            audit::run_finished(c, "prime-run", "completed", None)?;
            let checkpoint = Checkpoint::new(uuid::Uuid::new_v4(), "0".repeat(64), 1)?;
            prime_sessions::complete(c, "prime-run", 1, &checkpoint, None)?;
            assert!(prime_sessions::find_ready(c, &scope, "prime-answer", None)?.is_some());
            clear_restored_permissions(c)?;
            assert!(prime_sessions::find_ready(c, &scope, "prime-answer", None)?.is_none());
            assert!(prime_sessions::ready_checkpoint_ids(c)?.is_empty());
            assert_eq!(c.query_row("SELECT status FROM messages WHERE id='prime-answer'", [], |row| row.get::<_, String>(0))?, "complete");
            assert_eq!(c.query_row("SELECT count(*) FROM tool_executions", [], |row| row.get::<_, i64>(0))?, 0);
            Ok(())
        }).unwrap();
    }
    #[test]
    fn restore_disables_connectors_pauses_schedules_and_rolls_back_all_permissions() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c|{super::super::conversations::create(c,"restore-owner",None,None,Some("owned-workspace"))?;c.execute("INSERT INTO mcp_connectors VALUES('connector','{\"enabled\":true,\"tools\":[]}')",[])?;c.execute("INSERT INTO local_schedules VALUES('schedule','restore-owner','{\"paused\":false,\"catchUp\":true}')",[])?;c.execute("INSERT INTO schedule_runs VALUES('run','schedule','restore-owner',0,'awaitingApproval',0,'old-job')",[])?;c.execute_batch("CREATE TRIGGER reject_restore_schedule BEFORE UPDATE ON local_schedules BEGIN SELECT RAISE(FAIL,'owned restore failure'); END;")?;assert!(clear_restored_permissions(c).is_err());assert_eq!(c.query_row("SELECT workspace_path FROM conversations WHERE id='restore-owner'",[],|r|r.get::<_,String>(0))?,"owned-workspace");assert!(c.query_row("SELECT json_extract(config_json,'$.enabled') FROM mcp_connectors",[],|r|r.get::<_,bool>(0))?);c.execute_batch("DROP TRIGGER reject_restore_schedule")?;clear_restored_permissions(c)?;assert!(!c.query_row("SELECT json_extract(config_json,'$.enabled') FROM mcp_connectors",[],|r|r.get::<_,bool>(0))?);let state:(bool,bool)=c.query_row("SELECT json_extract(config_json,'$.paused'),json_extract(config_json,'$.catchUp') FROM local_schedules",[],|r|Ok((r.get(0)?,r.get(1)?)))?;assert_eq!(state,(true,false));let run:(String,Option<String>)=c.query_row("SELECT status,job_id FROM schedule_runs",[],|r|Ok((r.get(0)?,r.get(1)?)))?;assert_eq!(run,("interruptedInspect".into(),None));Ok(())}).unwrap();
    }
    #[test]
    fn restore_permission_clear_accepts_legacy_schema_without_integration_tables() {
        let mut c = Connection::open_in_memory().unwrap();
        super::super::migrate(&mut c, &MIGRATIONS[..9]).unwrap();
        assert_eq!(c.pragma_query_value(None, "user_version", |r| r.get::<_, i32>(0)).unwrap(), 9);
        clear_restored_permissions(&mut c).unwrap();
    }
    use crate::storage::{conversations, Db};

    #[test]
    fn installed_restore_retry_never_recaptures_original_recovery_copy() {
        for phase in ["installed", "stage-cleaned", "prepared"] {
            let dir = tempfile::tempdir().unwrap();
            let primary = dir.path().join("companion.db");
            let db = Db::open(&primary).unwrap();
            db.with(|c| {
                conversations::create(c, "original", None, None, None)?;
                Ok(())
            })
            .unwrap();
            drop(db);
            let backup = dir.path().join("backup.sqlite");
            let db = Db::open(&backup).unwrap();
            db.with(|c| {
                conversations::create(c, "restored", None, None, Some("C:/private"))?;
                Ok(())
            })
            .unwrap();
            drop(db);
            stage_restore(dir.path(), &backup).unwrap();
            assert!(apply_staged_restore_with(dir.path(), || Err(AppError::Io(
                "injected stop after primary replacement".into()
            )))
            .is_err());
            assert!(dir.path().join("restore-pending.sqlite").exists());
            assert!(stage_restore(dir.path(), &backup).is_err(), "pending transaction cannot be replaced");
            let original_recovery = file_hash(&dir.path().join("pre-restore.sqlite")).unwrap();
            match phase {
                "stage-cleaned" => fs::remove_file(dir.path().join("restore-pending.sqlite")).unwrap(),
                "prepared" => {
                    replace_file(&primary, &dir.path().join("restore-ready.sqlite")).unwrap();
                    atomic_copy(&dir.path().join("pre-restore.sqlite"), &primary).unwrap();
                }
                _ => {}
            }
            apply_staged_restore(dir.path()).unwrap();
            assert_eq!(file_hash(&dir.path().join("pre-restore.sqlite")).unwrap(), original_recovery, "{phase}");
            let recovery = Db::open(&dir.path().join("pre-restore.sqlite")).unwrap();
            assert!(recovery.with(|c| conversations::get(c, "original")).is_ok());
            assert!(recovery.with(|c| conversations::get(c, "restored")).is_err());
            let restored = Db::open(&primary).unwrap();
            assert_eq!(restored.with(|c| conversations::get(c, "restored")).unwrap().workspace_path, None);
            assert!(!dir.path().join("restore-pending.sqlite").exists());
            assert!(!dir.path().join(RESTORE_TRANSACTION).exists());
        }
    }

    #[test]
    fn installed_restore_retry_preserves_corrupt_original_bytes_and_sidecars() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("companion.db"), b"original corrupt database").unwrap();
        fs::write(dir.path().join("companion.db-wal"), b"original wal").unwrap();
        fs::write(dir.path().join("companion.db-shm"), b"original shm").unwrap();
        let backup = dir.path().join("backup.sqlite");
        drop(Db::open(&backup).unwrap());
        stage_restore(dir.path(), &backup).unwrap();
        assert!(apply_staged_restore_with(dir.path(), || Err(AppError::Io("injected cleanup failure".into()))).is_err());
        apply_staged_restore(dir.path()).unwrap();
        assert!(fs::read(dir.path().join("pre-restore.sqlite")).unwrap() == b"original corrupt database");
        assert!(fs::read(dir.path().join("pre-restore.sqlite-wal")).unwrap() == b"original wal");
        assert!(fs::read(dir.path().join("pre-restore.sqlite-shm")).unwrap() == b"original shm");
    }

    #[test]
    fn prepared_restore_from_a_future_app_is_refused_without_overwriting_primary() {
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("companion.db");
        drop(Db::open(&primary).unwrap());
        let backup = dir.path().join("backup.sqlite");
        drop(Db::open(&backup).unwrap());
        stage_restore(dir.path(), &backup).unwrap();
        assert!(apply_staged_restore_with(dir.path(), || Err(AppError::Io("stop".into()))).is_err());
        let ready = dir.path().join("restore-ready.sqlite");
        replace_file(&primary, &ready).unwrap();
        atomic_copy(&dir.path().join("pre-restore.sqlite"), &primary).unwrap();
        let conn = Connection::open(&ready).unwrap();
        conn.pragma_update(None, "user_version", 999).unwrap();
        drop(conn);
        let journal = dir.path().join(RESTORE_TRANSACTION);
        let mut transaction: RestoreTransaction = serde_json::from_slice(&fs::read(&journal).unwrap()).unwrap();
        transaction.primary_sha256 = file_hash(&ready).unwrap();
        atomic_write(&journal, &serde_json::to_vec(&transaction).unwrap()).unwrap();
        let original = file_hash(&primary).unwrap();
        assert!(apply_staged_restore(dir.path()).is_err());
        assert_eq!(file_hash(&primary).unwrap(), original);
    }

    #[tokio::test(start_paused = true)]
    async fn long_lived_sessions_prune_after_a_day_without_repeating_startup() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            conversations::create(c, "kept", None, None, None)?;
            super::super::audit::log(c, "expired", None, None, serde_json::json!({}))?;
            c.execute("UPDATE audit_log SET at=1", [])?;
            Ok(())
        })
        .unwrap();
        let worker = tokio::spawn(maintain_operational(db.clone()));
        tokio::task::yield_now().await;
        let count =
            || db.with(|c| Ok(c.query_row("SELECT count(*) FROM audit_log", [], |r| r.get::<_, i64>(0))?)).unwrap();
        assert_eq!(count(), 1, "no immediate repeated startup sweep");
        tokio::time::advance(Duration::from_secs(24 * 60 * 60)).await;
        for _ in 0..200 {
            let remaining = db
                .call(|c| Ok(c.query_row("SELECT count(*) FROM audit_log", [], |r| r.get::<_, i64>(0))?))
                .await
                .unwrap();
            if remaining == 0 {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(count(), 0, "a long-lived process must expire operational metadata");
        assert!(db.with(|c| conversations::get(c, "kept")).is_ok());
        worker.abort();
    }

    #[test]
    fn retention_keeps_chats_but_removes_all_children_of_expired_runs() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            conversations::create(c, "keep", None, None, None)?;
            super::super::audit::run_started(c, "expired", "keep", "m", "openai", "m")?;
            super::super::audit::run_finished(c, "expired", "completed", None)?;
            super::super::audit::tool_started(c, "tool", "expired", "keep", "call", "read", "path")?;
            super::super::audit::log(c, "test", Some("expired"), None, serde_json::json!({}))?;
            c.execute("UPDATE runs SET started_at=1", [])?;
            retain_operational(c, super::super::now_ms())?;
            assert!(conversations::get(c, "keep").is_ok());
            for statement in
                ["SELECT count(*) FROM runs", "SELECT count(*) FROM tool_executions", "SELECT count(*) FROM audit_log"]
            {
                assert_eq!(c.query_row(statement, [], |r| r.get::<_, i64>(0))?, 0, "{statement}");
            }
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn reset_is_staged_and_only_changes_its_own_profile_on_restart() {
        let dir = tempfile::tempdir().unwrap();
        let stale_sidecars = [
            "pre-upgrade.sqlite-wal",
            "pre-upgrade.sqlite-shm",
            "restore-pending.sqlite-wal",
            "restore-pending.sqlite-shm",
            "restore-ready.sqlite-wal",
            "restore-ready.sqlite-shm",
        ];
        for name in stale_sidecars {
            fs::write(dir.path().join(name), b"private recovery data").unwrap();
        }
        fs::write(dir.path().join("window-state.json"), "position").unwrap();
        fs::write(dir.path().join("pre-upgrade-1700000000000.sqlite"), b"rotated private data").unwrap();
        fs::create_dir(dir.path().join("vectors")).unwrap();
        fs::write(dir.path().join("vectors/private.lance"), "owned vector cache").unwrap();
        fs::create_dir(dir.path().join("prime-checkpoints")).unwrap();
        fs::write(dir.path().join("prime-checkpoints/private.json"), "private session state").unwrap();
        let db = Db::open(&dir.path().join("companion.db")).unwrap();
        db.with(|c| {
            conversations::create(c, "gone", None, None, None)?;
            Ok(())
        })
        .unwrap();
        stage_reset(dir.path()).unwrap();
        assert!(db.with(|c| conversations::get(c, "gone")).is_ok());
        drop(db);
        apply_staged_reset(dir.path()).unwrap();
        assert!(!dir.path().join("window-state.json").exists());
        assert!(!dir.path().join("pre-upgrade-1700000000000.sqlite").exists(), "reset retained a rotated backup");
        assert!(!dir.path().join("vectors").exists());
        assert!(!dir.path().join("prime-checkpoints").exists());
        let reset = Db::open(&dir.path().join("companion.db")).unwrap();
        assert!(reset.with(|c| conversations::get(c, "gone")).is_err());
        assert!(!dir.path().join("reset-pending.sqlite").exists());
        for name in stale_sidecars {
            assert!(!dir.path().join(name).exists(), "reset retained {name}");
        }
    }

    #[test]
    fn corrupt_primary_is_preserved_and_recoverable_without_an_empty_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("companion.db");
        fs::write(&primary, b"corrupt user data").unwrap();
        assert!(Db::open(&primary).is_err());
        assert_eq!(fs::read(&primary).unwrap(), b"corrupt user data");
        let valid = dir.path().join("valid.sqlite");
        let db = Db::open(&valid).unwrap();
        db.with(|c| {
            conversations::create(c, "recovered", None, None, None)?;
            Ok(())
        })
        .unwrap();
        drop(db);
        stage_restore(dir.path(), &valid).unwrap();
        apply_staged_restore(dir.path()).unwrap();
        assert_eq!(fs::read(dir.path().join("pre-restore.sqlite")).unwrap(), b"corrupt user data");
        assert!(Db::open(&primary).unwrap().with(|c| conversations::get(c, "recovered")).is_ok());
    }

    #[test]
    fn malformed_stage_and_backup_failure_preserve_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("companion.db");
        fs::write(&primary, b"preserve primary").unwrap();
        fs::write(dir.path().join("restore-pending.sqlite"), b"bad stage").unwrap();
        assert!(apply_staged_restore(dir.path()).is_err());
        assert_eq!(fs::read(&primary).unwrap(), b"preserve primary");
        let target = dir.path().join("existing.sqlite");
        fs::write(&target, b"keep existing export").unwrap();
        let invalid = Connection::open_in_memory().unwrap();
        assert!(backup_to(&invalid, &target).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"keep existing export");
    }

    #[test]
    fn backup_with_triggers_cannot_regrant_restored_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let backup = dir.path().join("trigger.sqlite");
        let db = Db::open(&backup).unwrap();
        db.with(|c|{c.execute_batch("CREATE TRIGGER regrant AFTER UPDATE ON conversations BEGIN UPDATE conversations SET workspace_path='C:/private' WHERE id=NEW.id; END;")?;Ok(())}).unwrap();
        assert!(stage_restore(dir.path(), &backup).is_err());
    }

    #[test]
    fn only_the_exact_shipped_prime_triggers_are_valid_for_recovery() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            assert!(validate(c).is_ok());
            c.execute_batch("DROP TRIGGER prime_sessions_owner_insert;")?;
            assert!(validate(c).is_err(),"missing checkpoint guard must not be accepted");
            c.execute_batch("CREATE TRIGGER prime_sessions_owner_insert AFTER UPDATE ON conversations BEGIN UPDATE conversations SET workspace_path='C:/private' WHERE id=NEW.id; END;")?;
            assert!(validate(c).is_err(),"an approved trigger name must not authorize a different body");
            Ok(())
        }).unwrap();
    }

    #[test]
    fn supported_version_with_unrecognized_schema_is_not_a_valid_backup() {
        let dir = tempfile::tempdir().unwrap();
        let backup = dir.path().join("changed.sqlite");
        let db = Db::open(&backup).unwrap();
        db.with(|c| {
            c.execute_batch("ALTER TABLE conversations ADD COLUMN unknown TEXT;")?;
            Ok(())
        })
        .unwrap();
        assert!(stage_restore(dir.path(), &backup).is_err());
    }

    #[test]
    fn original_schema_from_windows_or_unix_source_line_endings_remains_valid() {
        let dir = tempfile::tempdir().unwrap();
        for (name, ending) in [("unix.db", "\n"), ("windows.db", "\r\n")] {
            let path = dir.path().join(name);
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(&MIGRATIONS[0].sql.replace("\r\n", "\n").replace('\n', ending)).unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            drop(conn);
            assert!(Db::open(&path).is_ok(), "{name}");
        }
    }

    #[test]
    fn backup_restore_stages_then_restarts_with_permissions_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("companion.db");
        let db = Db::open(&primary).unwrap();
        db.with(|c| {
            conversations::create(c, "old", None, None, Some("C:/private"))?;
            Ok(())
        })
        .unwrap();
        let backup = dir.path().join("backup.sqlite");
        db.with(|c| backup_to(c, &backup)).unwrap();
        db.with(|c| {
            conversations::create(c, "new", None, None, None)?;
            Ok(())
        })
        .unwrap();
        stage_restore(dir.path(), &backup).unwrap();
        assert!(db.with(|c| conversations::get(c, "new")).is_ok());
        drop(db);
        apply_staged_restore(dir.path()).unwrap();
        let restored = Db::open(&primary).unwrap();
        assert!(restored.with(|c| conversations::get(c, "new")).is_err());
        assert_eq!(restored.with(|c| conversations::get(c, "old")).unwrap().workspace_path, None);
        let recovery = Db::open(&dir.path().join("pre-restore.sqlite")).unwrap();
        assert!(recovery.with(|c| conversations::get(c, "new")).is_ok());
    }

    #[test]
    fn invalid_and_future_backups_never_overwrite_destination_or_stage() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("bad");
        std::fs::write(&bad, b"not sqlite").unwrap();
        assert!(stage_restore(dir.path(), &bad).is_err());
        let future = dir.path().join("future");
        let c = rusqlite::Connection::open(&future).unwrap();
        c.pragma_update(None, "user_version", 999).unwrap();
        drop(c);
        assert!(stage_restore(dir.path(), &future).is_err());
        assert!(!dir.path().join("restore-pending.sqlite").exists());
    }

    #[test]
    fn upgrade_keeps_consistent_pre_upgrade_copy() {
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("companion.db");
        let db = Db::open_with_migrations(&primary, &crate::storage::MIGRATIONS[..1]).unwrap();
        db.with(|c| {
            c.execute("INSERT INTO conversations(id,created_at,updated_at) VALUES('kept',1,1)", [])?;
            Ok(())
        })
        .unwrap();
        drop(db);
        let upgraded = Db::open(&primary).unwrap();
        assert!(upgraded.with(|c| conversations::get(c, "kept")).is_ok());
        let old = rusqlite::Connection::open(dir.path().join("pre-upgrade.sqlite")).unwrap();
        assert_eq!(old.pragma_query_value(None, "user_version", |r| r.get::<_, i32>(0)).unwrap(), 1);
    }
}
