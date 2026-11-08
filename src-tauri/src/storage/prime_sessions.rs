//! SQLite owns checkpoint eligibility. Runtime state must never lead saved history.

use rusqlite::{params, Connection, OptionalExtension};

use super::now_ms;
use crate::error::{AppError, AppResult};

/// A lookup scope, not an execution grant. The dispatcher resolves authority separately.
pub struct Scope<'a> {
    pub conversation_id: &'a str,
    pub branch_id: &'a str,
    pub profile_id: &'a str,
    pub workspace_id: &'a str,
    pub runtime_id: &'a str,
}

impl Scope<'_> {
    fn validate(&self) -> AppResult<()> {
        for id in [self.conversation_id, self.branch_id, self.profile_id, self.workspace_id, self.runtime_id] {
            identifier(id)?;
        }
        Ok(())
    }
}

/// Only host-verified, sealed artifacts may be registered. No filesystem path is stored here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    id: uuid::Uuid,
    sha256: String,
    bytes: i64,
}

impl Checkpoint {
    pub fn new(id: uuid::Uuid, sha256: String, bytes: u64) -> AppResult<Self> {
        if id.is_nil()
            || sha256.len() != 64
            || !sha256.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            || bytes == 0
            || bytes > i64::MAX as u64
        {
            return Err(AppError::InvalidInput("Invalid Prime checkpoint identity".into()));
        }
        Ok(Self { id, sha256, bytes: bytes as i64 })
    }
    pub fn id(&self) -> uuid::Uuid {
        self.id
    }
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
    pub fn bytes(&self) -> u64 {
        self.bytes as u64
    }
}

#[derive(Debug, Clone)]
pub struct SavedSession {
    pub run_id: String,
    pub prime_session_id: String,
    pub revision: i64,
    pub checkpoint: Checkpoint,
}

fn identifier(id: &str) -> AppResult<()> {
    if id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
        return Err(AppError::InvalidInput("Incomplete Prime session identity".into()));
    }
    Ok(())
}

pub fn begin(
    conn: &Connection,
    scope: &Scope<'_>,
    run_id: &str,
    prime_session_id: &str,
    history_tip_id: &str,
) -> AppResult<()> {
    scope.validate()?;
    for id in [run_id, prime_session_id, history_tip_id] {
        identifier(id)?;
    }
    conn.execute(
        "INSERT INTO prime_runtime_sessions
         (run_id,prime_session_id,conversation_id,branch_id,profile_id,workspace_id,runtime_id,history_tip_id,state,revision,updated_at_ms)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'active',1,?9)",
        params![run_id,prime_session_id,scope.conversation_id,scope.branch_id,scope.profile_id,
            scope.workspace_id,scope.runtime_id,history_tip_id,now_ms()],
    )?;
    Ok(())
}

/// Call inside the answer-save transaction or after it commits. The database guard checks both
/// the completed run and the saved assistant answer, including their ownership.
pub fn complete(
    conn: &Connection,
    run_id: &str,
    expected_revision: i64,
    checkpoint: &Checkpoint,
    workspace_revision: Option<&str>,
) -> AppResult<()> {
    if let Some(revision) = workspace_revision {
        identifier(revision)?;
    }
    let changed = conn.execute(
        "UPDATE prime_runtime_sessions SET state='ready',snapshot_id=?3,snapshot_sha256=?4,
         snapshot_bytes=?5,workspace_revision=?6,revision=revision+1,updated_at_ms=?7
         WHERE run_id=?1 AND revision=?2 AND state='active'",
        params![
            run_id,
            expected_revision,
            checkpoint.id.to_string(),
            checkpoint.sha256,
            checkpoint.bytes,
            workspace_revision,
            now_ms()
        ],
    )?;
    if changed != 1 {
        return Err(AppError::Security("Prime session was revoked or changed before checkpoint completion".into()));
    }
    Ok(())
}

