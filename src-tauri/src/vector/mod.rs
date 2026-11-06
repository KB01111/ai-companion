//! Offline-first vectors: SQLite durability, LanceDB search and optional Qdrant Cloud sync.
pub mod embed;
pub mod local;
mod outbox;
pub mod remote;
pub mod sync;
#[cfg(test)]
mod tests;
pub mod types;

use crate::{
    error::{AppError, AppResult},
    security::secrets::SecretStore,
    storage::{now_ms, Db},
};
use embed::{EmbeddingProvider, ProviderEmbeddings};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use tokio::sync::{Mutex as AsyncMutex, OnceCell};
use tokio_util::sync::CancellationToken;
use types::*;

struct Session {
    config: VectorConfig,
    local: local::LocalStore,
}

pub struct VectorStore {
    db: Db,
    root: PathBuf,
    secrets: Arc<dyn SecretStore>,
    embeddings: Arc<dyn EmbeddingProvider>,
    session: OnceCell<Session>,
    /// Serialize canonical mutations and projection replay; never held during cloud I/O.
    writes: AsyncMutex<()>,
    cancel: CancellationToken,
    worker: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    credential_revision: AtomicU64,
}

impl VectorStore {
    pub fn new(db: Db, root: PathBuf, secrets: Arc<dyn SecretStore>) -> Self {
        Self {
            embeddings: Arc::new(ProviderEmbeddings { db: db.clone(), secrets: secrets.clone() }),
            db,
            root,
            secrets,
            session: OnceCell::new(),
            writes: AsyncMutex::new(()),
            cancel: CancellationToken::new(),
            worker: Mutex::new(None),
            credential_revision: AtomicU64::new(0),
        }
    }

    async fn config(&self) -> AppResult<VectorConfig> {
        self.db.call(|c| outbox::config(c)).await?.ok_or_else(|| {
            AppError::NotConfigured("set up saved notes in Settings > Data or supply a vector configuration".into())
        })
    }

    /// Caller holds writes. Replay dirty records; rebuild only after restore or cache loss.
    async fn session(&self) -> AppResult<&Session> {
        self.session
            .get_or_try_init(|| async {
                let config = self.config().await?;
                config.validate()?;
                let store_id = self
                    .db
                    .call(|c| {
                        let tx = c.transaction()?;
                        let id = match outbox::state(&tx, "store_id")? {
                            Some(id) => canonical_id(&id)?,
                            None => {
                                let id = uuid::Uuid::new_v4().to_string();
                                outbox::set_state(&tx, "store_id", &id)?;
                                id
                            }
                        };
                        tx.commit()?;
                        Ok(id)
                    })
                    .await?;
                let path = self.root.join(store_id);
                // Persist the rebuild intent before creating a missing cache. Process death
                // between table creation and replay must not leave an apparently current cache.
                let missing = !path.join("embeddings.lance").exists();
                let rebuild = self
                    .db
                    .call(move |c| {
                        let rebuild = missing || outbox::state(c, "projection_rebuild")?.as_deref() == Some("1");
                        if rebuild {
                            outbox::set_state(c, "projection_rebuild", "1")?;
                        }
                        Ok(rebuild)
                    })
                    .await?;
                let local = local::LocalStore::open(&path, &config).await?;
                if rebuild {
                    self.db
                        .call(|c| {
                            c.execute("UPDATE vector_records SET dirty=1", [])?;
                            Ok(())
                        })
                        .await?;
                    local.clear_projection().await?;
                }
                let session = Session { config, local };
                self.project(&session).await?;
                self.db
                    .call(|c| {
                        c.execute("DELETE FROM vector_sync_state WHERE key='projection_rebuild'", [])?;
                        Ok(())
                    })
                    .await?;
                Ok(session)
            })
            .await
    }

    async fn project(&self, session: &Session) -> AppResult<()> {
        loop {
            let records = self.db.call(|c| outbox::dirty(c)).await?;
            if records.is_empty() {
                return Ok(());
            }
            for record in &records {
                record.validate(&session.config)?;
            }
            session.local.apply(&records).await?;
            self.db
                .call(move |c| {
                    let tx = c.transaction()?;
                    outbox::mark_projected(&tx, &records)?;
                    tx.commit()?;
                    Ok(())
                })
                .await?;
        }
    }

