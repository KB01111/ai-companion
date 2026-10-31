//! Key/value application preferences and the provider model-list cache.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{de::DeserializeOwned, Serialize};

use super::now_ms;
use crate::error::AppResult;

pub fn get<T: DeserializeOwned>(conn: &Connection, key: &str) -> AppResult<Option<T>> {
    let raw: Option<String> =
        conn.query_row("SELECT value_json FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()?;
    Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
}

pub fn set<T: Serialize>(conn: &Connection, key: &str, value: &T) -> AppResult<()> {
    conn.execute(
        "INSERT INTO settings (key, value_json, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
        params![key, serde_json::to_string(value)?, now_ms()],
    )?;
    Ok(())
}

pub fn cached_models(conn: &Connection, provider: &str) -> AppResult<Option<(i64, String)>> {
    Ok(conn
        .query_row("SELECT fetched_at, models_json FROM model_cache WHERE provider = ?1", [provider], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?)
}

pub fn store_models(conn: &Connection, provider: &str, models_json: &str) -> AppResult<()> {
    conn.execute(
        "INSERT INTO model_cache (provider, fetched_at, models_json) VALUES (?1, ?2, ?3)
         ON CONFLICT(provider) DO UPDATE SET fetched_at = excluded.fetched_at, models_json = excluded.models_json",
        params![provider, now_ms(), models_json],
    )?;
    Ok(())
}

pub fn clear_models(conn: &Connection, provider: &str) -> AppResult<()> {
    conn.execute("DELETE FROM model_cache WHERE provider = ?1", [provider])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Db;

    #[test]
    fn settings_roundtrip_and_overwrite() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            assert_eq!(get::<String>(c, "theme")?, None);
            set(c, "theme", &"dark")?;
            assert_eq!(get::<String>(c, "theme")?.as_deref(), Some("dark"));
            set(c, "theme", &"light")?;
            assert_eq!(get::<String>(c, "theme")?.as_deref(), Some("light"));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn model_cache_roundtrip() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            assert!(cached_models(c, "openai")?.is_none());
            store_models(c, "openai", "[]")?;
            assert_eq!(cached_models(c, "openai")?.unwrap().1, "[]");
            clear_models(c, "openai")?;
            assert!(cached_models(c, "openai")?.is_none());
            Ok(())
        })
        .unwrap();
    }
}
