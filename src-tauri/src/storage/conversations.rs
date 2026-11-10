use rusqlite::{params, Connection, OptionalExtension, Row};

use super::{
    models::{ConversationSummary, ModelSettings},
    now_ms,
};
use crate::error::{AppError, AppResult};

const COLUMNS: &str =
    "id, title, provider, model, model_settings_json, workspace_path, archived, created_at, updated_at, pinned, (SELECT MAX(created_at) FROM messages WHERE conversation_id=conversations.id), profile_id";
const PREFIXED_COLUMNS: &str = "c.id, c.title, c.provider, c.model, c.model_settings_json, c.workspace_path, c.archived, c.created_at, c.updated_at, c.pinned, (SELECT MAX(created_at) FROM messages WHERE conversation_id=c.id), c.profile_id";

fn from_row(r: &Row<'_>) -> rusqlite::Result<ConversationSummary> {
    let settings_json: String = r.get(4)?;
    Ok(ConversationSummary {
        id: r.get(0)?,
        profile_id: super::agent_profiles::enum_text(r, 11)?,
        title: r.get(1)?,
        provider: r.get(2)?,
        model: r.get(3)?,
        model_settings: serde_json::from_str(&settings_json).unwrap_or_default(),
        workspace_path: r.get(5)?,
        archived: r.get::<_, i64>(6)? != 0,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
        pinned: r.get::<_, i64>(9)? != 0,
        last_message_at: r.get(10)?,
        matched_excerpt: None,
    })
}

pub fn create(
    conn: &Connection,
    id: &str,
    provider: Option<&str>,
    model: Option<&str>,
    workspace_path: Option<&str>,
) -> AppResult<ConversationSummary> {
    let profile = if workspace_path.is_some_and(|path| !path.trim().is_empty()) {
        super::agent_profiles::AgentProfileId::Coding
    } else {
        super::agent_profiles::AgentProfileId::Personal
    };
    create_for_profile(conn, id, provider, model, workspace_path, profile)
}

pub fn create_for_profile(
    conn: &Connection,
    id: &str,
    provider: Option<&str>,
    model: Option<&str>,
    workspace_path: Option<&str>,
    profile: super::agent_profiles::AgentProfileId,
) -> AppResult<ConversationSummary> {
    let now = now_ms();
    conn.execute(
        "INSERT INTO conversations (id, provider, model, workspace_path, created_at, updated_at, profile_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6)",
        params![id, provider, model, workspace_path, now, profile.as_str()],
    )?;
    get(conn, id)
}

pub fn get(conn: &Connection, id: &str) -> AppResult<ConversationSummary> {
    conn.query_row(&format!("SELECT {COLUMNS} FROM conversations WHERE id = ?1"), [id], from_row)
        .optional()?
        .ok_or_else(|| AppError::NotFound(format!("conversation {id} not found")))
}

pub fn exists(conn: &Connection, id: &str) -> AppResult<bool> {
    Ok(conn.query_row("SELECT 1 FROM conversations WHERE id = ?1", [id], |_| Ok(())).optional()?.is_some())
}

/// Keyset pagination remains stable when another conversation moves to the top.
pub fn page(conn: &Connection, query: Option<&str>, after: Option<&str>) -> AppResult<super::models::ConversationPage> {
    navigation_page(conn, query, after, false)
}

pub fn archived_page(conn: &Connection, after: Option<&str>) -> AppResult<super::models::ConversationPage> {
    navigation_page(conn, None, after, true)
}

