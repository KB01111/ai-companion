use super::*;
use crate::security::secrets::MemoryStore;

fn config() -> VectorConfig {
    VectorConfig { dimension: 2, distance: Distance::Cosine, embedding: None, remote: None }
}
fn request() -> UpsertRequest {
    UpsertRequest {
        id: uuid::Uuid::new_v4().to_string(),
        text: "owned text".into(),
        source: "fixture".into(),
        vector: Some(vec![1., 0.]),
        updated_at_ms: Some(100),
        config: Some(config()),
        remote_api_key: None,
    }
}
fn search() -> SearchRequest {
    SearchRequest { text: None, vector: Some(vec![1., 0.]), limit: 10 }
}

#[tokio::test]
async fn setup_does_not_create_a_document_and_restart_reuses_a_clean_projection() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    let store = VectorStore::new(db.clone(), dir.path().join("vectors"), secrets.clone());
    let status = store.configure(ConfigureRequest { config: config(), remote_api_key: None }).await.unwrap();
    assert!(status.configured);
    assert_eq!(status.pending, 0);
    assert!(store.search(search()).await.unwrap().is_empty());
    store.upsert(request()).await.unwrap();
    let before = store.session.get().unwrap().local.version().await.unwrap();
    drop(store);
    let reopened = VectorStore::new(db.clone(), dir.path().join("vectors"), secrets.clone());
    assert_eq!(reopened.search(search()).await.unwrap().len(), 1);
    assert_eq!(reopened.session.get().unwrap().local.version().await.unwrap(), before);
    drop(reopened);
    // A missing cache must recover even though canonical rows were previously marked clean.
    std::fs::remove_dir_all(dir.path().join("vectors")).unwrap();
    let recovered = VectorStore::new(db, dir.path().join("vectors"), secrets);
    assert_eq!(recovered.search(search()).await.unwrap().len(), 1);
}

#[tokio::test]
async fn local_writes_replay_after_restart_and_stale_upserts_cannot_resurrect_deletes() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("app.db")).unwrap();
    let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
    let store = VectorStore::new(db.clone(), dir.path().join("vectors"), secrets.clone());
    let req = request();
    let id = req.id.clone();
    assert!(store.upsert(req.clone()).await.unwrap().applied);
    assert_eq!(store.search(search()).await.unwrap()[0].text, "owned text");
    assert!(store.delete(DeleteRequest { id: id.clone(), updated_at_ms: Some(200) }).await.unwrap().applied);
    assert!(!store.upsert(req).await.unwrap().applied);
    assert!(store.search(search()).await.unwrap().is_empty());
    // Simulate a committed write before its LanceDB projection (process death window).
    db.call(move |c| {
        let mut r = outbox::get(c, &id)?.unwrap();
        r.deleted = false;
        r.text = "recovered".into();
        r.updated_at_ms = 300;
        let tx = c.transaction()?;
        outbox::put(&tx, &r, true, 300)?;
        tx.commit()?;
        Ok(())
    })
    .await
    .unwrap();
    drop(store);
    let reopened = VectorStore::new(db, dir.path().join("vectors"), secrets);
    assert_eq!(reopened.search(search()).await.unwrap()[0].text, "recovered");
    assert_eq!(reopened.status().await.unwrap().pending, 1);
}

#[tokio::test]
async fn restored_sqlite_rebuild_removes_records_only_present_in_the_lance_cache() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    let store = VectorStore::new(db.clone(), dir.path().join("vectors"), secrets.clone());
    store.upsert(request()).await.unwrap();
    assert_eq!(store.search(search()).await.unwrap().len(), 1);
    drop(store);
    db.call(|c| {
        c.execute("DELETE FROM vector_records", [])?;
        outbox::set_state(c, "projection_rebuild", "1")?;
        Ok(())
    })
    .await
    .unwrap();
    let restored = VectorStore::new(db, dir.path().join("vectors"), secrets);
    assert!(restored.search(search()).await.unwrap().is_empty());
}

#[tokio::test]
async fn qdrant_key_lives_only_in_secret_store_and_configuration_cannot_drift() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    let store = VectorStore::new(db.clone(), dir.path().join("vectors"), secrets.clone());
    let mut req = request();
    let mut config = config();
    config.remote =
        Some(RemoteConfig { endpoint: "https://example.cloud.qdrant.io:6334".into(), collection: "owned".into() });
    req.config = Some(config);
    req.remote_api_key = Some("opaque-secret-value-123".into());
    store.upsert(req).await.unwrap();
    assert_eq!(secrets.get(remote::KEY_ACCOUNT).unwrap().as_deref(), Some("opaque-secret-value-123"));
    db.call(|c| {
        for sql in [
            "SELECT value FROM vector_sync_state",
            "SELECT payload FROM vector_outbox",
            "SELECT payload FROM vector_records",
        ] {
            let mut stmt = c.prepare(sql)?;
            for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
                assert!(!row?.contains("opaque-secret-value-123"));
            }
        }
        Ok(())
    })
    .await
    .unwrap();
    let mut changed = request();
    changed.config.as_mut().unwrap().dimension = 3;
    assert!(store.upsert(changed).await.is_err());
}

