//! SQLite persistence. The Rust core is the only code that touches the database; the frontend
//! can only call narrow, typed commands.

pub mod artifacts;
pub mod asset_preview;
pub mod assets;
pub mod audit;
pub mod backup;
pub mod context;
pub mod conversations;
pub mod diagnostics;
pub mod ephemeral;
pub mod kv;
pub mod messages;
pub mod models;
pub mod recovery;

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::Connection;

use crate::error::{AppError, AppResult};

pub struct Migration {
    pub version: i32,
    pub name: &'static str,
    pub sql: &'static str,
}

pub const MIGRATIONS: &[Migration] = &[
    Migration { version: 1, name: "init", sql: include_str!("../../migrations/0001_init.sql") },
    Migration {
        version: 2,
        name: "history_ownership",
        sql: include_str!("../../migrations/0002_history_ownership.sql"),
    },
    Migration { version: 3, name: "chat_navigation", sql: include_str!("../../migrations/0003_chat_navigation.sql") },
    Migration { version: 4, name: "content", sql: include_str!("../../migrations/0004_content.sql") },
    Migration { version: 5, name: "capability_jobs", sql: include_str!("../../migrations/0005_capability_jobs.sql") },
    Migration { version: 6, name: "asset_context", sql: include_str!("../../migrations/0006_asset_context.sql") },
    Migration {
        version: 7,
        name: "pdf_context_state",
        sql: include_str!("../../migrations/0007_pdf_context_state.sql"),
    },
    Migration {
        version: 8,
        name: "workspace_context",
        sql: include_str!("../../migrations/0008_workspace_context.sql"),
    },
    Migration { version: 9, name: "artifacts", sql: include_str!("../../migrations/0009_artifacts.sql") },
    Migration {
        version: 10,
        name: "integrations_schedules",
        sql: include_str!("../../migrations/0010_integrations_schedules.sql"),
    },
    Migration { version: 11, name: "vectors", sql: include_str!("../../migrations/0011_vectors.sql") },
    Migration {
        version: 12,
        name: "vector_projection",
        sql: include_str!("../../migrations/0012_vector_projection.sql"),
    },
];

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
    pub(crate) ephemeral: Arc<Mutex<std::collections::HashMap<String, ephemeral::Temporary>>>,
    pub(crate) ephemeral_root: Option<std::path::PathBuf>,
}

impl Db {
    pub fn open(path: &Path) -> AppResult<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        let current: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if current > 0 {
            recovery::validate(&conn)?;
            if current < MIGRATIONS.last().unwrap().version {
                recovery::backup_to(&conn, &path.with_file_name("pre-upgrade.sqlite"))?;
            }
        }
        Self::init(conn, MIGRATIONS)
    }

    pub fn open_in_memory() -> AppResult<Self> {
        Self::init(Connection::open_in_memory()?, MIGRATIONS)
    }

    pub fn open_with_migrations(path: &Path, migrations: &[Migration]) -> AppResult<Self> {
        Self::init(Connection::open(path)?, migrations)
    }

    fn init(mut conn: Connection, migrations: &[Migration]) -> AppResult<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        migrate(&mut conn, migrations)?;
        Ok(Self { conn: Arc::new(Mutex::new(conn)), ephemeral: Default::default(), ephemeral_root: None })
    }

    /// Run a closure with the connection on the current thread.
    pub fn with<T>(&self, f: impl FnOnce(&mut Connection) -> AppResult<T>) -> AppResult<T> {
        let mut guard = self.conn.lock().map_err(|_| AppError::Database("database lock poisoned".into()))?;
        f(&mut guard)
    }

    /// Run a closure on a blocking thread so the async runtime is never stalled by SQLite.
    pub async fn call<T, F>(&self, f: F) -> AppResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> AppResult<T> + Send + 'static,
    {
        let db = self.clone();
        tokio::task::spawn_blocking(move || db.with(f))
            .await
            .map_err(|e| AppError::Internal(format!("database task failed: {e}")))?
    }

    pub fn schema_version(&self) -> AppResult<i32> {
        self.with(|c| Ok(c.pragma_query_value(None, "user_version", |r| r.get(0))?))
    }
}