fn navigation_page(
    conn: &Connection,
    query: Option<&str>,
    after: Option<&str>,
    archived: bool,
) -> AppResult<super::models::ConversationPage> {
    let cursor: Option<(bool, i64, String)> = after
        .map(|v| serde_json::from_str(v).map_err(|_| AppError::InvalidInput("invalid conversation cursor".into())))
        .transpose()?;
    let (pinned, at, id) = cursor.unwrap_or((true, i64::MAX, String::new()));
    let query = query.map(str::trim).filter(|v| !v.is_empty());
    let pattern = query.map(str::trim).filter(|v| !v.is_empty()).map(|v| format!("%{}%", escape_like(v)));
    let sql = format!(
        "SELECT {cols} FROM conversations c WHERE NOT EXISTS (SELECT 1 FROM projects WHERE library_id=c.id) AND c.archived=?5
        AND (c.pinned < ?4 OR (c.pinned = ?4 AND (c.updated_at < ?1 OR (c.updated_at = ?1 AND c.id > ?2))))
        AND (?3 IS NULL OR c.title LIKE ?3 ESCAPE '\\' OR EXISTS
            (SELECT 1 FROM messages m WHERE m.conversation_id=c.id AND m.search_text LIKE ?3 ESCAPE '\\'))
        ORDER BY c.pinned DESC, c.updated_at DESC, c.id ASC LIMIT 51",
        cols = prefixed_columns()
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut conversations =
        stmt.query_map(params![at, id, pattern, pinned, archived], from_row)?.collect::<Result<Vec<_>, _>>()?;
    let more = conversations.len() > 50;
    conversations.truncate(50);
    if let Some(query) = query {
        for conversation in &mut conversations {
            let text: Option<String> = conn.query_row(
                "SELECT search_text FROM messages WHERE conversation_id=?1 AND search_text LIKE ?2 ESCAPE '\\' ORDER BY created_at DESC LIMIT 1",
                params![conversation.id,pattern],|r|r.get(0)).optional()?;
            conversation.matched_excerpt = text.map(|text| excerpt(&text, query));
        }
    }
    let next_cursor = if more {
        conversations.last().map(|c| serde_json::to_string(&(c.pinned, c.updated_at, &c.id))).transpose()?
    } else {
        None
    };
    Ok(super::models::ConversationPage { conversations, next_cursor })
}

fn excerpt(text: &str, query: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    // SQLite LIKE is ASCII case-insensitive. Find on chars to keep Unicode boundaries intact.
    let needle: Vec<char> = query.chars().map(|c| c.to_ascii_lowercase()).collect();
    let at = chars
        .windows(needle.len().max(1))
        .position(|w| w.iter().map(|c| c.to_ascii_lowercase()).eq(needle.iter().copied()))
        .unwrap_or(0);
    let start = at.saturating_sub(60);
    let end = (start + 180).min(chars.len());
    format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        chars[start..end].iter().collect::<String>(),
        if end < chars.len() { "…" } else { "" }
    )
}

