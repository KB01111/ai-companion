//! Approved-memory indexing and retrieval use the existing configured embedding service.
//! Remote transfers remain disabled unless both profile and record consent permit them.
use super::*;
use crate::storage::{
    agent_profiles, context,
    memory_transfers::{self, TransferKind},
    memory_vectors,
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Route {
    remote: bool,
    profile_revision: i64,
}

/// Whether the embedding provider's endpoint override points at this machine.
/// Only numeric loopback addresses count as local. DNS/hosts-file aliases cannot
/// silently turn a local-only preference into permission to send personal text.
pub(super) fn loopback_embedding(conn: &rusqlite::Connection, embedding: &EmbeddingConfig) -> AppResult<bool> {
    Ok(crate::agent::providers::endpoint_overrides(conn)?
        .get(embedding.provider.as_str())
        .and_then(|endpoint| reqwest::Url::parse(endpoint).ok())
        .and_then(|url| url.host_str().map(str::to_string))
        .and_then(|host| host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().ok())
        .is_some_and(|address| address.is_loopback()))
}

fn route(conn: &rusqlite::Connection, conversation: &str, config: &VectorConfig) -> AppResult<Option<Route>> {
    let Some(embedding) = &config.embedding else {
        return Ok(None);
    };
    let profile = agent_profiles::get(conn, agent_profiles::conversation_profile(conn, conversation)?)?;
    let local = loopback_embedding(conn, embedding)?;
    if !local && !profile.remote_embeddings_enabled {
        return Ok(None);
    }
    if !local {
        let consent: Option<String> = conn.query_row(
            "SELECT remote_embedding_destination FROM agent_profiles WHERE id=?1",
            [profile.id.as_str()],
            |row| row.get(0),
        )?;
        if consent.as_deref() != Some(memory_transfers::destination(conn, TransferKind::Embedding)?.1.as_str()) {
            return Ok(None);
        }
    }
    Ok(Some(Route { remote: !local, profile_revision: profile.revision }))
}

impl VectorStore {
    async fn memory_embedding(
        &self,
        text: &str,
        config: &VectorConfig,
        cancel: &CancellationToken,
        host: Option<&dyn embed::MemoryEmbeddingHost>,
    ) -> AppResult<Vec<f32>> {
        let vector = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(AppError::InvalidInput("Memory retrieval was cancelled.".into())),
            result = tokio::time::timeout(std::time::Duration::from_secs(15),async {
                match host {Some(host)=>host.embed_memory(self.embeddings.as_ref(),text,config,cancel).await,
                    None=>self.embeddings.embed(text,config).await}
            }) =>
                result.map_err(|_| AppError::Internal("Memory embedding timed out.".into()))??,
        };
        config.validate_vector(&vector)?;
        Ok(vector)
    }

    /// Called by an owned user operation, never by an automatic personal background loop.
    /// Projection text is discarded; the result contains only rechecked SQLite memory bytes.
    #[cfg(test)]
    pub(crate) async fn relevant_memories(
        &self,
        conversation: &str,
        query: &str,
        cancel: &CancellationToken,
    ) -> AppResult<Vec<context::Memory>> {
        self.relevant_memories_owned(conversation, query, cancel, None).await
    }
    pub(crate) async fn relevant_memories_owned(
        &self,
        conversation: &str,
        query: &str,
        cancel: &CancellationToken,
        host: Option<&dyn embed::MemoryEmbeddingHost>,
    ) -> AppResult<Vec<context::Memory>> {
        if conversation.starts_with("temporary-") || cancel.is_cancelled() {
            return Ok(vec![]);
        }
        let config = match self.config().await {
            Ok(config) => config,
            Err(AppError::NotConfigured(_)) => return Ok(vec![]),
            Err(error) => return Err(error),
        };
        let (owner, expected_config) = (conversation.to_string(), config.clone());
        let Some(allowed_route) = self.db.call(move |conn| route(conn, &owner, &expected_config)).await? else {
            return Ok(vec![]);
        };
        let (owner, search) = (conversation.to_string(), query.to_string());
        let memories = self.db.call(move |conn| context::approved_memory_candidates(conn, &owner, &search)).await?;
        // At most eight missing revisions are embedded during one user operation.
        let mut indexed = 0;
        for memory in memories {
            if indexed >= 8 {
                break;
            }
            if allowed_route.remote && !memory.remote_embedding_eligible {
                continue;
            }
            let (id, revision) = (memory.id.clone(), memory.revision);
            let exists = self
                .db
                .call(move |conn| {
                    Ok(conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM memory_vector_bindings WHERE memory_id=?1 AND memory_revision=?2)",
                        rusqlite::params![id, revision],
                        |row| row.get::<_, bool>(0),
                    )?)
                })
                .await?;
            if exists {
                continue;
            }
            let (owner, expected_config, expected) = (conversation.to_string(), config.clone(), memory.clone());
            let permitted = self
                .db
                .call(move |conn| {
                    if route(conn, &owner, &expected_config)? != Some(allowed_route) {
                        return Ok(false);
                    }
                    Ok(memory_vectors::revision_for_index(conn, &owner, &expected.id, expected.revision)?.is_some_and(
                        |current| {
                            current.body == expected.body
                                && (!allowed_route.remote || current.remote_embedding_eligible)
                        },
                    ) && (!allowed_route.remote
                        || memory_transfers::authorized(
                            conn,
                            agent_profiles::conversation_profile(conn, &owner)?,
                            &expected.id,
                            expected.revision,
                            TransferKind::Embedding,
                        )?))
                })
                .await?;
            if !permitted {
                continue;
            }
            let vector = self.memory_embedding(&memory.body, &config, cancel, host).await?;
            let _writes =
                tokio::select! { biased; _=cancel.cancelled()=>return Ok(vec![]), guard=self.writes.lock()=>guard };
            let (owner, expected_config, token) = (conversation.to_string(), config.clone(), cancel.clone());
            self.db
                .call(move |conn| {
                    if token.is_cancelled() {
                        return Ok(());
                    }
                    let Some(current_route) = route(conn, &owner, &expected_config)? else {
                        return Ok(());
                    };
                    if current_route.remote != allowed_route.remote
                        || current_route.profile_revision != allowed_route.profile_revision
                    {
                        return Ok(());
                    }
                    if !memory_vectors::revision_for_index(conn, &owner, &memory.id, memory.revision)?.is_some_and(
                        |current| {
                            current.body == memory.body && (!current_route.remote || current.remote_embedding_eligible)
                        },
                    ) {
                        return Ok(());
                    }
                    if conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM memory_vector_bindings WHERE memory_id=?1 AND memory_revision=?2)",
                        rusqlite::params![memory.id, memory.revision],
                        |row| row.get::<_, bool>(0),
                    )? {
                        return Ok(());
                    }
                    if current_route.remote
                        && !memory_transfers::authorized(
                            conn,
                            agent_profiles::conversation_profile(conn, &owner)?,
                            &memory.id,
                            memory.revision,
                            TransferKind::Embedding,
                        )?
                    {
                        return Ok(());
                    }
                    let record = Record {
                        id: uuid::Uuid::new_v4().to_string(),
                        vector,
                        text: memory.body,
                        source: format!("helios-memory:{}:{}", memory.id, memory.revision),
                        updated_at_ms: now_ms(),
                        deleted: false,
                        memory: None,
                    };
                    record.validate(&expected_config)?;
                    let tx = conn.transaction()?;
                    // Qdrant needs a separate reviewed eligibility action. Indexing never queues uploads.
                    outbox::put(&tx, &record, false, record.updated_at_ms)?;
                    memory_vectors::bind(&tx, &record.id, &memory.id, memory.revision)?;
                    enqueue_reviewed_export(
                        &tx,
                        &record,
                        &context::memory_by_id(&tx, &memory.id)?,
                        agent_profiles::conversation_profile(&tx, &owner)?,
                    )?;
                    if token.is_cancelled() {
                        return Ok(());
                    } // The uncommitted transaction rolls back.
                    tx.commit()?;
                    Ok(())
                })
                .await?;
            indexed += 1;
        }
        let owner = conversation.to_string();
        let scope = self.db.call(move |conn| memory_vectors::candidates(conn, &owner)).await?;
        if scope.is_empty() || cancel.is_cancelled() || query.trim().is_empty() {
            return Ok(vec![]);
        }
        let query = query.chars().take(4096).collect::<String>();
        let (owner, expected_config) = (conversation.to_string(), config.clone());
        if self.db.call(move |conn| route(conn, &owner, &expected_config)).await? != Some(allowed_route) {
            return Ok(vec![]);
        }
        let vector = self.memory_embedding(&query, &config, cancel, host).await?;
        let _writes =
            tokio::select! { biased; _=cancel.cancelled()=>return Ok(vec![]), guard=self.writes.lock()=>guard };
        let session = self.session().await?;
        self.project(&session).await?;
        let ids = scope.iter().map(|candidate| candidate.vector_id.clone()).collect::<Vec<_>>();
        let hits = session.local.search_scoped(&vector, 8, &ids).await?;
        let (owner, token) = (conversation.to_string(), cancel.clone());
        self.db
            .call(move |conn| {
                if token.is_cancelled() {
                    return Ok(vec![]);
                }
                memory_vectors::recheck(conn, &owner, &scope, &hits.into_iter().map(|hit| hit.id).collect::<Vec<_>>())
            })
            .await
    }
}