/// Apply every migration newer than `PRAGMA user_version`, each in its own transaction.
pub fn migrate(conn: &mut Connection, migrations: &[Migration]) -> AppResult<()> {
    let current: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let latest = migrations.iter().map(|m| m.version).max().unwrap_or(0);
    if current > latest {
        return Err(AppError::Database(format!(
            "database schema v{current} is newer than this application supports (v{latest})"
        )));
    }
    for m in migrations.iter().filter(|m| m.version > current) {
        let tx = conn.transaction()?;
        tx.execute_batch(m.sql)
            .map_err(|e| AppError::Database(format!("migration {} ({}) failed: {e}", m.version, m.name)))?;
        tx.pragma_update(None, "user_version", m.version)?;
        tx.commit()?;
        tracing::info!(version = m.version, name = m.name, "applied database migration");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vector_migration_upgrades_v10_and_enforces_atomic_outbox() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vectors.db");
        let old = Db::open_with_migrations(&path, &MIGRATIONS[..10]).unwrap();
        drop(old);
        let db = Db::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), MIGRATIONS.last().unwrap().version);
        db.with(|c| {
            assert!(c
                .execute("INSERT INTO vector_outbox(op,payload,created_ms,attempts) VALUES('bad','{}',1,0)", [])
                .is_err());
            {
                let tx = c.transaction()?;
                tx.execute("INSERT INTO vector_records(id,payload,updated_at_ms,dirty) VALUES('id','{}',1,1)", [])?;
                tx.execute("INSERT INTO vector_outbox(op,payload,created_ms,attempts) VALUES('upsert','{}',1,0)", [])?;
                // Dropping the transaction rolls back both halves of a local write.
            }
            for table in ["vector_records", "vector_outbox"] {
                assert_eq!(c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get::<_, i64>(0))?, 0);
            }
            Ok(())
        })
        .unwrap();
        drop(db);
        assert_eq!(Db::open(&path).unwrap().schema_version().unwrap(), MIGRATIONS.last().unwrap().version);
    }

    #[test]
    fn vector_projection_migration_keeps_latest_pending_snapshot_per_record() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vectors-v11.db");
        let old = Db::open_with_migrations(&path, &MIGRATIONS[..11]).unwrap();
        old.with(|c| {
            for payload in [
                r#"{"id":"first","updatedAtMs":1}"#,
                r#"{"id":"second","updatedAtMs":2}"#,
                r#"{"id":"first","updatedAtMs":3}"#,
            ] {
                c.execute(
                    "INSERT INTO vector_outbox(op,payload,created_ms,attempts) VALUES('upsert',?1,1,0)",
                    [payload],
                )?;
            }
            Ok(())
        })
        .unwrap();
        drop(old);
        let db = Db::open(&path).unwrap();
        db.with(|c| {
            let mut statement = c.prepare("SELECT id,record_id FROM vector_outbox ORDER BY id")?;
            let rows = statement
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            assert_eq!(rows, vec![(2, "second".into()), (3, "first".into())]);
            assert_eq!(
                c.query_row("SELECT value FROM vector_sync_state WHERE key='projection_rebuild'", [], |r| r
                    .get::<_, String>(0))?,
                "1"
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn fresh_database_reaches_latest_version() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.schema_version().unwrap(), MIGRATIONS.last().unwrap().version);
        let tables: Vec<String> = db
            .with(|c| {
                let mut s = c.prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")?;
                let rows = s.query_map([], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
                Ok(rows)
            })
            .unwrap();
        for t in [
            "approvals",
            "audit_log",
            "conversations",
            "messages",
            "model_cache",
            "runs",
            "settings",
            "tool_executions",
        ] {
            assert!(tables.iter().any(|x| x == t), "missing table {t}");
        }
    }

    #[test]
    fn migrations_are_incremental_and_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        let v1 = &MIGRATIONS[..1];
        let extra = [
            Migration { version: 1, name: "init", sql: MIGRATIONS[0].sql },
            Migration { version: 2, name: "add_note", sql: "ALTER TABLE conversations ADD COLUMN note TEXT;" },
        ];

        let db = Db::open_with_migrations(&path, v1).unwrap();
        assert_eq!(db.schema_version().unwrap(), 1);
        db.with(|c| {
            c.execute("INSERT INTO conversations (id, created_at, updated_at) VALUES ('c1', 1, 1)", [])?;
            Ok(())
        })
        .unwrap();
        drop(db);

        // Upgrading keeps existing data.
        let db = Db::open_with_migrations(&path, &extra).unwrap();
        assert_eq!(db.schema_version().unwrap(), 2);
        let count: i64 = db
            .with(|c| Ok(c.query_row("SELECT COUNT(*) FROM conversations WHERE id = 'c1'", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(count, 1);
        drop(db);

        // Re-opening applies nothing new.
        let db = Db::open_with_migrations(&path, &extra).unwrap();
        assert_eq!(db.schema_version().unwrap(), 2);
    }

    #[test]
    fn refuses_databases_from_the_future() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("future.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "user_version", 99).unwrap();
        }
        assert!(Db::open(&path).is_err());
    }

    #[test]
    fn legacy_operational_orphans_are_removed_on_upgrade() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        let db = Db::open_with_migrations(&path, &MIGRATIONS[..1]).unwrap();
        db.with(|c| {
            c.execute("INSERT INTO conversations(id,created_at,updated_at) VALUES('kept',1,1)", [])?;
            audit::tool_started(c, "orphan", "missing-run", "missing-chat", "call", "read", "path")?;
            audit::approval_requested(
                c,
                &audit::ApprovalRequest {
                    id: "orphan",
                    run_id: "missing-run",
                    conversation_id: "missing-chat",
                    tool_call_id: "call",
                    tool_name: "read",
                    params_hash: "hash",
                    summary: "path",
                    expires_at: 1,
                },
            )?;
            audit::log(c, "test", Some("missing-run"), None, serde_json::json!({}))?;
            Ok(())
        })
        .unwrap();
        drop(db);
        let db = Db::open(&path).unwrap();
        db.with(|c| {
            assert!(conversations::get(c, "kept").is_ok());
            for sql in [
                "SELECT count(*) FROM tool_executions",
                "SELECT count(*) FROM approvals",
                "SELECT count(*) FROM audit_log",
            ] {
                assert_eq!(c.query_row(sql, [], |r| r.get::<_, i64>(0))?, 0);
            }
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn failed_migration_rolls_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.db");
        let bad =
            [Migration { version: 1, name: "bad", sql: "CREATE TABLE ok (id INTEGER); SELECT * FROM nonexistent;" }];
        assert!(Db::open_with_migrations(&path, &bad).is_err());
        let conn = Connection::open(&path).unwrap();
        let v: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(v, 0);
        let exists: i64 =
            conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE name = 'ok'", [], |r| r.get(0)).unwrap();
        assert_eq!(exists, 0);
    }
}
