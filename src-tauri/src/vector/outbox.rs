//! All callers run these SQLite operations through Db::call.
use super::types::{Record, VectorConfig};
use crate::error::{AppError, AppResult};
use rusqlite::{params, Connection, OptionalExtension, Transaction};

pub const CONFIG: &str = "config";

pub fn state(c: &Connection, key: &str) -> AppResult<Option<String>> {
    Ok(c.query_row("SELECT value FROM vector_sync_state WHERE key=?1", [key], |r| r.get(0)).optional()?)
}

pub fn set_state(c: &Connection, key: &str, value: &str) -> AppResult<()> {
    c.execute(
        "INSERT INTO vector_sync_state(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![key, value],
    )?;
    Ok(())
}

pub fn config(c: &Connection) -> AppResult<Option<VectorConfig>> {
    state(c, CONFIG)?.map(|s| serde_json::from_str(&s).map_err(AppError::from)).transpose()
}

pub fn configure(c: &Transaction<'_>, config: &VectorConfig) -> AppResult<()> {
    if let Some(existing) = self::config(c)? {
        existing.validate_change(config)?;
    }
    set_state(c, CONFIG, &serde_json::to_string(config)?)?;
    Ok(())
}

pub fn get(c: &Connection, id: &str) -> AppResult<Option<Record>> {
    let json: Option<String> =
        c.query_row("SELECT payload FROM vector_records WHERE id=?1", [id], |r| r.get(0)).optional()?;
    json.map(|s| serde_json::from_str(&s).map_err(AppError::from)).transpose()
}

/// Newer timestamps win. Qdrant's first accepted value resolves timestamp ties between
/// devices, so equal remote revisions converge rather than leaving each device's own value.
/// Remote imports never echo into the outbox.
pub fn put(c: &Transaction<'_>, record: &Record, enqueue: bool, now: i64) -> AppResult<bool> {
    let payload = serde_json::to_string(record)?;
    let changed = c.execute(
        "INSERT INTO vector_records(id,payload,updated_at_ms,dirty) VALUES(?1,?2,?3,1)
         ON CONFLICT(id) DO UPDATE SET payload=excluded.payload,updated_at_ms=excluded.updated_at_ms,dirty=1
         WHERE excluded.updated_at_ms > vector_records.updated_at_ms
            OR (?4 AND excluded.updated_at_ms = vector_records.updated_at_ms AND excluded.payload != vector_records.payload)",
        params![record.id, payload, record.updated_at_ms, !enqueue],
    )? > 0;
    if changed && enqueue {
        c.execute("DELETE FROM vector_outbox WHERE record_id=?1", [&record.id])?;
        c.execute(
            "INSERT INTO vector_outbox(op,payload,created_ms,attempts,record_id) VALUES(?1,?2,?3,0,?4)",
            params![if record.deleted { "delete" } else { "upsert" }, payload, now, record.id],
        )?;
    }
    Ok(changed)
}

pub struct Pending {
    pub id: i64,
    pub record: Record,
    pub attempts: u32,
}

