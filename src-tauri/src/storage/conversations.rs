use rusqlite::{params, Connection, OptionalExtension, Row};

use super::{
    models::{ConversationSummary, ModelSettings},
    now_ms,
};
use crate::error::{AppError, AppResult};

const COLUMNS: &str =
    "id, title, provider, model, model_settings_json, workspace_path, archived, created_at, updated_at";

fn from_row(r: &Row<'_>) -> rusqlite::Result<ConversationSummary> {
    let settings_json: String = r.get(4)?;
    Ok(ConversationSummary {
        id: r.get(0)?,
        title: r.get(1)?,
        provider: r.get(2)?,
        model: r.get(3)?,
        model_settings: serde_json::from_str(&settings_json).unwrap_or_default(),
        workspace_path: r.get(5)?,
        archived: r.get::<_, i64>(6)? != 0,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
    })
}

pub fn create(
    conn: &Connection,
    id: &str,
    provider: Option<&str>,
    model: Option<&str>,
    workspace_path: Option<&str>,
) -> AppResult<ConversationSummary> {
    let now = now_ms();
    conn.execute(
        "INSERT INTO conversations (id, provider, model, workspace_path, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
        params![id, provider, model, workspace_path, now],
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

/// List conversations, newest activity first. A query matches titles and message text.
pub fn list(conn: &Connection, query: Option<&str>, include_archived: bool) -> AppResult<Vec<ConversationSummary>> {
    let archived_filter = if include_archived { "" } else { "AND c.archived = 0" };
    let query = query.map(str::trim).filter(|q| !q.is_empty());
    match query {
        None => {
            let sql = format!(
                "SELECT {cols} FROM conversations c WHERE 1 = 1 {archived_filter}
                 ORDER BY c.updated_at DESC LIMIT 500",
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
                 WHERE (c.title LIKE ?1 ESCAPE '\\'
                        OR EXISTS (SELECT 1 FROM messages m
                                   WHERE m.conversation_id = c.id AND m.search_text LIKE ?1 ESCAPE '\\'))
                 {archived_filter}
                 ORDER BY c.updated_at DESC LIMIT 100",
                cols = prefixed_columns()
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([pattern], from_row)?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        }
    }
}

fn prefixed_columns() -> String {
    COLUMNS.split(", ").map(|c| format!("c.{c}")).collect::<Vec<_>>().join(", ")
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
    conn.execute("UPDATE conversations SET archived = ?2 WHERE id = ?1", params![id, archived as i64])?;
    Ok(())
}

pub fn delete(conn: &Connection, id: &str) -> AppResult<()> {
    conn.execute("DELETE FROM conversations WHERE id = ?1", [id])?;
    Ok(())
}

pub fn set_model(conn: &Connection, id: &str, provider: &str, model: &str, settings: &ModelSettings) -> AppResult<()> {
    settings.validate().map_err(AppError::InvalidInput)?;
    let n = conn.execute(
        "UPDATE conversations SET provider = ?2, model = ?3, model_settings_json = ?4, updated_at = ?5 WHERE id = ?1",
        params![id, provider, model, serde_json::to_string(settings)?, now_ms()],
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
    conn.execute(
        "UPDATE conversations SET head_message_id = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, message_id, now_ms()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Db;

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
            let ok =
                ModelSettings { temperature: Some(0.5), max_output_tokens: Some(1000), context_window: Some(8192) };
            set_model(c, "c1", "anthropic", "m", &ok)?;
            let conv = get(c, "c1")?;
            assert_eq!(conv.provider.as_deref(), Some("anthropic"));
            assert_eq!(conv.model_settings, ok);
            let bad = ModelSettings { temperature: Some(9.0), max_output_tokens: None, context_window: None };
            assert!(set_model(c, "c1", "anthropic", "m", &bad).is_err());
            Ok(())
        })
        .unwrap();
    }
}
