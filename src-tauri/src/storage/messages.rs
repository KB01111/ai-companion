use std::collections::HashSet;

use rusqlite::{params, Connection, OptionalExtension, Row};

use super::{
    models::{search_text, MessageRole, MessageStatus, StoredMessage, Usage},
    now_ms,
};
use crate::error::{AppError, AppResult};

const COLUMNS: &str = "id, conversation_id, parent_id, role, content_json, status, stop_reason, provider, model, usage_json, error_text, created_at";

fn from_row(r: &Row<'_>) -> rusqlite::Result<StoredMessage> {
    let role: String = r.get(3)?;
    let content: String = r.get(4)?;
    let status: String = r.get(5)?;
    let usage: Option<String> = r.get(9)?;
    Ok(StoredMessage {
        id: r.get(0)?,
        conversation_id: r.get(1)?,
        parent_id: r.get(2)?,
        role: MessageRole::parse(&role).unwrap_or(MessageRole::Assistant),
        parts: serde_json::from_str(&content).unwrap_or_default(),
        status: MessageStatus::parse(&status),
        stop_reason: r.get(6)?,
        provider: r.get(7)?,
        model: r.get(8)?,
        usage: usage.and_then(|u| serde_json::from_str::<Usage>(&u).ok()),
        error: r.get(10)?,
        created_at: r.get(11)?,
    })
}

pub fn get(conn: &Connection, id: &str) -> AppResult<Option<StoredMessage>> {
    Ok(conn.query_row(&format!("SELECT {COLUMNS} FROM messages WHERE id = ?1"), [id], from_row).optional()?)
}

/// Insert or update a message. A message id can never move to a different conversation.
pub fn upsert(conn: &Connection, msg: &StoredMessage) -> AppResult<()> {
    if let Some(existing) = get(conn, &msg.id)? {
        if existing.conversation_id != msg.conversation_id {
            return Err(AppError::Security("message belongs to a different conversation".into()));
        }
    }
    if let Some(parent) = &msg.parent_id {
        let parent_conv: Option<String> =
            conn.query_row("SELECT conversation_id FROM messages WHERE id = ?1", [parent], |r| r.get(0)).optional()?;
        match parent_conv {
            Some(c) if c == msg.conversation_id => {}
            Some(_) => return Err(AppError::Security("parent message is in a different conversation".into())),
            None => return Err(AppError::InvalidInput("parent message does not exist".into())),
        }
    }
    conn.execute(
        "INSERT INTO messages (id, conversation_id, parent_id, role, content_json, search_text, status,
                               stop_reason, provider, model, usage_json, error_text, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT(id) DO UPDATE SET
             content_json = excluded.content_json,
             search_text  = excluded.search_text,
             status       = excluded.status,
             stop_reason  = excluded.stop_reason,
             provider     = excluded.provider,
             model        = excluded.model,
             usage_json   = excluded.usage_json,
             error_text   = excluded.error_text",
        params![
            msg.id,
            msg.conversation_id,
            msg.parent_id,
            msg.role.as_str(),
            serde_json::to_string(&msg.parts)?,
            search_text(&msg.parts),
            msg.status.as_str(),
            msg.stop_reason,
            msg.provider,
            msg.model,
            msg.usage.as_ref().map(serde_json::to_string).transpose()?,
            msg.error,
            if msg.created_at > 0 { msg.created_at } else { now_ms() },
        ],
    )?;
    Ok(())
}

/// Insert a message only if its id is unknown. Used for user messages, which are immutable.
pub fn insert_if_absent(conn: &Connection, msg: &StoredMessage) -> AppResult<bool> {
    if get(conn, &msg.id)?.is_some() {
        return Ok(false);
    }
    upsert(conn, msg)?;
    Ok(true)
}