#[test]
fn invalid_dimensions_vectors_and_uuid_inputs_are_rejected() {
    let c = config();
    for vector in [
        vec![],
        vec![1.],
        vec![0., 0.],
        vec![f32::NAN, 1.],
        vec![f32::INFINITY, 1.],
        vec![f32::MAX, 1.],
        vec![f32::MIN_POSITIVE, 0.],
    ] {
        assert!(c.validate_vector(&vector).is_err());
    }
    assert!(canonical_id("'; DELETE FROM embeddings; --").is_err());
    let c = VectorConfig { dimension: 0, ..c };
    assert!(c.validate().is_err());
}

#[tokio::test]
async fn rejected_first_write_does_not_lock_configuration_or_enqueue_anything() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    let store = VectorStore::new(db.clone(), dir.path().join("vectors"), Arc::new(MemoryStore::default()));
    let mut bad = request();
    bad.vector = Some(vec![1.]);
    assert!(store.upsert(bad).await.is_err());
    assert!(!store.status().await.unwrap().configured);
    assert_eq!(store.status().await.unwrap().pending, 0);
    assert!(store.upsert(request()).await.unwrap().applied);
}

#[tokio::test]
async fn local_only_store_can_attach_cloud_later_without_losing_queued_writes() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    let store = VectorStore::new(db, dir.path().join("vectors"), Arc::new(MemoryStore::default()));
    let mut req = request();
    store.upsert(req.clone()).await.unwrap();
    assert!(!store.status().await.unwrap().remote_enabled);
    req.config.as_mut().unwrap().remote =
        Some(RemoteConfig { endpoint: "https://example.cloud.qdrant.io:6334".into(), collection: "owned".into() });
    req.remote_api_key = Some("test-cloud-secret".into());
    assert!(!store.upsert(req.clone()).await.unwrap().applied);
    let status = store.status().await.unwrap();
    assert!(status.remote_enabled);
    assert_eq!(status.pending, 1);
    assert_eq!(store.search(search()).await.unwrap().len(), 1);
    req.config.as_mut().unwrap().remote.as_mut().unwrap().collection = "another_collection".into();
    assert!(store.upsert(req).await.is_err());
}

#[tokio::test]
async fn pending_embedding_inherits_cloud_attached_while_it_was_in_flight() {
    struct PausedEmbeddings {
        entered: Arc<tokio::sync::Notify>,
        release: Arc<tokio::sync::Notify>,
    }
    #[async_trait::async_trait]
    impl EmbeddingProvider for PausedEmbeddings {
        async fn embed(&self, _text: &str, _config: &VectorConfig) -> AppResult<Vec<f32>> {
            self.entered.notify_one();
            self.release.notified().await;
            Ok(vec![1., 0.])
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let mut store =
        VectorStore::new(Db::open_in_memory().unwrap(), dir.path().join("vectors"), Arc::new(MemoryStore::default()));
    store.embeddings = Arc::new(PausedEmbeddings { entered: entered.clone(), release: release.clone() });
    let store = Arc::new(store);
    let mut seed = request();
    seed.config.as_mut().unwrap().embedding = Some(EmbeddingConfig {
        provider: crate::agent::providers::ProviderId::OpenAi,
        model: "configured-model".into(),
    });
    store.upsert(seed.clone()).await.unwrap();
    let mut pending = seed.clone();
    pending.id = uuid::Uuid::new_v4().to_string();
    pending.config = None;
    pending.vector = None;
    let task = tokio::spawn({
        let store = store.clone();
        async move { store.upsert(pending).await }
    });
    entered.notified().await;
    seed.config.as_mut().unwrap().remote =
        Some(RemoteConfig { endpoint: "https://example.cloud.qdrant.io:6334".into(), collection: "owned".into() });
    store.upsert(seed).await.unwrap();
    release.notify_one();
    assert!(task.await.unwrap().unwrap().applied);
    assert!(store.status().await.unwrap().remote_enabled);
    assert_eq!(store.status().await.unwrap().pending, 2);
}

#[tokio::test]
async fn cloud_backfill_updates_lance_search_and_tombstones_remove_results() {
    use super::remote::tests::{record, remote, schema_mock, scroll_mock, upsert_mock};
    let server = wiremock::MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    let store = VectorStore::new(db.clone(), dir.path().join("vectors"), Arc::new(MemoryStore::default()));
    let mut cloud = record(300);
    cloud.text = "remote winner".into();
    let mut req = request();
    req.id = cloud.id.clone();
    store.upsert(req).await.unwrap();
    schema_mock(&server, 2).await;
    upsert_mock(&server).await;
    scroll_mock(&server, &cloud, None).await;
    sync::cycle(&db, &remote(&server), &config(), 100_000).await.unwrap();
    assert_eq!(store.search(search()).await.unwrap()[0].text, "remote winner");
    assert_eq!(store.status().await.unwrap().pending, 0);
    server.reset().await;
    cloud.deleted = true;
    cloud.text.clear();
    cloud.updated_at_ms = 400;
    schema_mock(&server, 2).await;
    scroll_mock(&server, &cloud, None).await;
    let next_scan = store.status().await.unwrap().last_scroll_ms.unwrap() + 60_001;
    sync::cycle(&db, &remote(&server), &config(), next_scan).await.unwrap();
    assert!(store.search(search()).await.unwrap().is_empty());
    assert_eq!(store.status().await.unwrap().pending, 0);
}
