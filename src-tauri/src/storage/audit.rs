//! Run state, tool execution metadata, approval decisions and the audit trail.
//!
//! Nothing here stores secrets or file contents: tool arguments are reduced to a short summary
//! (paths, sizes, hashes) before being written.

use rusqlite::{params, Connection};
use serde_json::{json, Value};

use super::now_ms;
use crate::error::AppResult;

pub fn run_started(
    conn: &Connection,
    run_id: &str,
    conversation_id: &str,
    assistant_message_id: &str,
    provider: &str,
    model: &str,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO runs (id, conversation_id, assistant_message_id, provider, model, status, started_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 'running', ?6)",
        params![run_id, conversation_id, assistant_message_id, provider, model, now_ms()],
    )?;
    Ok(())
}

pub fn run_finished(conn: &Connection, run_id: &str, status: &str, error: Option<&str>) -> AppResult<()> {
    conn.execute(
        "UPDATE runs SET status = ?2, error_text = ?3, finished_at = ?4 WHERE id = ?1",
        params![run_id, status, error, now_ms()],
    )?;
    Ok(())
}

pub fn tool_started(
    conn: &Connection,
    id: &str,
    run_id: &str,
    conversation_id: &str,
    tool_call_id: &str,
    tool_name: &str,
    args_summary: &str,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO tool_executions (id, run_id, conversation_id, tool_call_id, tool_name, args_summary, status, started_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'started', ?7)",
        params![id, run_id, conversation_id, tool_call_id, tool_name, args_summary, now_ms()],
    )?;
    Ok(())
}

pub fn tool_finished(conn: &Connection, id: &str, status: &str, error: Option<&str>) -> AppResult<()> {
    conn.execute(
        "UPDATE tool_executions SET status = ?2, error_text = ?3, finished_at = ?4 WHERE id = ?1",
        params![id, status, error, now_ms()],
    )?;
    Ok(())
}

/// What the user is being asked to approve; stored so the decision can be audited later.
pub struct ApprovalRequest<'a> {
    pub id: &'a str,
    pub run_id: &'a str,
    pub conversation_id: &'a str,
    pub tool_call_id: &'a str,
    pub tool_name: &'a str,
    pub params_hash: &'a str,
    pub summary: &'a str,
    pub expires_at: i64,
}

pub fn approval_requested(conn: &Connection, r: &ApprovalRequest<'_>) -> AppResult<()> {
    conn.execute(
        "INSERT INTO approvals (id, run_id, conversation_id, tool_call_id, tool_name, params_hash, summary, state, requested_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'pending', ?8, ?9)",
        params![
            r.id,
            r.run_id,
            r.conversation_id,
            r.tool_call_id,
            r.tool_name,
            r.params_hash,
            r.summary,
            now_ms(),
            r.expires_at
        ],
    )?;
    Ok(())
}

pub fn approval_state(conn: &Connection, id: &str, state: &str) -> AppResult<()> {
    conn.execute("UPDATE approvals SET state = ?2, decided_at = ?3 WHERE id = ?1", params![id, state, now_ms()])?;
    Ok(())
}

pub fn log(conn: &Connection, kind: &str, run_id: Option<&str>, subject: Option<&str>, detail: Value) -> AppResult<()> {
    conn.execute(
        "INSERT INTO audit_log (at, kind, run_id, subject, detail_json) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![now_ms(), kind, run_id, subject, detail.to_string()],
    )?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct AuditRow {
    pub kind: String,
    pub subject: Option<String>,
    pub detail: Value,
}

pub fn audit_for_run(conn: &Connection, run_id: &str) -> AppResult<Vec<AuditRow>> {
    let mut stmt = conn.prepare("SELECT kind, subject, detail_json FROM audit_log WHERE run_id = ?1 ORDER BY id")?;
    let rows = stmt
        .query_map([run_id], |r| {
            let detail: String = r.get(2)?;
            Ok(AuditRow {
                kind: r.get(0)?,
                subject: r.get(1)?,
                detail: serde_json::from_str(&detail).unwrap_or_else(|_| json!({})),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{conversations, Db};

    #[test]
    fn run_lifecycle_and_audit() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            conversations::create(c, "c1", None, None, None)?;
            run_started(c, "r1", "c1", "a1", "openai", "m")?;
            run_finished(c, "r1", "completed", None)?;
            let status: String = c.query_row("SELECT status FROM runs WHERE id = 'r1'", [], |r| r.get(0))?;
            assert_eq!(status, "completed");

            log(c, "tool.write", Some("r1"), Some("a.txt"), json!({"bytes": 5}))?;
            let rows = audit_for_run(c, "r1")?;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].kind, "tool.write");
            assert_eq!(rows[0].detail["bytes"], 5);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn approval_rows_track_state() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            approval_requested(
                c,
                &ApprovalRequest {
                    id: "ap1",
                    run_id: "r1",
                    conversation_id: "c1",
                    tool_call_id: "t1",
                    tool_name: "write_text_file",
                    params_hash: "hash",
                    summary: "write a.txt",
                    expires_at: now_ms() + 1000,
                },
            )?;
            approval_state(c, "ap1", "approved")?;
            let state: String = c.query_row("SELECT state FROM approvals WHERE id = 'ap1'", [], |r| r.get(0))?;
            assert_eq!(state, "approved");
            Ok(())
        })
        .unwrap();
    }
}