pub(crate) fn enqueue_reviewed_export(
    tx: &rusqlite::Transaction<'_>,
    record: &Record,
    memory: &context::Memory,
    profile: agent_profiles::AgentProfileId,
) -> AppResult<()> {
    if !memory_transfers::authorized(tx, profile, &memory.id, memory.revision, TransferKind::Sync)? {
        return Ok(());
    }
    let mut record = record.clone();
    if record.deleted || record.text != memory.body {
        return Err(AppError::Security("Memory export differs from its approved revision.".into()));
    }
    record.source = format!("helios-memory:{}:{}", memory.id, memory.revision);
    record.memory = Some(export_metadata(tx, memory, profile)?);
    record.updated_at_ms = now_ms().max(record.updated_at_ms.saturating_add(1));
    outbox::put(tx, &record, true, now_ms())?;
    Ok(())
}

pub(crate) fn export_metadata(
    conn: &rusqlite::Connection,
    memory: &context::Memory,
    profile: agent_profiles::AgentProfileId,
) -> AppResult<MemoryVectorMetadata> {
    let (_, destination_hash) = memory_transfers::destination(conn, TransferKind::Sync)?;
    let metadata = MemoryVectorMetadata {
        version: 1,
        memory_id: memory.id.clone(),
        revision: memory.revision,
        profile_id: memory.profile_id.map(|id| id.as_str().into()),
        export_profile_id: profile.as_str().into(),
        scope: memory.scope.clone(),
        scope_id: memory.scope_id.clone(),
        project_id: memory.project_id.clone(),
        workspace_id: memory.workspace_id.clone(),
        kind: memory.kind,
        source_ids: memory.source_ids.clone(),
        source_conversation_id: memory.source_conversation_id.clone(),
        source_message_id: memory.source_message_id.clone(),
        record_hash: memory_transfers::record_hash(memory),
        destination_hash,
    };
    metadata.validate()?;
    Ok(metadata)
}