    pub async fn upsert(&self, request: UpsertRequest) -> AppResult<WriteResult> {
        let id = canonical_id(&request.id)?;
        let config_omitted = request.config.is_none();
        let mut config = match request.config {
            Some(config) => {
                config.validate()?;
                config
            }
            None => self.config().await?,
        };
        let vector = match request.vector {
            Some(vector) => {
                config.validate_vector(&vector)?;
                vector
            }
            None => self.embeddings.embed(&request.text, &config).await?,
        };
        let now = now_ms();
        let mut record = Record {
            id: id.clone(),
            vector,
            text: request.text,
            source: request.source,
            updated_at_ms: request.updated_at_ms.unwrap_or(now),
            deleted: false,
        };
        record.validate(&config)?;
        let _guard = self.writes.lock().await;
        let existing = self.db.call(|c| outbox::config(c)).await?;
        if let Some(existing) = existing {
            if config_omitted {
                // Cloud may have been attached while this request awaited an embedding.
                // Dimension/model cannot change, so the already validated vector is reusable.
                config = existing;
            } else {
                existing.validate_change(&config)?;
            }
        }
        let resume = request.remote_api_key.is_some();
        if let Some(key) = request.remote_api_key {
            if config.remote.is_none() {
                return Err(AppError::InvalidInput("a Qdrant key requires a remote configuration".into()));
            }
            remote::save_key(self.secrets.clone(), key).await?;
            self.credential_revision.fetch_add(1, Ordering::SeqCst);
        }
        let (applied, updated) = self
            .db
            .call(move |c| {
                let tx = c.transaction()?;
                outbox::configure(&tx,&config)?;
                if resume {
                    tx.execute("DELETE FROM vector_sync_state WHERE key IN ('next_retry_ms','last_error','failures','remote_paused')",[])?;
                }
                if request.updated_at_ms.is_none() {
                    if let Some(previous) = outbox::get(&tx, &record.id)? {
                        record.updated_at_ms = record.updated_at_ms.max(previous.updated_at_ms.saturating_add(1));
                    }
                }
                if record.updated_at_ms > 9_007_199_254_740_990 {
                    return Err(AppError::InvalidInput("invalid vector timestamp".into()));
                }
                let applied = outbox::put(&tx, &record, true, now)?;
                let updated = outbox::get(&tx, &record.id)?.map(|r| r.updated_at_ms).unwrap_or(record.updated_at_ms);
                tx.commit()?;
                Ok((applied, updated))
            })
            .await?;
        let session = self.session().await?;
        self.project(session).await?;
        Ok(WriteResult { id, updated_at_ms: updated, applied })
    }

    /// Explicit setup/attachment, without inserting a synthetic document or embedding text.
    pub async fn configure(&self, request: ConfigureRequest) -> AppResult<SyncStatus> {
        request.config.validate()?;
        let _guard = self.writes.lock().await;
        if let Some(existing) = self.db.call(|c| outbox::config(c)).await? {
            existing.validate_change(&request.config)?;
        }
        let resume = request.remote_api_key.is_some();
        if let Some(key) = request.remote_api_key {
            if request.config.remote.is_none() {
                return Err(AppError::InvalidInput("a Qdrant key requires a remote configuration".into()));
            }
            remote::save_key(self.secrets.clone(), key).await?;
            self.credential_revision.fetch_add(1, Ordering::SeqCst);
        }
        self.db.call(move |c| {
            let tx = c.transaction()?;
            outbox::configure(&tx, &request.config)?;
            if resume {
                tx.execute("DELETE FROM vector_sync_state WHERE key IN ('next_retry_ms','last_error','failures','remote_paused')", [])?;
            }
            tx.commit()?;
            Ok(())
        }).await?;
        self.status().await
    }

    pub async fn delete(&self, request: DeleteRequest) -> AppResult<WriteResult> {
        let id = canonical_id(&request.id)?;
        let _guard = self.writes.lock().await;
        let session = self.session().await?;
        let copy = id.clone();
        let dimension = session.config.dimension;
        let (applied, updated) = self
            .db
            .call(move |c| {
                let tx = c.transaction()?;
                // Even deletion of an unknown UUID creates a tombstone for remote peers.
                let previous = outbox::get(&tx, &copy)?;
                let updated = request.updated_at_ms.unwrap_or_else(|| {
                    now_ms().max(previous.as_ref().map(|r| r.updated_at_ms.saturating_add(1)).unwrap_or(0))
                });
                if !(0..=9_007_199_254_740_990).contains(&updated) {
                    return Err(AppError::InvalidInput("invalid vector timestamp".into()));
                }
                let mut vector = vec![0.; dimension as usize];
                vector[0] = 1.;
                let record = Record {
                    id: copy,
                    vector,
                    text: String::new(),
                    source: String::new(),
                    updated_at_ms: updated,
                    deleted: true,
                };
                let applied = outbox::put(&tx, &record, true, now_ms())?;
                let updated = outbox::get(&tx, &record.id)?.map(|r| r.updated_at_ms).unwrap_or(updated);
                tx.commit()?;
                Ok((applied, updated))
            })
            .await?;
        self.project(session).await?;
        Ok(WriteResult { id, updated_at_ms: updated, applied })
    }

