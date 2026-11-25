//! Durable, bounded work queue. Queued work never replays by itself: rows left `running` when the
//! app stops become `interrupted`, and queued rows wait for an explicit start.

use crate::error::{AppError, AppResult};
use rusqlite::{params, Connection};

const ERROR_MAX_CHARS: usize = 300;
const INTERRUPTED_ERROR: &str = "The app stopped before this work finished. It is not replayed automatically.";

pub struct NewEntry {
    pub dedupe_key: String,
    pub lane_id: String,
    pub kind: String,
    pub priority: u8,
    pub payload_json: String,
    pub not_before: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueEntry {
    pub id: String,
    pub dedupe_key: String,
    pub lane_id: String,
    pub kind: String,
    pub priority: u8,
    pub payload_json: String,
    pub state: String,
    pub attempts: u32,
    pub not_before: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Enqueued {
    New(String),
    Duplicate,
    Full,
}

fn truncate(text: &str) -> String {
    text.chars().take(ERROR_MAX_CHARS).collect()
}

/// A dedupe key is kept in every state, so finished work cannot be queued again by the same key.
pub fn enqueue(c: &Connection, e: NewEntry, now: i64, max_queued: usize) -> AppResult<Enqueued> {
    if e.priority > 9 {
        return Err(AppError::InvalidInput("Queue priority must be between 0 and 9.".into()));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let tx = c.unchecked_transaction()?;
    // The duplicate check and the queued-count check both run inside this one statement.
    let inserted = tx.execute(
        "INSERT OR IGNORE INTO run_queue(id,dedupe_key,lane_id,kind,priority,payload_json,state,attempts,not_before,created_at,updated_at,error)
         SELECT ?1,?2,?3,?4,?5,?6,'queued',0,?7,?8,?8,NULL
         WHERE (SELECT count(*) FROM run_queue WHERE state='queued') < ?9",
        params![
            id,
            e.dedupe_key,
            e.lane_id,
            e.kind,
            i64::from(e.priority),
            e.payload_json,
            e.not_before,
            now,
            max_queued as i64
        ],
    )?;
    let result = if inserted == 1 {
        Enqueued::New(id)
    } else {
        let exists: bool =
            tx.query_row("SELECT EXISTS(SELECT 1 FROM run_queue WHERE dedupe_key=?1)", [&e.dedupe_key], |r| r.get(0))?;
        if exists {
            Enqueued::Duplicate
        } else {
            Enqueued::Full
        }
    };
    tx.commit()?;
    Ok(result)
}

fn entry(r: &rusqlite::Row<'_>) -> rusqlite::Result<QueueEntry> {
    Ok(QueueEntry {
        id: r.get(0)?,
        dedupe_key: r.get(1)?,
        lane_id: r.get(2)?,
        kind: r.get(3)?,
        priority: r.get::<_, i64>(4)? as u8,
        payload_json: r.get(5)?,
        state: r.get(6)?,
        attempts: r.get::<_, i64>(7)? as u32,
        not_before: r.get(8)?,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
        error: r.get(11)?,
    })
}

pub fn list_active(c: &Connection) -> AppResult<Vec<QueueEntry>> {
    let mut statement = c.prepare(
        "SELECT id,dedupe_key,lane_id,kind,priority,payload_json,state,attempts,not_before,created_at,updated_at,error
         FROM run_queue WHERE state IN ('queued','running') ORDER BY priority,created_at,id",
    )?;
    let rows = statement.query_map([], entry)?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Returns `true` only when a queued row was claimed. A second claim of the same row returns `false`.
pub fn mark_running(c: &Connection, id: &str, now: i64) -> AppResult<bool> {
    let changed = c.execute(
        "UPDATE run_queue SET state='running',attempts=attempts+1,updated_at=?2 WHERE id=?1 AND state='queued'",
        params![id, now],
    )?;
    Ok(changed == 1)
}

pub fn requeue(c: &Connection, id: &str, not_before: i64, now: i64, error: &str) -> AppResult<()> {
    c.execute(
        "UPDATE run_queue SET state='queued',not_before=?2,updated_at=?3,error=?4 WHERE id=?1 AND state='running'",
        params![id, not_before, now, truncate(error)],
    )?;
    Ok(())
}

pub fn finish(c: &Connection, id: &str, state: &str, now: i64, error: Option<&str>) -> AppResult<()> {
    if !matches!(state, "done" | "failed" | "cancelled") {
        return Err(AppError::InvalidInput("Queue work must finish as done, failed or cancelled.".into()));
    }
    c.execute(
        "UPDATE run_queue SET state=?2,updated_at=?3,error=?4 WHERE id=?1 AND state IN ('queued','running')",
        params![id, state, now, error.map(truncate)],
    )?;
    Ok(())
}

/// Marks work that was running when the app stopped. Queued rows are left alone.
pub fn recover(c: &Connection, now: i64) -> AppResult<usize> {
    Ok(c.execute(
        "UPDATE run_queue SET state='interrupted',updated_at=?1,error=?2 WHERE state='running'",
        params![now, INTERRUPTED_ERROR],
    )?)
}

pub fn prune(c: &Connection, before: i64) -> AppResult<usize> {
    Ok(c.execute(
        "DELETE FROM run_queue WHERE updated_at < ?1 AND state IN ('done','failed','cancelled','interrupted')",
        [before],
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Db;

    fn entry_for(key: &str, priority: u8) -> NewEntry {
        NewEntry {
            dedupe_key: key.into(),
            lane_id: "lane".into(),
            kind: "job".into(),
            priority,
            payload_json: "{}".into(),
            not_before: 0,
        }
    }

    fn id_of(outcome: Enqueued) -> String {
        match outcome {
            Enqueued::New(id) => id,
            other => panic!("expected a new entry, got {other:?}"),
        }
    }

    #[test]
    fn enqueue_reports_duplicates_and_a_full_queue() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            let a = id_of(enqueue(c, entry_for("a", 5), 1, 2)?);
            assert_eq!(enqueue(c, entry_for("a", 5), 2, 2)?, Enqueued::Duplicate);
            id_of(enqueue(c, entry_for("b", 5), 3, 2)?);
            assert_eq!(enqueue(c, entry_for("c", 5), 4, 2)?, Enqueued::Full);
            assert_eq!(enqueue(c, entry_for("a", 5), 5, 2)?, Enqueued::Duplicate, "duplicates win over a full queue");
            finish(c, &a, "done", 6, None)?;
            assert_eq!(enqueue(c, entry_for("a", 5), 7, 2)?, Enqueued::Duplicate, "finished keys still dedupe");
            assert!(matches!(enqueue(c, entry_for("c", 5), 8, 2)?, Enqueued::New(_)), "finishing frees a queue slot");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn list_active_orders_by_priority_then_created_at() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            let low = id_of(enqueue(c, entry_for("low", 5), 1, 10)?);
            let high_late = id_of(enqueue(c, entry_for("high-late", 1), 3, 10)?);
            let high_early = id_of(enqueue(c, entry_for("high-early", 1), 2, 10)?);
            let done = id_of(enqueue(c, entry_for("done", 0), 0, 10)?);
            finish(c, &done, "done", 4, None)?;
            let ids: Vec<String> = list_active(c)?.into_iter().map(|e| e.id).collect();
            assert_eq!(ids, vec![high_early, high_late, low]);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn mark_running_claims_only_queued_rows_and_counts_attempts() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            let id = id_of(enqueue(c, entry_for("m", 5), 1, 10)?);
            assert!(mark_running(c, &id, 2)?);
            assert!(!mark_running(c, &id, 3)?, "only queued work can start");
            let running = list_active(c)?.into_iter().find(|e| e.id == id).unwrap();
            assert_eq!((running.state.as_str(), running.attempts), ("running", 1));
            finish(c, &id, "done", 4, None)?;
            assert!(!mark_running(c, &id, 5)?, "finished work cannot start");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn requeue_sets_not_before_and_returns_to_queued() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            let id = id_of(enqueue(c, entry_for("r", 5), 1, 10)?);
            assert!(mark_running(c, &id, 2)?);
            requeue(c, &id, 500, 20, &"x".repeat(400))?;
            let waiting = list_active(c)?.into_iter().find(|e| e.id == id).unwrap();
            assert_eq!(waiting.state, "queued");
            assert_eq!(waiting.not_before, 500);
            assert_eq!(waiting.attempts, 1);
            assert_eq!(waiting.error.as_deref().map(str::len), Some(ERROR_MAX_CHARS));
            assert!(mark_running(c, &id, 600)?, "a requeued row can be claimed again");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn finish_rejects_unknown_states_and_ignores_terminal_rows() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            let id = id_of(enqueue(c, entry_for("f", 5), 1, 10)?);
            assert!(matches!(finish(c, &id, "running", 2, None), Err(AppError::InvalidInput(_))));
            assert!(matches!(finish(c, &id, "interrupted", 2, None), Err(AppError::InvalidInput(_))));
            finish(c, &id, "failed", 3, Some("boom"))?;
            finish(c, &id, "done", 4, None)?;
            let (state, error): (String, Option<String>) =
                c.query_row("SELECT state,error FROM run_queue WHERE id=?1", [&id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            assert_eq!((state.as_str(), error.as_deref()), ("failed", Some("boom")));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn recover_interrupts_running_rows_and_keeps_queued_rows() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            let running = id_of(enqueue(c, entry_for("run", 5), 1, 10)?);
            let queued = id_of(enqueue(c, entry_for("wait", 5), 2, 10)?);
            assert!(mark_running(c, &running, 3)?);
            assert_eq!(recover(c, 4)?, 1);
            assert_eq!(recover(c, 5)?, 0);
            let (state, error): (String, Option<String>) =
                c.query_row("SELECT state,error FROM run_queue WHERE id=?1", [&running], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
            assert_eq!(state, "interrupted");
            assert_eq!(error.as_deref(), Some(INTERRUPTED_ERROR));
            let active = list_active(c)?;
            assert_eq!(active.len(), 1);
            assert_eq!((active[0].id.as_str(), active[0].state.as_str()), (queued.as_str(), "queued"));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn prune_removes_only_old_terminal_rows() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            let old_done = id_of(enqueue(c, entry_for("old-done", 5), 10, 10)?);
            finish(c, &old_done, "done", 10, None)?;
            let new_failed = id_of(enqueue(c, entry_for("new-failed", 5), 10, 10)?);
            finish(c, &new_failed, "failed", 100, Some("x"))?;
            let waiting = id_of(enqueue(c, entry_for("waiting", 5), 10, 10)?);
            let interrupted = id_of(enqueue(c, entry_for("interrupted", 5), 10, 10)?);
            assert!(mark_running(c, &interrupted, 10)?);
            recover(c, 10)?;
            assert_eq!(prune(c, 50)?, 2);
            let kept: i64 =
                c.query_row("SELECT count(*) FROM run_queue WHERE id IN (?1,?2)", [&new_failed, &waiting], |r| {
                    r.get(0)
                })?;
            assert_eq!(kept, 2);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn check_constraints_reject_bad_priority_and_state() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            assert!(matches!(enqueue(c, entry_for("p", 10), 1, 10), Err(AppError::InvalidInput(_))));
            assert!(c
                .execute(
                    "INSERT INTO run_queue(id,dedupe_key,lane_id,kind,priority,payload_json,state,not_before,created_at,updated_at) VALUES('x','x','l','k',10,'{}','queued',0,0,0)",
                    [],
                )
                .is_err());
            assert!(c
                .execute(
                    "INSERT INTO run_queue(id,dedupe_key,lane_id,kind,priority,payload_json,state,not_before,created_at,updated_at) VALUES('y','y','l','k',1,'{}','bogus',0,0,0)",
                    [],
                )
                .is_err());
            Ok(())
        })
        .unwrap();
    }
}