pub(crate) fn outbound_eligible(conn: &rusqlite::Connection, record: &Record) -> AppResult<bool> {
    if record.deleted {
        return Ok(true);
    }
    let Some(metadata) = &record.memory else {
        return Ok(!conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM memory_vector_bindings WHERE vector_id=?1)",
            [&record.id],
            |row| row.get::<_, bool>(0),
        )?);
    };
    let profile: agent_profiles::AgentProfileId =
        match serde_json::from_value(serde_json::Value::String(metadata.export_profile_id.clone())) {
            Ok(profile) => profile,
            Err(_) => return Ok(false),
        };
    if !memory_transfers::authorized(conn, profile, &metadata.memory_id, metadata.revision, TransferKind::Sync)? {
        return Ok(false);
    }
    let bound=conn.query_row("SELECT EXISTS(SELECT 1 FROM memory_vector_bindings WHERE vector_id=?1 AND memory_id=?2 AND memory_revision=?3)",rusqlite::params![record.id,metadata.memory_id,metadata.revision],|row|row.get::<_,bool>(0))?;
    if !bound {
        return Ok(false);
    }
    let memory = context::memory_by_id(conn, &metadata.memory_id)?;
    Ok(record.text == memory.body
        && record.source == format!("helios-memory:{}:{}", memory.id, memory.revision)
        && metadata == &export_metadata(conn, &memory, profile)?)
}