/// List conversations, newest activity first. A query matches titles and message text.
pub fn list(conn: &Connection, query: Option<&str>, include_archived: bool) -> AppResult<Vec<ConversationSummary>> {
    let archived_filter = if include_archived { "" } else { "AND c.archived = 0" };
    let query = query.map(str::trim).filter(|q| !q.is_empty());
    match query {
        None => {
            let sql = format!(
                "SELECT {cols} FROM conversations c WHERE NOT EXISTS (SELECT 1 FROM projects WHERE library_id=c.id) {archived_filter}
                 ORDER BY c.pinned DESC, c.updated_at DESC LIMIT 500",
                cols = prefixed_columns()
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([], from_row)?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        }
        Some(q) => {
            let pattern = format!("%{}%", escape_like(q));
            let sql = format!(
                "SELECT {cols} FROM conversations c
                 WHERE NOT EXISTS (SELECT 1 FROM projects WHERE library_id=c.id) AND (c.title LIKE ?1 ESCAPE '\\'
                        OR EXISTS (SELECT 1 FROM messages m
                                   WHERE m.conversation_id = c.id AND m.search_text LIKE ?1 ESCAPE '\\'))
                 {archived_filter}
                 ORDER BY c.pinned DESC, c.updated_at DESC LIMIT 100",
                cols = prefixed_columns()
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([pattern], from_row)?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        }
    }
}

fn prefixed_columns() -> String {
    PREFIXED_COLUMNS.into()
}

fn escape_like(q: &str) -> String {
    q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

pub fn rename(conn: &Connection, id: &str, title: &str) -> AppResult<()> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 200 {
        return Err(AppError::InvalidInput("title must be 1-200 characters".into()));
    }
    let n = conn.execute(
        "UPDATE conversations SET title = ?2, title_is_custom = 1, updated_at = ?3 WHERE id = ?1",
        params![id, title, now_ms()],
    )?;
    if n == 0 {
        return Err(AppError::NotFound(format!("conversation {id} not found")));
    }
    Ok(())
}

/// Set an automatic title unless the user has chosen one. Returns the effective title.
pub fn set_auto_title(conn: &Connection, id: &str, title: &str) -> AppResult<String> {
    conn.execute(
        "UPDATE conversations SET title = ?2 WHERE id = ?1 AND title_is_custom = 0 AND title = 'New chat'",
        params![id, title],
    )?;
    Ok(get(conn, id)?.title)
}

pub fn set_archived(conn: &Connection, id: &str, archived: bool) -> AppResult<()> {
    get(conn, id)?;
    conn.execute("UPDATE conversations SET archived = ?2 WHERE id = ?1", params![id, archived as i64])?;
    Ok(())
}

pub fn delete(conn: &Connection, id: &str) -> AppResult<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM audit_log WHERE run_id IN (SELECT id FROM runs WHERE conversation_id=?1) OR subject=?1",
        [id],
    )?;
    for statement in [
        "DELETE FROM memories WHERE scope='chat' AND scope_id=?1",
        "DELETE FROM approvals WHERE conversation_id=?1",
        "DELETE FROM tool_executions WHERE conversation_id=?1",
        "DELETE FROM runs WHERE conversation_id=?1",
        "DELETE FROM messages WHERE conversation_id=?1",
        "DELETE FROM conversations WHERE id=?1",
    ] {
        tx.execute(statement, [id])?;
    }
    tx.commit()?;
    Ok(())
}

pub fn set_model(conn: &Connection, id: &str, provider: &str, model: &str, settings: &ModelSettings) -> AppResult<()> {
    settings.validate().map_err(AppError::InvalidInput)?;
    let old = get(conn, id)?;
    let mut settings = settings.clone();
    if old.provider.as_deref() != Some(provider) || old.model.as_deref() != Some(model) {
        settings.native_audio = None;
        conn.execute("UPDATE chat_context SET reasoning=NULL WHERE conversation_id=?1", [id])?;
    }
    let n = conn.execute(
        "UPDATE conversations SET provider = ?2, model = ?3, model_settings_json = ?4, updated_at = ?5 WHERE id = ?1",
        params![id, provider, model, serde_json::to_string(&settings)?, now_ms()],
    )?;
    if n == 0 {
        return Err(AppError::NotFound(format!("conversation {id} not found")));
    }
    Ok(())
}

pub fn set_workspace(conn: &Connection, id: &str, path: Option<&str>) -> AppResult<()> {
    let n = conn.execute(
        "UPDATE conversations SET workspace_path = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, path, now_ms()],
    )?;
    if n == 0 {
        return Err(AppError::NotFound(format!("conversation {id} not found")));
    }
    Ok(())
}

pub fn head(conn: &Connection, id: &str) -> AppResult<Option<String>> {
    Ok(conn
        .query_row("SELECT head_message_id FROM conversations WHERE id = ?1", [id], |r| r.get(0))
        .optional()?
        .flatten())
}

pub fn set_head(conn: &Connection, id: &str, message_id: &str) -> AppResult<()> {
    get(conn, id)?;
    let owner: Option<String> =
        conn.query_row("SELECT conversation_id FROM messages WHERE id=?1", [message_id], |r| r.get(0)).optional()?;
    match owner {
        Some(owner) if owner == id => {}
        Some(_) => return Err(AppError::Security("branch belongs to a different conversation".into())),
        None => return Err(AppError::NotFound("branch message not found".into())),
    }
    conn.execute(
        "UPDATE conversations SET head_message_id = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, message_id, now_ms()],
    )?;
    Ok(())
}