    pub async fn search(&self, request: SearchRequest) -> AppResult<Vec<SearchHit>> {
        if !(1..=100).contains(&request.limit) || request.text.is_some() == request.vector.is_some() {
            return Err(AppError::InvalidInput(
                "search requires exactly one of text/vector and a limit between 1 and 100".into(),
            ));
        }
        let config = self.config().await?;
        let vector = match request.vector {
            Some(vector) => {
                config.validate_vector(&vector)?;
                vector
            }
            None => self.embeddings.embed(request.text.as_deref().unwrap_or_default(), &config).await?,
        };
        let _guard = self.writes.lock().await;
        let session = self.session().await?;
        self.project(session).await?;
        session.local.search(&vector, request.limit).await
    }

    pub async fn status(&self) -> AppResult<SyncStatus> {
        self.db
            .call(|c| {
                let config = outbox::config(c)?;
                let pending = c.query_row("SELECT count(*) FROM vector_outbox", [], |r| r.get(0))?;
                let attempts = outbox::head(c)?.map(|p| p.attempts).unwrap_or(0);
                Ok(SyncStatus {
                    config: config.clone(),
                    configured: config.is_some(),
                    remote_enabled: config.as_ref().is_some_and(|c| c.remote.is_some())
                        && outbox::state(c, "remote_paused")?.as_deref() != Some("1"),
                    pending,
                    attempts,
                    next_retry_ms: outbox::state(c, "next_retry_ms")?.and_then(|v| v.parse().ok()),
                    last_scroll_ms: outbox::state(c, "last_scroll_ms")?.and_then(|v| v.parse().ok()),
                    last_error: outbox::state(c, "last_error")?,
                })
            })
            .await
    }

    pub fn start(self: &Arc<Self>) {
        let this = self.clone();
        let task = tauri::async_runtime::spawn(async move {
            let mut remote = None;
            let mut ticks = tokio::time::interval(std::time::Duration::from_secs(2));
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _=this.cancel.cancelled()=>break,
                    _=ticks.tick()=>{
                        tokio::select! {
                            _=this.cancel.cancelled()=>break,
                            _=this.tick(&mut remote)=>{},
                        }
                    }
                }
            }
        });
        *self.worker.lock().expect("worker lock") = Some(task);
    }

    async fn tick(&self, cached: &mut Option<(RemoteConfig, u64, remote::RemoteStore)>) {
        let Ok(config) = self.config().await else {
            return;
        };
        // Recovery/projection keeps working even while the network or credential vault is down.
        {
            let _guard = self.writes.lock().await;
            if let Ok(session) = self.session().await {
                let _ = self.project(session).await;
            }
        }
        let Some(remote) = &config.remote else {
            return;
        };
        let now = now_ms();
        let Ok(status) = self.status().await else {
            return;
        };
        if !status.remote_enabled {
            return;
        }
        if status.next_retry_ms.is_some_and(|at| at > now) {
            return;
        }
        let revision = self.credential_revision.load(Ordering::SeqCst);
        if cached.as_ref().is_none_or(|(previous, key, _)| previous != remote || *key != revision) {
            match remote::RemoteStore::connect(remote, self.secrets.clone()).await {
                Ok(client) => *cached = Some((remote.clone(), revision, client)),
                Err(_) => {
                    let _ = sync::failure(&self.db, now_ms(), "Qdrant credentials or connection are unavailable").await;
                    return;
                }
            }
        }
        if let Some((_, _, client)) = cached.as_ref() {
            if sync::cycle(&self.db, client, &config, now_ms()).await.is_err() {
                *cached = None;
            }
        }
    }

    pub async fn shutdown(&self) {
        self.cancel.cancel();
        let task = self.worker.lock().ok().and_then(|mut t| t.take());
        if let Some(task) = task {
            let _ = task.await;
        }
    }
}