pub(crate) fn enqueue_existing_exports(
    tx: &rusqlite::Transaction<'_>,
    memory: &context::Memory,
    profile: agent_profiles::AgentProfileId,
) -> AppResult<()> {
    let mut statement=tx.prepare("SELECT v.payload FROM memory_vector_bindings b JOIN vector_records v ON v.id=b.vector_id WHERE b.memory_id=?1 AND b.memory_revision=?2 AND json_extract(v.payload,'$.deleted')=0")?;
    let payloads = statement
        .query_map(rusqlite::params![memory.id, memory.revision], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for payload in payloads {
        enqueue_reviewed_export(tx, &serde_json::from_str(&payload)?, memory, profile)?;
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{
        agent::providers::ProviderId,
        security::secrets::MemoryStore,
        storage::{agent_profiles::AgentProfileId, conversations},
    };

    struct Embeddings {
        calls: Arc<Mutex<Vec<String>>>,
        edit_during_embed: Option<Db>,
    }
    #[async_trait::async_trait]
    impl EmbeddingProvider for Embeddings {
        async fn embed(&self, text: &str, _: &VectorConfig) -> AppResult<Vec<f32>> {
            self.calls.lock().unwrap().push(text.into());
            if let Some(db) = &self.edit_during_embed {
                if text == "Personal herb preference" {
                    db.with(|conn| context::review_memory(conn, "p", "edited", Some("Changed herb"), 1))?;
                }
            }
            Ok(vec![0.6, 0.8])
        }
    }
    pub(crate) async fn fixture(
        local: bool,
        edit: bool,
    ) -> (tempfile::TempDir, Db, VectorStore, Arc<Mutex<Vec<String>>>) {
        let directory = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        db.with(|conn| {
            conversations::create(conn,"personal",None,None,None)?;
            conversations::create_for_profile(conn,"coding",None,None,None,AgentProfileId::Coding)?;
            conn.execute("INSERT INTO memories(id,scope,body,status,profile_id,updated_at) VALUES ('p','profile','Personal herb preference','approved','personal',1),('c','profile','Coding preference','approved','coding',1),('unapproved','profile','Never embed proposal','proposed','personal',1)",[])?;
            if local { crate::storage::kv::set(conn,"providerEndpoints",&serde_json::json!({"openai":"http://127.0.0.1:9911/v1"}))?; }
            Ok(())
        }).unwrap();
        let config = VectorConfig {
            dimension: 2,
            distance: Distance::Cosine,
            embedding: Some(EmbeddingConfig { provider: ProviderId::OpenAi, model: "configured-embedding".into() }),
            remote: None,
        };
        db.with(|conn| {
            let tx = conn.transaction()?;
            outbox::configure(&tx, &config)?;
            tx.commit()?;
            Ok(())
        })
        .unwrap();
        let calls = Arc::new(Mutex::new(vec![]));
        let mut store =
            VectorStore::new(db.clone(), directory.path().join("vectors"), Arc::new(MemoryStore::default()));
        store.embeddings = Arc::new(Embeddings { calls: calls.clone(), edit_during_embed: edit.then(|| db.clone()) });
        (directory, db, store, calls)
    }

    pub(crate) async fn queued_memory() -> (tempfile::TempDir, Db, VectorStore, Record) {
        let (directory, db, store, _calls) = fixture(true, false).await;
        store.relevant_memories("personal", "herb", &CancellationToken::new()).await.unwrap();
        let mut config = store.config().await.unwrap();
        config.remote = Some(RemoteConfig {
            endpoint: "https://example.cloud.qdrant.io:6334".into(),
            collection: "embeddings".into(),
        });
        db.with(|conn| {
            let tx = conn.transaction()?;
            outbox::configure(&tx, &config)?;
            tx.commit()?;
            let reviewed = memory_transfers::preview(conn, "personal", TransferKind::Sync, true)?;
            memory_transfers::apply(conn, "personal", TransferKind::Sync, true, &reviewed.review_hash)?;
            Ok(())
        })
        .unwrap();
        let record = db.with(|conn| Ok(outbox::head(conn)?.unwrap().record)).unwrap();
        (directory, db, store, record)
    }

    #[tokio::test]
    async fn sync_export_is_exact_reviewed_metadata_and_forgetting_erases_text_and_embedding() {
        let (_directory, db, _store, record) = queued_memory().await;
        db.with(|conn| {
            assert!(outbound_eligible(conn, &record)?);
            let mut altered = record.clone();
            altered.memory.as_mut().unwrap().source_ids.push("unreviewed-private-data".into());
            assert!(!outbound_eligible(conn, &altered)?);
            conn.execute("UPDATE memory_vector_bindings SET ever_uploaded=1 WHERE vector_id=?1", [&record.id])?;
            context::review_memory(conn, "p", "deleted", None, 1)?;
            let deleted = outbox::head(conn)?.unwrap().record;
            assert!(deleted.deleted && deleted.text.is_empty());
            assert_eq!(deleted.vector, vec![1., 0.]);
            assert_ne!(deleted.vector, record.vector, "a tombstone cannot retain the forgotten embedding");
            assert!(!serde_json::to_string(&deleted)?.contains("Personal herb preference"));
            assert!(outbound_eligible(conn, &deleted)?, "deletion remains allowed after consent/revision revocation");
            Ok(())
        })
        .unwrap();
    }

    #[tokio::test]
    async fn category_edit_revokes_retrieval_vectors_and_transfers_without_expanding_scope() {
        let (_directory, db, _store, record) = queued_memory().await;
        db.with(|conn| {
            assert!(context::set_memory_kind(conn, "coding", "p", context::MemoryKind::Workflow, 1).is_err());
            assert!(context::set_memory_kind(conn, "personal", "p", context::MemoryKind::SharedPreference, 1).is_err());
            context::set_memory_kind(conn, "personal", "p", context::MemoryKind::Workflow, 1)?;
            let memory = context::memory_by_id(conn, "p")?;
            assert_eq!(memory.revision, 2);
            assert_eq!(memory.status, "edited");
            assert_eq!(memory.kind, context::MemoryKind::Workflow);
            assert_eq!(memory.profile_id, Some(AgentProfileId::Personal));
            assert!(!memory.sync_eligible && !memory.remote_embedding_eligible);
            assert!(context::assemble(conn, "personal", "herb")?.memory_ids.is_empty());
            assert!(!outbound_eligible(conn, &record)?);
            assert_eq!(
                conn.query_row("SELECT count(*) FROM memory_transfer_grants", [], |row| row.get::<_, i64>(0))?,
                0
            );
            assert!(context::set_memory_kind(conn, "personal", "p", context::MemoryKind::Fact, 1).is_err());
            Ok(())
        })
        .unwrap();
    }

    #[tokio::test]
    async fn configured_local_embeddings_index_only_current_approved_scope_and_never_queue_memory_uploads() {
        let (_directory, db, store, calls) = fixture(true, false).await;
        let memories = store.relevant_memories("personal", "herb", &CancellationToken::new()).await.unwrap();
        assert_eq!(memories.iter().map(|memory| memory.id.as_str()).collect::<Vec<_>>(), vec!["p"]);
        assert_eq!(*calls.lock().unwrap(), vec!["Personal herb preference", "herb"]);
        let again = store.relevant_memories("personal", "herb again", &CancellationToken::new()).await.unwrap();
        assert_eq!(again[0].revision, 1);
        assert_eq!(calls.lock().unwrap().len(), 3, "an unchanged approved revision reuses its vector");
        db.with(|conn| {
            assert_eq!(conn.query_row("SELECT count(*) FROM vector_outbox", [], |row| row.get::<_, i64>(0))?, 0);
            assert!(memory_vectors::candidates(conn, "coding")?.is_empty());
            Ok(())
        })
        .unwrap();
        assert!(store
            .relevant_memories("temporary-closed", "secret", &CancellationToken::new())
            .await
            .unwrap()
            .is_empty());
        let token = CancellationToken::new();
        token.cancel();
        assert!(store.relevant_memories("personal", "cancelled", &token).await.unwrap().is_empty());
        assert_eq!(calls.lock().unwrap().len(), 3, "temporary and cancelled operations make no embedding calls");
    }

    #[tokio::test]
    async fn remote_memory_embeddings_require_separate_profile_and_record_eligibility() {
        let (_directory, db, store, calls) = fixture(false, false).await;
        assert!(store.relevant_memories("personal", "herb", &CancellationToken::new()).await.unwrap().is_empty());
        assert!(calls.lock().unwrap().is_empty());
        db.with(|conn| {
            conn.execute(
                "UPDATE agent_profiles SET remote_embeddings_enabled=1,revision=revision+1 WHERE id='personal'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(store.relevant_memories("personal", "herb", &CancellationToken::new()).await.unwrap().is_empty());
        assert!(calls.lock().unwrap().is_empty(), "profile permission alone cannot upload a memory");
        db.with(|conn| {
            conn.execute("UPDATE memories SET remote_embedding_eligible=1,revision=revision+1 WHERE id='p'", [])?;
            Ok(())
        })
        .unwrap();
        assert!(store.relevant_memories("personal", "herb", &CancellationToken::new()).await.unwrap().is_empty());
        assert!(calls.lock().unwrap().is_empty(), "raw flags cannot substitute for a reviewed destination-bound grant");
        db.with(|conn| {
            let reviewed = memory_transfers::preview(conn, "personal", TransferKind::Embedding, true)?;
            memory_transfers::apply(conn, "personal", TransferKind::Embedding, true, &reviewed.review_hash)?;
            Ok(())
        })
        .unwrap();
        let memories = store.relevant_memories("personal", "herb", &CancellationToken::new()).await.unwrap();
        assert_eq!(memories[0].revision, 2);
        assert_eq!(*calls.lock().unwrap(), vec!["Personal herb preference", "herb"]);
        assert_eq!(
            store.status().await.unwrap().pending,
            0,
            "embedding consent does not enable Qdrant synchronization"
        );
    }

    #[tokio::test]
    async fn a_memory_edited_while_its_embedding_is_in_flight_never_enters_the_index_or_prompt() {
        let (_directory, db, store, calls) = fixture(true, true).await;
        assert!(store.relevant_memories("personal", "herb", &CancellationToken::new()).await.unwrap().is_empty());
        assert_eq!(*calls.lock().unwrap(), vec!["Personal herb preference"]);
        db.with(|conn| {
            assert_eq!(conn.query_row("SELECT count(*) FROM vector_records", [], |row| row.get::<_, i64>(0))?, 0);
            assert_eq!(
                conn.query_row("SELECT count(*) FROM memory_vector_bindings", [], |row| row.get::<_, i64>(0))?,
                0
            );
            assert_eq!(conn.query_row("SELECT count(*) FROM vector_outbox", [], |row| row.get::<_, i64>(0))?, 0);
            Ok(())
        })
        .unwrap();
    }
}
