//! Ordered, crash-safe transactional outbox. No SQLite lock is held across network I/O.
use super::{
    outbox,
    remote::RemoteStore,
    types::{Record, VectorConfig},
};
use crate::{error::AppResult, storage::Db};

pub async fn drain(db: &Db, remote: &RemoteStore) -> AppResult<u32> {
    let mut sent = 0;
    while sent < 32 {
        let Some(pending) = db.call(|c| outbox::head(c)).await? else { break };
        let id = pending.id;
        // Persist attempts before sending: process death after a send leaves a safe retry.
        db.call(move |c| {
            c.execute("UPDATE vector_outbox SET attempts=min(attempts+1,4294967295) WHERE id=?1", [id])?;
            Ok(())
        })
        .await?;
        remote.apply(&pending.record).await?;
        db.call(move |c| {
            c.execute("DELETE FROM vector_outbox WHERE id=?1", [id])?;
            Ok(())
        })
        .await?;
        sent += 1;
    }
    Ok(sent)
}

pub async fn import_page(db: &Db, records: Vec<Record>, cursor: Option<String>, now: i64) -> AppResult<()> {
    db.call(move |c| {
        let tx = c.transaction()?;
        for record in records {
            outbox::put(&tx, &record, false, now)?;
        }
        outbox::set_state(&tx, "scroll_cursor", cursor.as_deref().unwrap_or(""))?;
        if cursor.is_none() {
            outbox::set_state(&tx, "last_scroll_ms", &now.to_string())?;
        }
        tx.commit()?;
        Ok(())
    })
    .await
}

pub async fn cycle(db: &Db, remote: &RemoteStore, config: &VectorConfig, now: i64) -> AppResult<()> {
    let started = tokio::time::Instant::now();
    let current_time = || now.saturating_add(i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX));
    let retry = db.call(|c| Ok(outbox::state(c, "next_retry_ms")?.and_then(|v| v.parse::<i64>().ok()))).await?;
    if retry.is_some_and(|at| at > now) {
        return Ok(());
    }
    let result = async {
        remote.ensure_schema(config).await?;
        drain(db, remote).await?;
        let (cursor, last) = db
            .call(|c| {
                Ok((
                    outbox::state(c, "scroll_cursor")?.filter(|s| !s.is_empty()),
                    outbox::state(c, "last_scroll_ms")?.and_then(|v| v.parse::<i64>().ok()).unwrap_or(0),
                ))
            })
            .await?;
        if cursor.is_some() || now.saturating_sub(last) >= 60_000 {
            let (records, next) = remote.scroll(cursor, config).await?;
            import_page(db, records, next, current_time()).await?;
        }
        db.call(|c| {
            c.execute("DELETE FROM vector_sync_state WHERE key IN ('next_retry_ms','failures','last_error')", [])?;
            Ok(())
        })
        .await
    }
    .await;
    if let Err(error) = &result {
        // RemoteStore already strips peer text and metadata. Do not persist generic errors,
        // which may include document contents from a local database or schema parser.
        let message = match error {
            crate::error::AppError::NotConfigured(_) => "Qdrant credentials are not configured",
            crate::error::AppError::InvalidInput(_) => {
                "Qdrant schema or payload does not match the configured vector store"
            }
            _ => "Qdrant sync failed; queued writes will be retried",
        };
        // A slow/failed request must not consume its own retry delay.
        failure(db, current_time(), message).await?;
    }
    result
}