/// Exact saved-history and workspace matching is required even if a different branch is visible.
/// The returned data must still pass artifact integrity checks and fresh run authorization.
pub fn find_ready(
    conn: &Connection,
    scope: &Scope<'_>,
    history_tip_id: &str,
    workspace_revision: Option<&str>,
) -> AppResult<Option<SavedSession>> {
    scope.validate()?;
    let row = conn
        .query_row(
            "SELECT p.run_id,p.prime_session_id,p.revision,p.snapshot_id,p.snapshot_sha256,p.snapshot_bytes
         FROM prime_runtime_sessions p JOIN runs r ON r.id=p.run_id
         JOIN messages m ON m.id=p.history_tip_id
         WHERE p.conversation_id=?1 AND p.branch_id=?2 AND p.profile_id=?3 AND p.workspace_id=?4
           AND p.runtime_id=?5 AND p.history_tip_id=?6 AND p.workspace_revision IS ?7
           AND p.state='ready' AND r.status='completed' AND m.status='complete' AND m.role='assistant'
           AND r.assistant_message_id=m.id AND r.conversation_id=p.conversation_id
           AND m.conversation_id=p.conversation_id
         ORDER BY p.updated_at_ms DESC,p.run_id LIMIT 1",
            params![
                scope.conversation_id,
                scope.branch_id,
                scope.profile_id,
                scope.workspace_id,
                scope.runtime_id,
                history_tip_id,
                workspace_revision
            ],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            },
        )
        .optional()?;
    row.map(|(run_id, prime_session_id, revision, id, sha256, bytes)| {
        let id =
            uuid::Uuid::parse_str(&id).map_err(|_| AppError::Database("Invalid Prime checkpoint reference".into()))?;
        let checkpoint = Checkpoint::new(id, sha256, bytes.try_into().unwrap_or(0))?;
        Ok(SavedSession { run_id, prime_session_id, revision, checkpoint })
    })
    .transpose()
}

pub fn invalidate_conversation(conn: &Connection, conversation_id: &str, reason: &str) -> AppResult<usize> {
    Ok(conn.execute(
        "UPDATE prime_runtime_sessions SET state='invalid',revision=revision+1,error_text=?2,updated_at_ms=?3
         WHERE conversation_id=?1 AND state <> 'invalid'",
        params![conversation_id, crate::security::redact::redact(reason), now_ms()],
    )?)
}

pub fn invalidate_run(conn: &Connection, run_id: &str, reason: &str) -> AppResult<usize> {
    Ok(conn.execute(
        "UPDATE prime_runtime_sessions SET state='invalid',revision=revision+1,error_text=?2,updated_at_ms=?3
         WHERE run_id=?1 AND state <> 'invalid'",
        params![run_id, crate::security::redact::redact(reason), now_ms()],
    )?)
}

/// Startup only, after recovering interrupted runs. A lost process cannot keep a reusable lease.
pub fn reconcile_interrupted(conn: &Connection) -> AppResult<usize> {
    Ok(conn.execute(
        "UPDATE prime_runtime_sessions SET state='invalid',revision=revision+1,
         error_text='Runtime interrupted before checkpoint completion',updated_at_ms=?1
         WHERE state='active'",
        [now_ms()],
    )?)
}