pub fn set_pinned(conn: &Connection, id: &str, pinned: bool) -> AppResult<()> {
    get(conn, id)?;
    conn.execute("UPDATE conversations SET pinned=?2 WHERE id=?1", params![id, pinned])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Db;

    #[test]
    fn navigation_pins_archives_and_validates_selected_head() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            create(c, "a", None, None, None)?;
            create(c, "b", None, None, None)?;
            c.execute("UPDATE conversations SET updated_at=1 WHERE id='a'", [])?;
            c.execute("INSERT INTO messages(id,conversation_id,role,search_text,created_at) VALUES('m','a','user','before matched needle after',10)", [])?;
            assert!(set_head(c, "b", "m").is_err());
            assert!(set_head(c, "a", "missing").is_err());
            set_head(c, "a", "m")?;
            assert_eq!(head(c,"a")?.as_deref(),Some("m"));
            set_pinned(c, "a", true)?;
            assert_eq!(page(c,None,None)?.conversations[0].id,"a");
            assert_eq!(page(c,Some("needle"),None)?.conversations[0].matched_excerpt.as_deref(),Some("before matched needle after"));
            assert_eq!(get(c,"a")?.last_message_at,Some(10));
            set_archived(c,"a",true)?;
            assert_eq!(page(c,None,None)?.conversations.len(),1);
            assert_eq!(archived_page(c,None)?.conversations[0].id,"a");
            set_archived(c,"a",false)?;
            assert_eq!(page(c,None,None)?.conversations[0].id,"a");
            assert!(set_archived(c,"missing",true).is_err());
            Ok(())
        }).unwrap();
    }

    #[test]
    fn navigation_cursor_covers_pin_buckets_and_restores_branch_after_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        let db = Db::open(&path).unwrap();
        db.with(|c| {
            for n in 0..137 {
                let id = format!("c{n:03}");
                create(c, &id, None, None, None)?;
                if n < 73 {
                    set_pinned(c, &id, true)?;
                }
            }
            c.execute("UPDATE conversations SET updated_at=1", [])?;
            c.execute(
                "INSERT INTO messages(id,conversation_id,role,created_at) VALUES('selected','c000','user',1)",
                [],
            )?;
            set_head(c, "c000", "selected")?;
            let mut after = None;
            let mut all = Vec::new();
            loop {
                let next = page(c, None, after.as_deref())?;
                all.extend(next.conversations);
                after = next.next_cursor;
                if after.is_none() {
                    break;
                }
            }
            assert_eq!(all.len(), 137);
            assert!(all[..73].iter().all(|c| c.pinned));
            let mut ids = all.into_iter().map(|c| c.id).collect::<Vec<_>>();
            ids.sort();
            ids.dedup();
            assert_eq!(ids.len(), 137);
            Ok(())
        })
        .unwrap();
        drop(db);
        let reopened = Db::open(&path).unwrap();
        reopened
            .with(|c| {
                assert_eq!(head(c, "c000")?.as_deref(), Some("selected"));
                assert!(get(c, "c000")?.pinned);
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn pages_cover_537_tied_chats_and_search_older_messages() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            for n in 0..537 {
                let id = format!("chat-{n:04}");
                create(c, &id, None, None, None)?;
            }
            c.execute("UPDATE conversations SET updated_at = 1", [])?;
            c.execute("INSERT INTO messages(id,conversation_id,role,search_text,created_at) VALUES('m','chat-0000','user','hidden needle',1)", [])?;
            let mut after = None;
            let mut ids = Vec::new();
            loop {
                let page = page(c, None, after.as_deref())?;
                assert!(page.conversations.len() <= 50);
                ids.extend(page.conversations.iter().map(|v| v.id.clone()));
                after = page.next_cursor;
                if after.is_none() { break; }
            }
            assert_eq!(ids.len(), 537);
            ids.sort(); ids.dedup();
            assert_eq!(ids.len(), 537);
            assert_eq!(page(c, Some("hidden needle"), None)?.conversations[0].id, "chat-0000");
            assert!(page(c, None, Some("invalid")).is_err());
            Ok(())
        }).unwrap();
    }

    #[test]
    fn deletion_removes_owned_operational_rows_and_is_transactional() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            create(c,"a",None,None,None)?;
            create(c,"b",None,None,None)?;
            for id in ["a","b"] {
                crate::storage::audit::run_started(c,id,id,"m","openai","model")?;
                crate::storage::audit::tool_started(c,id,id,id,"call","read","path")?;
                crate::storage::audit::log(c,"tool",Some(id),None,serde_json::json!({}))?;
            }
            c.execute_batch("CREATE TRIGGER reject_delete BEFORE DELETE ON conversations WHEN OLD.id = 'a' BEGIN SELECT RAISE(ABORT, 'no'); END;")?;
            assert!(delete(c,"a").is_err());
            assert_eq!(crate::storage::audit::audit_for_run(c,"a")?.len(),1);
            c.execute_batch("DROP TRIGGER reject_delete;")?;
            delete(c,"a")?;
            assert!(crate::storage::audit::audit_for_run(c,"a")?.is_empty());
            assert_eq!(crate::storage::audit::audit_for_run(c,"b")?.len(),1);
            let count: i64 = c.query_row("SELECT count(*) FROM tool_executions WHERE conversation_id='a'",[],|r|r.get(0))?;
            assert_eq!(count,0);
            Ok(())
        }).unwrap();
    }

    #[test]
    fn create_rename_delete() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            let conv = create(c, "c1", Some("openai"), Some("gpt"), None)?;
            assert_eq!(conv.title, "New chat");
            rename(c, "c1", "  My chat ")?;
            assert_eq!(get(c, "c1")?.title, "My chat");
            assert!(rename(c, "c1", "   ").is_err());
            assert!(rename(c, "missing", "x").is_err());
            // A custom title is never overwritten by the automatic one.
            assert_eq!(set_auto_title(c, "c1", "auto")?, "My chat");
            delete(c, "c1")?;
            assert!(get(c, "c1").is_err());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn auto_title_applies_once() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            create(c, "c1", None, None, None)?;
            assert_eq!(set_auto_title(c, "c1", "First")?, "First");
            assert_eq!(set_auto_title(c, "c1", "Second")?, "First");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn search_escapes_wildcards_and_orders_by_recency() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            create(c, "a", None, None, None)?;
            create(c, "b", None, None, None)?;
            rename(c, "a", "100% done")?;
            rename(c, "b", "plain title")?;
            let hits = list(c, Some("100%"), false)?;
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].id, "a");
            assert_eq!(list(c, Some("%"), false)?.len(), 1, "% must be literal, not a wildcard");
            assert_eq!(list(c, None, false)?.len(), 2);
            set_archived(c, "a", true)?;
            assert_eq!(list(c, None, false)?.len(), 1);
            assert_eq!(list(c, None, true)?.len(), 2);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn model_settings_validated_and_persisted() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            create(c, "c1", None, None, None)?;
            let ok = ModelSettings {
                temperature: Some(0.5),
                max_output_tokens: Some(1000),
                context_window: Some(8192),
                ..Default::default()
            };
            set_model(c, "c1", "anthropic", "m", &ok)?;
            let conv = get(c, "c1")?;
            assert_eq!(conv.provider.as_deref(), Some("anthropic"));
            assert_eq!(conv.model_settings, ok);
            let bad = ModelSettings { temperature: Some(9.0), ..Default::default() };
            assert!(set_model(c, "c1", "anthropic", "m", &bad).is_err());
            Ok(())
        })
        .unwrap();
    }
}