pub fn list_for_conversation(conn: &Connection, conversation_id: &str) -> AppResult<Vec<StoredMessage>> {
    let mut stmt =
        conn.prepare(&format!("SELECT {COLUMNS} FROM messages WHERE conversation_id = ?1 ORDER BY created_at, rowid"))?;
    let rows = stmt.query_map([conversation_id], from_row)?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Messages from the root down to `leaf_id`, following parent links.
pub fn branch(conn: &Connection, conversation_id: &str, leaf_id: &str) -> AppResult<Vec<StoredMessage>> {
    let mut chain = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor = Some(leaf_id.to_string());
    while let Some(id) = cursor {
        if !seen.insert(id.clone()) || chain.len() > 10_000 {
            return Err(AppError::Database("message tree contains a cycle".into()));
        }
        let msg = get(conn, &id)?.ok_or_else(|| AppError::NotFound(format!("message {id} not found")))?;
        if msg.conversation_id != conversation_id {
            return Err(AppError::Security("message belongs to a different conversation".into()));
        }
        cursor = msg.parent_id.clone();
        chain.push(msg);
    }
    chain.reverse();
    Ok(chain)
}

/// Recover from a crash or quit mid-run. Partial assistant content is kept but flagged.
pub fn mark_interrupted(conn: &Connection) -> AppResult<usize> {
    let now = now_ms();
    let runs =
        conn.execute("UPDATE runs SET status = 'interrupted', finished_at = ?1 WHERE status = 'running'", [now])?;
    conn.execute("UPDATE messages SET status = 'incomplete', stop_reason = COALESCE(stop_reason, 'interrupted') WHERE status = 'running'", [])?;
    conn.execute("UPDATE approvals SET state = 'expired', decided_at = ?1 WHERE state = 'pending'", [now])?;
    Ok(runs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{conversations, models::MessagePart, Db};

    fn msg(id: &str, parent: Option<&str>, role: MessageRole, text: &str) -> StoredMessage {
        StoredMessage {
            id: id.into(),
            conversation_id: "c1".into(),
            parent_id: parent.map(Into::into),
            role,
            parts: vec![MessagePart::Text { text: text.into() }],
            status: MessageStatus::Complete,
            stop_reason: None,
            provider: None,
            model: None,
            usage: None,
            error: None,
            created_at: 0,
        }
    }

    fn setup() -> Db {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            conversations::create(c, "c1", None, None, None)?;
            conversations::create(c, "c2", None, None, None)?;
            Ok(())
        })
        .unwrap();
        db
    }

    #[test]
    fn branch_follows_parent_chain_and_supports_siblings() {
        let db = setup();
        db.with(|c| {
            upsert(c, &msg("u1", None, MessageRole::User, "hi"))?;
            upsert(c, &msg("a1", Some("u1"), MessageRole::Assistant, "hello"))?;
            // A regenerated answer is a sibling of a1.
            upsert(c, &msg("a1b", Some("u1"), MessageRole::Assistant, "hey"))?;
            upsert(c, &msg("u2", Some("a1b"), MessageRole::User, "more"))?;
            let ids = |v: Vec<StoredMessage>| v.into_iter().map(|m| m.id).collect::<Vec<_>>();
            assert_eq!(ids(branch(c, "c1", "u2")?), ["u1", "a1b", "u2"]);
            assert_eq!(ids(branch(c, "c1", "a1")?), ["u1", "a1"]);
            assert_eq!(list_for_conversation(c, "c1")?.len(), 4);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn rejects_cross_conversation_links() {
        let db = setup();
        db.with(|c| {
            upsert(c, &msg("u1", None, MessageRole::User, "hi"))?;
            let mut foreign = msg("x", Some("u1"), MessageRole::Assistant, "no");
            foreign.conversation_id = "c2".into();
            assert!(upsert(c, &foreign).is_err());
            let mut moved = msg("u1", None, MessageRole::User, "hi");
            moved.conversation_id = "c2".into();
            assert!(upsert(c, &moved).is_err());
            assert!(branch(c, "c2", "u1").is_err());
            assert!(upsert(c, &msg("orphan", Some("missing"), MessageRole::User, "")).is_err());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn user_messages_are_immutable_but_assistant_checkpoints_update() {
        let db = setup();
        db.with(|c| {
            assert!(insert_if_absent(c, &msg("u1", None, MessageRole::User, "original"))?);
            assert!(!insert_if_absent(c, &msg("u1", None, MessageRole::User, "tampered"))?);
            let stored = get(c, "u1")?.unwrap();
            assert_eq!(stored.parts, vec![MessagePart::Text { text: "original".into() }]);

            let mut a = msg("a1", Some("u1"), MessageRole::Assistant, "par");
            a.status = MessageStatus::Running;
            upsert(c, &a)?;
            a.parts = vec![MessagePart::Text { text: "partial answer".into() }];
            a.status = MessageStatus::Complete;
            upsert(c, &a)?;
            let stored = get(c, "a1")?.unwrap();
            assert_eq!(stored.status, MessageStatus::Complete);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn search_finds_message_text() {
        let db = setup();
        db.with(|c| {
            upsert(c, &msg("u1", None, MessageRole::User, "tell me about quokkas"))?;
            let hits = conversations::list(c, Some("quokka"), false)?;
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].id, "c1");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn interrupted_runs_are_recovered_at_startup() {
        let db = setup();
        db.with(|c| {
            let mut a = msg("a1", None, MessageRole::Assistant, "partial");
            a.status = MessageStatus::Running;
            upsert(c, &a)?;
            c.execute(
                "INSERT INTO runs (id, conversation_id, assistant_message_id, provider, model, status, started_at)
                 VALUES ('r1', 'c1', 'a1', 'openai', 'm', 'running', 1)",
                [],
            )?;
            assert_eq!(mark_interrupted(c)?, 1);
            assert_eq!(get(c, "a1")?.unwrap().status, MessageStatus::Incomplete);
            let status: String = c.query_row("SELECT status FROM runs WHERE id = 'r1'", [], |r| r.get(0))?;
            assert_eq!(status, "interrupted");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn deleting_a_conversation_cascades() {
        let db = setup();
        db.with(|c| {
            upsert(c, &msg("u1", None, MessageRole::User, "hi"))?;
            conversations::delete(c, "c1")?;
            assert!(get(c, "u1")?.is_none());
            Ok(())
        })
        .unwrap();
    }
}