pub fn conversation_checkpoint_ids(
    conn: &Connection,
    conversation: &str,
) -> AppResult<std::collections::HashSet<uuid::Uuid>> {
    let mut statement = conn.prepare(
        "SELECT DISTINCT snapshot_id FROM prime_runtime_sessions WHERE conversation_id=?1 AND snapshot_id IS NOT NULL",
    )?;
    let rows = statement.query_map([conversation], |row| row.get::<_, String>(0))?;
    checkpoint_ids(rows)
}
pub fn ready_checkpoint_ids(conn: &Connection) -> AppResult<std::collections::HashSet<uuid::Uuid>> {
    let mut statement = conn.prepare(
        "SELECT DISTINCT snapshot_id FROM prime_runtime_sessions WHERE state='ready' AND snapshot_id IS NOT NULL",
    )?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    checkpoint_ids(rows)
}
fn checkpoint_ids(
    rows: impl Iterator<Item = rusqlite::Result<String>>,
) -> AppResult<std::collections::HashSet<uuid::Uuid>> {
    rows.map(|row| {
        let id = row?;
        let parsed =
            uuid::Uuid::parse_str(&id).map_err(|_| AppError::Database("Invalid Prime checkpoint reference".into()))?;
        if parsed.is_nil() || id != parsed.to_string() {
            return Err(AppError::Database("Invalid Prime checkpoint reference".into()));
        }
        Ok(parsed)
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{audit, conversations, Db};

    fn scope() -> Scope<'static> {
        Scope {
            conversation_id: "conversation",
            branch_id: "root",
            profile_id: "personal",
            workspace_id: "scratch",
            runtime_id: "runtime",
        }
    }

    fn start(c: &Connection) -> AppResult<()> {
        conversations::create(c, "conversation", None, None, None)?;
        c.execute("INSERT INTO messages(id,conversation_id,role,status,created_at) VALUES('question','conversation','user','complete',0)", [])?;
        c.execute("INSERT INTO messages(id,conversation_id,parent_id,role,status,created_at) VALUES('answer','conversation','question','assistant','running',0)", [])?;
        audit::run_started(c, "run", "conversation", "answer", "openai", "test")?;
        begin(c, &scope(), "run", "prime-session", "answer")
    }

    fn saved(c: &Connection) -> AppResult<()> {
        c.execute("UPDATE messages SET status='complete' WHERE id='answer'", [])?;
        audit::run_finished(c, "run", "completed", None)
    }

    fn checkpoint() -> Checkpoint {
        Checkpoint::new(uuid::Uuid::new_v4(), "0".repeat(64), 12).unwrap()
    }

    #[test]
    fn checkpoint_collection_ids_preserve_references_and_drop_revoked_eligibility() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            start(c)?;
            assert!(ready_checkpoint_ids(c)?.is_empty());
            saved(c)?;
            let artifact = checkpoint();
            complete(c, "run", 1, &artifact, None)?;
            assert_eq!(ready_checkpoint_ids(c)?, std::collections::HashSet::from([artifact.id()]));
            assert_eq!(
                conversation_checkpoint_ids(c, "conversation")?,
                std::collections::HashSet::from([artifact.id()])
            );
            assert!(conversation_checkpoint_ids(c, "other")?.is_empty());
            invalidate_conversation(c, "conversation", "Deleted memory owner")?;
            assert!(ready_checkpoint_ids(c)?.is_empty());
            assert_eq!(
                conversation_checkpoint_ids(c, "conversation")?,
                std::collections::HashSet::from([artifact.id()])
            );
            conversations::delete(c, "conversation")?;
            assert!(conversation_checkpoint_ids(c, "conversation")?.is_empty());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn recovery_matches_every_owner_and_the_exact_workspace_and_history() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            start(c)?;
            saved(c)?;
            let snapshot = checkpoint();
            complete(c, "run", 1, &snapshot, Some("checkout-revision"))?;
            let restored = find_ready(c, &scope(), "answer", Some("checkout-revision"))?.unwrap();
            assert_eq!(restored.run_id, "run");
            assert_eq!(restored.prime_session_id, "prime-session");
            assert_eq!(restored.revision, 2);
            assert_eq!(restored.checkpoint, snapshot);
            assert_eq!(restored.checkpoint.bytes(), 12);
            assert_eq!(restored.checkpoint.sha256(), "0".repeat(64));
            assert!(!restored.checkpoint.id().is_nil());
            for changed in [
                Scope { conversation_id: "other", ..scope() },
                Scope { branch_id: "fork", ..scope() },
                Scope { profile_id: "coding", ..scope() },
                Scope { workspace_id: "other-checkout", ..scope() },
                Scope { runtime_id: "different-build", ..scope() },
            ] {
                assert!(find_ready(c, &changed, "answer", Some("checkout-revision"))?.is_none());
            }
            assert!(find_ready(c, &scope(), "question", Some("checkout-revision"))?.is_none());
            assert!(find_ready(c, &scope(), "answer", Some("changed-checkout"))?.is_none());
            assert!(find_ready(c, &scope(), "answer", None)?.is_none());
            // Selecting another branch must not relabel or erase the saved branch.
            c.execute("UPDATE conversations SET head_message_id='question' WHERE id='conversation'", [])?;
            assert!(find_ready(c, &scope(), "answer", Some("checkout-revision"))?.is_some());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn revocation_and_interrupted_startup_reject_late_checkpoint_completion() {
        for restart in [false, true] {
            let db = Db::open_in_memory().unwrap();
            db.with(|c| {
                start(c)?;
                saved(c)?;
                assert!(complete(c, "run", 99, &checkpoint(), None).is_err());
                let count = if restart {
                    reconcile_interrupted(c)?
                } else {
                    invalidate_conversation(c, "conversation", "Reset requested")?
                };
                assert_eq!(count, 1);
                assert!(complete(c, "run", 1, &checkpoint(), None).is_err());
                assert!(complete(c, "run", 2, &checkpoint(), None).is_err());
                assert!(find_ready(c, &scope(), "answer", None)?.is_none());
                assert!(c.execute("UPDATE prime_runtime_sessions SET state='active' WHERE run_id='run'", []).is_err());
                Ok(())
            })
            .unwrap();
        }
    }

    #[test]
    fn failed_answer_transaction_cannot_publish_a_checkpoint() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            start(c)?;
            {
                let tx = c.transaction()?;
                saved(&tx)?;
                complete(&tx, "run", 1, &checkpoint(), None)?;
                // A failed final save rolls back history and checkpoint eligibility together.
            }
            assert!(find_ready(c, &scope(), "answer", None)?.is_none());
            assert!(complete(c, "run", 1, &checkpoint(), None).is_err());
            saved(c)?;
            complete(c, "run", 1, &checkpoint(), None)?;
            assert!(complete(c, "run", 2, &checkpoint(), None).is_err());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn editing_or_deleting_an_ancestor_revokes_its_dependent_checkpoint() {
        for delete in [false, true] {
            let db = Db::open_in_memory().unwrap();
            db.with(|c| {
                start(c)?;
                saved(c)?;
                complete(c, "run", 1, &checkpoint(), None)?;
                // A new sibling turn is not an ancestor of the saved response.
                c.execute("INSERT INTO messages(id,conversation_id,parent_id,role,status,created_at) VALUES('sibling','conversation','question','user','complete',0)", [])?;
                c.execute("UPDATE messages SET content_json='[]' WHERE id='sibling'", [])?;
                assert!(find_ready(c, &scope(), "answer", None)?.is_some());
                if delete {
                    c.execute("DELETE FROM messages WHERE id='question'", [])?;
                } else {
                    c.execute("UPDATE messages SET content_json='[]' WHERE id='question'", [])?;
                }
                assert!(find_ready(c, &scope(), "answer", None)?.is_none());
                assert!(complete(c, "run", 3, &checkpoint(), None).is_err());
                Ok(())
            }).unwrap();
        }
    }

    #[test]
    fn history_changes_during_checkpoint_sealing_reject_the_late_result() {
        for change in ["edit-ancestor", "delete-ancestor", "edit-answer"] {
            let db = Db::open_in_memory().unwrap();
            db.with(|c| {
                start(c)?;
                saved(c)?;
                // Runtime serialization finished, but the host is still sealing its artifact.
                match change {
                    "edit-ancestor" => {
                        c.execute("UPDATE messages SET content_json='[]' WHERE id='question'", [])?;
                    }
                    "delete-ancestor" => {
                        c.execute("DELETE FROM messages WHERE id='question'", [])?;
                    }
                    _ => {
                        c.execute("UPDATE messages SET content_json='[]' WHERE id='answer'", [])?;
                    }
                }
                assert!(
                    complete(c, "run", 1, &checkpoint(), None).is_err(),
                    "{change} must invalidate a pending checkpoint as well as a ready one"
                );
                Ok(())
            })
            .unwrap();
        }
    }

    #[test]
    fn checkpoint_identity_rejects_paths_and_invalid_hashes() {
        assert!(Checkpoint::new(uuid::Uuid::nil(), "0".repeat(64), 1).is_err());
        assert!(Checkpoint::new(uuid::Uuid::new_v4(), "G".repeat(64), 1).is_err());
        assert!(Checkpoint::new(uuid::Uuid::new_v4(), "0".repeat(64), 0).is_err());
        assert!(Checkpoint::new(uuid::Uuid::new_v4(), "0".repeat(64), u64::MAX).is_err());
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            start(c)?;
            assert!(c.execute("UPDATE prime_runtime_sessions SET snapshot_id='../../../../../../outside-of-runtime',snapshot_sha256='0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef',snapshot_bytes=1 WHERE run_id='run'", []).is_err());
            assert!(c.execute("UPDATE prime_runtime_sessions SET profile_id='coding' WHERE run_id='run'", []).is_err());
            Ok(())
        }).unwrap();
    }

    #[test]
    fn temporary_registry_rows_never_enter_the_durable_database() {
        let durable = Db::open_in_memory().unwrap();
        let temp = durable.create_temporary("main", None, None).unwrap();
        let transient = durable.for_conversation(&temp.id).unwrap();
        transient.with(|c| {
            let owner = Scope { conversation_id: &temp.id, ..scope() };
            c.execute("INSERT INTO messages(id,conversation_id,role,status,created_at) VALUES('temp-answer',?1,'assistant','running',0)", [&temp.id])?;
            audit::run_started(c, "temp-run", &temp.id, "temp-answer", "openai", "test")?;
            begin(c, &owner, "temp-run", "prime-session", "temp-answer")?;
            Ok(())
        }).unwrap();
        durable
            .with(|c| {
                assert_eq!(c.query_row("SELECT count(*) FROM prime_runtime_sessions", [], |r| r.get::<_, i64>(0))?, 0);
                Ok(())
            })
            .unwrap();
        // Temporary lifecycle cleanup is tested by its owner; this test releases its own assets.
        durable.discard_temporary(&temp.id).unwrap();
        assert!(durable.for_conversation(&temp.id).is_err());
    }

    #[test]
    fn checkpoint_cannot_become_reusable_before_its_answer_is_saved() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            conversations::create(c, "conversation", None, None, None)?;
            c.execute("INSERT INTO messages(id,conversation_id,role,status,created_at) VALUES('answer','conversation','assistant','running',0)", [])?;
            audit::run_started(c, "run", "conversation", "answer", "openai", "test")?;
            c.execute("INSERT INTO prime_runtime_sessions(run_id,prime_session_id,conversation_id,branch_id,profile_id,workspace_id,runtime_id,history_tip_id,state,snapshot_id,snapshot_sha256,snapshot_bytes,revision,updated_at_ms) VALUES('run','prime-session','conversation','root','personal','scratch','runtime','answer','active','a7be0bf4-a754-4d39-b921-079734136aa4','0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef',1,1,0)", [])?;
            assert!(c.execute("UPDATE prime_runtime_sessions SET state='ready' WHERE run_id='run'", []).is_err(),
                "a checkpoint must not become eligible ahead of authoritative history");
            let state: String = c.query_row("SELECT state FROM prime_runtime_sessions WHERE run_id='run'", [], |r| r.get(0))?;
            assert_eq!(state, "active");
            c.execute("UPDATE messages SET status='complete' WHERE id='answer'", [])?;
            c.execute("UPDATE runs SET status='completed' WHERE id='run'", [])?;
            assert_eq!(c.execute("UPDATE prime_runtime_sessions SET state='ready' WHERE run_id='run'", [])?, 1);
            Ok(())
        }).unwrap();
    }
}
