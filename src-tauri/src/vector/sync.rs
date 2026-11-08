//! Ordered, crash-safe transactional outbox. No SQLite lock is held across network I/O.
use super::{
    outbox,
    remote::RemoteStore,
    types::{Record, VectorConfig},
};
use crate::{error::AppResult, storage::Db};

pub async fn drain(db: &Db, remote: &RemoteStore) -> AppResult<u32> {
    let mut sent = 0;
    let mut examined = 0;
    while examined < 32 {
        let Some(pending) = db.call(|c| outbox::head(c)).await? else { break };
        examined += 1;
        let id = pending.id;
        let record = pending.record.clone();
        // Persist attempts before sending: process death after a send leaves a safe retry.
        let permitted = db
            .call(move |c| {
                let tx = c.transaction()?;
                if !super::memory::outbound_eligible(&tx, &record)? {
                    tx.execute("DELETE FROM vector_outbox WHERE id=?1", [id])?;
                    tx.commit()?;
                    return Ok(false);
                }
                tx.execute("UPDATE vector_outbox SET attempts=min(attempts+1,4294967295) WHERE id=?1", [id])?;
                if record.memory.is_some() && !record.deleted {
                    tx.execute("UPDATE memory_vector_bindings SET ever_uploaded=1 WHERE vector_id=?1", [record.id])?;
                }
                tx.commit()?;
                Ok(true)
            })
            .await?;
        if !permitted {
            continue;
        }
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
            let record = crate::storage::cloud_memories::import(&tx, &record)?;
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

    fn receiver() -> Db {
        let db = Db::open_in_memory().unwrap();
        db.with(|conn| {
            crate::storage::conversations::create(conn, "personal", None, None, None)?;
            crate::storage::conversations::create_for_profile(
                conn,
                "coding",
                None,
                None,
                None,
                crate::storage::agent_profiles::AgentProfileId::Coding,
            )?;
            Ok(())
        })
        .unwrap();
        db
    }

    #[tokio::test]
    async fn unfamiliar_cloud_memory_is_a_deduplicated_unapproved_proposal_and_forgotten_sources_stay_suppressed() {
        use crate::storage::context;
        let (_directory, _sender, _store, record) = super::super::memory::tests::queued_memory().await;
        let db = receiver();
        import_page(&db, vec![record.clone()], None, 1).await.unwrap();
        import_page(&db, vec![record.clone()], None, 2).await.unwrap();
        let local = db
            .with(|conn| {
                let state = context::state(conn, "personal")?;
                assert_eq!(state.memories.len(), 1);
                let memory = &state.memories[0];
                assert_eq!(memory.status, "proposed");
                assert!(!memory.remote_embedding_eligible && !memory.sync_eligible);
                assert!(memory.source_ids.iter().any(|id| id == &format!("cloud-vector:{}", record.id)));
                assert!(context::assemble(conn, "personal", "herb")?.memory_ids.is_empty());
                assert!(context::state(conn, "coding")?.memories.is_empty());
                assert_eq!(conn.query_row("SELECT count(*) FROM vector_outbox", [], |row| row.get::<_, i64>(0))?, 0);
                context::review_memory(conn, &memory.id, "approved", None, 1)?;
                Ok(memory.id.clone())
            })
            .unwrap();
        let mut changed = record.clone();
        changed.updated_at_ms += 5;
        changed.text = "A genuinely new remote proposal".into();
        let metadata = changed.memory.as_mut().unwrap();
        metadata.revision += 1;
        metadata.record_hash = metadata.content_hash(&changed.text);
        import_page(&db, vec![changed.clone()], None, 3).await.unwrap();
        db.with(|conn| {
            assert_eq!(
                context::memory_by_id(conn, &local)?.body,
                "Personal herb preference",
                "remote data cannot overwrite local approval"
            );
            assert_eq!(context::state(conn, "personal")?.memories.len(), 2);
            context::review_memory(conn, &local, "deleted", None, 2)?;
            Ok(())
        })
        .unwrap();
        changed.updated_at_ms += 5;
        changed.text = "FORGOTTEN_REMOTE_REPLAY".into();
        let metadata = changed.memory.as_mut().unwrap();
        metadata.record_hash = metadata.content_hash(&changed.text);
        import_page(&db, vec![changed], None, 4).await.unwrap();
        db.with(|conn| {
            assert_eq!(
                conn.query_row("SELECT count(*) FROM memories WHERE body='FORGOTTEN_REMOTE_REPLAY'", [], |row| row
                    .get::<_, i64>(0))?,
                0
            );
            let projection = outbox::get(conn, &record.id)?.unwrap();
            assert!(projection.deleted && projection.text.is_empty());
            assert_eq!(projection.vector, vec![1., 0.]);
            assert_eq!(
                conn.query_row("SELECT count(*) FROM memory_transfer_grants", [], |row| row.get::<_, i64>(0))?,
                0
            );
            assert_eq!(conn.query_row("SELECT count(*) FROM vector_outbox", [], |row| row.get::<_, i64>(0))?, 0);
            Ok(())
        })
        .unwrap();
    }

    #[tokio::test]
    async fn unknown_cloud_profile_requires_assignment_and_known_revision_tombstones_never_echo() {
        use crate::storage::context;
        let (_directory, sender, _store, record) = super::super::memory::tests::queued_memory().await;
        let mut unknown = record.clone();
        let metadata = unknown.memory.as_mut().unwrap();
        metadata.profile_id = Some("unfamiliar-profile".into());
        metadata.record_hash = metadata.content_hash(&unknown.text);
        let db = receiver();
        import_page(&db, vec![unknown], None, 1).await.unwrap();
        db.with(|conn| {
            assert_eq!(context::state(conn, "personal")?.unassigned_memories.len(), 1);
            assert!(context::state(conn, "personal")?.memories.is_empty());
            assert!(context::assemble(conn, "personal", "herb")?.memory_ids.is_empty());
            Ok(())
        })
        .unwrap();
        let mut deleted = record;
        deleted.deleted = true;
        deleted.text.clear();
        deleted.vector = vec![1., 0.];
        deleted.updated_at_ms += 5;
        import_page(&sender, vec![deleted], None, 2).await.unwrap();
        sender
            .with(|conn| {
                let memory = context::memory_by_id(conn, "p")?;
                assert_eq!(memory.status, "deleted");
                assert!(memory.body.is_empty());
                assert_eq!(
                    conn.query_row("SELECT count(*) FROM vector_outbox", [], |row| row.get::<_, i64>(0))?,
                    0,
                    "known remote deletion must not echo into the upload queue"
                );
                Ok(())
            })
            .unwrap();
    }

    #[tokio::test]
    async fn memory_upload_rechecks_revoked_consent_before_the_actual_grpc_request() {
        let (_directory, db, _store, _record) = super::super::memory::tests::queued_memory().await;
        db.with(|conn| {
            conn.execute("DELETE FROM memory_transfer_grants WHERE kind='sync'", [])?;
            Ok(())
        })
        .unwrap();
        let server = MockServer::start().await;
        upsert_mock(&server).await;
        assert_eq!(drain(&db, &remote(&server)).await.unwrap(), 0);
        assert!(server.received_requests().await.unwrap().is_empty());
        assert!(db.with(|conn| outbox::head(conn)).unwrap().is_none());
    }

    #[tokio::test]
    async fn reviewed_memory_upload_and_forget_tombstone_use_the_real_qdrant_client() {
        use prost::Message;
        let (_directory, db, _store, record) = super::super::memory::tests::queued_memory().await;
        let server = MockServer::start().await;
        upsert_mock(&server).await;
        assert_eq!(drain(&db, &remote(&server)).await.unwrap(), 1);
        db.with(|conn| {
            assert!(conn.query_row(
                "SELECT ever_uploaded FROM memory_vector_bindings WHERE vector_id=?1",
                [&record.id],
                |row| row.get::<_, bool>(0)
            )?);
            crate::storage::context::review_memory(conn, "p", "deleted", None, 1)?;
            Ok(())
        })
        .unwrap();
        assert_eq!(drain(&db, &remote(&server)).await.unwrap(), 1);
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 2);
        let first = qdrant_client::qdrant::UpsertPoints::decode(&requests[0].body[5..]).unwrap();
        let last = qdrant_client::qdrant::UpsertPoints::decode(&requests[1].body[5..]).unwrap();
        let metadata = first.points[0].payload["memory"].clone().into_json();
        assert_eq!(metadata["memoryId"], "p");
        assert_eq!(metadata["exportProfileId"], "personal");
        assert_eq!(last.points[0].payload["text"].clone().into_json(), serde_json::json!(""));
        assert_eq!(last.points[0].payload["deleted"].clone().into_json(), serde_json::json!(true));
        assert!(
            first.points[0].payload["updated_at_ms"].clone().into_json().as_i64().unwrap()
                < last.points[0].payload["updated_at_ms"].clone().into_json().as_i64().unwrap()
        );
    }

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
    async fn stale_cloud_tombstone_cannot_delete_the_current_exact_local_revision() {
        let (_directory, db, _store, mut record) = super::super::memory::tests::queued_memory().await;
        record.deleted = true;
        record.text.clear();
        record.vector = vec![1., 0.];
        record.updated_at_ms -= 1;
        import_page(&db, vec![record], None, 1).await.unwrap();
        db.with(|conn| {
            let memory = crate::storage::context::memory_by_id(conn, "p")?;
            assert_eq!(memory.status, "approved");
            assert_eq!(memory.revision, 1);
            Ok(())
        })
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