pub fn head(c: &Connection) -> AppResult<Option<Pending>> {
    let raw: Option<(i64, String, u32)> = c
        .query_row("SELECT id,payload,attempts FROM vector_outbox ORDER BY id LIMIT 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    raw.map(|(id, json, attempts)| Ok(Pending { id, record: serde_json::from_str(&json)?, attempts })).transpose()
}

pub fn dirty(c: &Connection) -> AppResult<Vec<Record>> {
    let mut stmt = c.prepare("SELECT payload FROM vector_records WHERE dirty=1 ORDER BY id LIMIT 128")?;
    let json = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    json.into_iter().map(|s| serde_json::from_str(&s).map_err(AppError::from)).collect()
}

pub fn mark_projected(c: &Transaction<'_>, records: &[Record]) -> AppResult<()> {
    for record in records {
        // A remote tie can change the payload without changing its timestamp during replay.
        c.execute(
            "UPDATE vector_records SET dirty=0 WHERE id=?1 AND payload=?2",
            params![record.id, serde_json::to_string(record)?],
        )?;
    }
    Ok(())
}

pub fn retry_delay_ms(attempts: u32) -> i64 {
    (1_000_i64 * (1_i64 << attempts.saturating_sub(1).min(9))).min(300_000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Db;

    #[test]
    fn coalescing_keeps_latest_tombstone_and_does_not_acknowledge_an_in_flight_replacement() {
        let db = Db::open_in_memory().unwrap();
        let mut r = record(10, false);
        db.with(|c| {
            let tx = c.transaction()?;
            put(&tx, &r, true, 10)?;
            let in_flight = head(&tx)?.unwrap().id;
            for at in 11..100 {
                r.updated_at_ms = at;
                put(&tx, &r, true, at)?;
            }
            r.updated_at_ms = 100;
            r.deleted = true;
            r.text.clear();
            put(&tx, &r, true, 100)?;
            tx.execute("DELETE FROM vector_outbox WHERE id=?1", [in_flight])?;
            assert_eq!(tx.query_row("SELECT count(*) FROM vector_outbox", [], |row| row.get::<_, i64>(0))?, 1);
            assert_eq!(head(&tx)?.unwrap().record, r);
            tx.commit()?;
            Ok(())
        })
        .unwrap();
    }
    fn record(at: i64, deleted: bool) -> Record {
        Record {
            id: uuid::Uuid::new_v4().to_string(),
            vector: vec![1., 0.],
            text: "private text".into(),
            source: "test".into(),
            updated_at_ms: at,
            deleted,
        }
    }

    #[test]
    fn enqueue_and_mutation_commit_or_rollback_together() {
        let db = Db::open_in_memory().unwrap();
        let r = record(10, false);
        db.with(|c| {
            {
                let tx = c.transaction()?;
                assert!(put(&tx, &r, true, 10)?);
            }
            assert!(get(c, &r.id)?.is_none());
            assert!(head(c)?.is_none());
            let tx = c.transaction()?;
            assert!(put(&tx, &r, true, 10)?);
            tx.commit()?;
            assert_eq!(head(c)?.unwrap().record, r);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn tombstones_reject_stale_backfill_and_remote_imports_do_not_echo() {
        let db = Db::open_in_memory().unwrap();
        let mut r = record(20, true);
        db.with(|c| {
            let tx = c.transaction()?;
            assert!(put(&tx, &r, true, 20)?);
            r.updated_at_ms = 10;
            r.deleted = false;
            assert!(!put(&tx, &r, false, 30)?);
            r.updated_at_ms = 30;
            assert!(put(&tx, &r, false, 30)?);
            tx.commit()?;
            assert_eq!(get(c, &r.id)?.unwrap(), r);
            assert_eq!(c.query_row("SELECT count(*) FROM vector_outbox", [], |r| r.get::<_, i64>(0))?, 1);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn backoff_grows_and_is_bounded_even_for_large_attempt_counts() {
        assert_eq!(retry_delay_ms(1), 1000);
        assert_eq!(retry_delay_ms(2), 2000);
        assert_eq!(retry_delay_ms(u32::MAX), 300000);
    }

    #[test]
    fn equal_remote_timestamp_converges_to_server_value_without_echo() {
        let db = Db::open_in_memory().unwrap();
        let mut r = record(10, false);
        db.with(|c| {
            let tx = c.transaction()?;
            assert!(put(&tx, &r, true, 10)?);
            r.text = "other device won the server tie".into();
            assert!(!put(&tx, &r, true, 10)?);
            assert!(put(&tx, &r, false, 10)?);
            assert!(!put(&tx, &r, false, 10)?);
            tx.commit()?;
            assert_eq!(get(c, &r.id)?.unwrap().text, r.text);
            assert_eq!(c.query_row("SELECT count(*) FROM vector_outbox", [], |r| r.get::<_, i64>(0))?, 1);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn projection_ack_does_not_clear_a_concurrent_remote_timestamp_tie() {
        let db = Db::open_in_memory().unwrap();
        let mut r = record(10, false);
        db.with(|c| {
            let tx = c.transaction()?;
            put(&tx, &r, true, 10)?;
            tx.commit()?;
            let old_projection = dirty(c)?;
            let tx = c.transaction()?;
            r.text = "remote winner".into();
            put(&tx, &r, false, 10)?;
            mark_projected(&tx, &old_projection)?;
            tx.commit()?;
            assert_eq!(dirty(c)?.len(), 1);
            let latest = dirty(c)?;
            let tx = c.transaction()?;
            mark_projected(&tx, &latest)?;
            tx.commit()?;
            assert!(dirty(c)?.is_empty());
            Ok(())
        })
        .unwrap();
    }
}