pub async fn failure(db: &Db, now: i64, message: &'static str) -> AppResult<()> {
    db.call(move |c| {
        let tx = c.transaction()?;
        let failures =
            outbox::state(&tx, "failures")?.and_then(|v| v.parse::<u32>().ok()).unwrap_or(0).saturating_add(1);
        outbox::set_state(&tx, "failures", &failures.to_string())?;
        outbox::set_state(&tx, "next_retry_ms", &now.saturating_add(outbox::retry_delay_ms(failures)).to_string())?;
        outbox::set_state(&tx, "last_error", message)?;
        tx.commit()?;
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::super::{remote::tests::*, types::Distance};
    use super::*;
    use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn drain_acknowledges_only_completed_rows_and_retries_in_order() {
        let db = Db::open_in_memory().unwrap();
        let server = MockServer::start().await;
        let r = record(10);
        let later = record(20);
        db.call(move |c| {
            let tx = c.transaction()?;
            outbox::put(&tx, &r, true, 10)?;
            outbox::put(&tx, &later, true, 20)?;
            tx.commit()?;
            Ok(())
        })
        .await
        .unwrap();
        Mock::given(path("/qdrant.Points/Upsert")).respond_with(ResponseTemplate::new(503)).mount(&server).await;
        assert!(drain(&db, &remote(&server)).await.is_err());
        db.call(|c| {
            let head = outbox::head(c)?.unwrap();
            assert_eq!(head.attempts, 1);
            assert_eq!(head.record.updated_at_ms, 10);
            Ok(())
        })
        .await
        .unwrap();
        server.reset().await;
        upsert_mock(&server).await;
        assert_eq!(drain(&db, &remote(&server)).await.unwrap(), 2);
        assert!(db.call(|c| outbox::head(c)).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn schema_mismatch_preserves_outbox_and_persists_backoff() {
        let db = Db::open_in_memory().unwrap();
        let server = MockServer::start().await;
        let r = record(10);
        db.call(move |c| {
            let tx = c.transaction()?;
            outbox::put(&tx, &r, true, 10)?;
            tx.commit()?;
            Ok(())
        })
        .await
        .unwrap();
        schema_mock(&server, 3).await;
        let config = VectorConfig { dimension: 2, distance: Distance::Cosine, embedding: None, remote: None };
        assert!(cycle(&db, &remote(&server), &config, 100_000).await.is_err());
        let retry = db.call(|c| outbox::state(c, "next_retry_ms")).await.unwrap().unwrap().parse::<i64>().unwrap();
        assert!(retry >= 101_000);
        let count = server.received_requests().await.unwrap().len();
        cycle(&db, &remote(&server), &config, 100_500).await.unwrap();
        assert_eq!(server.received_requests().await.unwrap().len(), count);
        assert!(db.call(|c| outbox::head(c)).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn page_cursor_and_newest_records_commit_together_without_echo() {
        let db = Db::open_in_memory().unwrap();
        let newer = record(30);
        let stale = record(10);
        let id = newer.id.clone();
        db.call(move |c| {
            let tx = c.transaction()?;
            outbox::put(&tx, &newer, true, 30)?;
            tx.commit()?;
            Ok(())
        })
        .await
        .unwrap();
        import_page(&db, vec![stale], Some(id.clone()), 100).await.unwrap();
        db.call(move |c| {
            assert_eq!(outbox::get(c, &id)?.unwrap().updated_at_ms, 30);
            assert_eq!(outbox::state(c, "scroll_cursor")?, Some(id));
            assert_eq!(c.query_row("SELECT count(*) FROM vector_outbox", [], |r| r.get::<_, i64>(0))?, 1);
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn retry_delay_begins_after_a_slow_failed_request() {
        let db = Db::open_in_memory().unwrap();
        let server = MockServer::start().await;
        let r = record(10);
        db.call(move |c| {
            let tx = c.transaction()?;
            outbox::put(&tx, &r, true, 10)?;
            tx.commit()?;
            Ok(())
        })
        .await
        .unwrap();
        schema_mock(&server, 2).await;
        Mock::given(path("/qdrant.Points/Upsert"))
            .respond_with(ResponseTemplate::new(503).set_delay(std::time::Duration::from_millis(30)))
            .mount(&server)
            .await;
        let config = VectorConfig { dimension: 2, distance: Distance::Cosine, embedding: None, remote: None };
        assert!(cycle(&db, &remote(&server), &config, 100_000).await.is_err());
        let retry = db.call(|c| outbox::state(c, "next_retry_ms")).await.unwrap().unwrap().parse::<i64>().unwrap();
        assert!(retry >= 101_030, "retry delay was consumed by network latency: {retry}");
    }
}
