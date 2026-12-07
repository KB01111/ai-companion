//! Durable capability work shares chat admission and profile lifecycle fencing.
use super::*;
use crate::storage::models::MessagePart;
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityJob {
    pub id: String,
    pub conversation_id: Option<String>,
    pub capability: String,
    pub status: JobStatus,
    pub progress: u8,
    pub result: Option<CapabilityResult>,
    pub error: Option<String>,
    pub updated_at: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum JobStatus {
    Running,
    Completed,
    Cancelled,
    Failed,
    Interrupted,
}
#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum CapabilityResult {
    CodingPatch {
        #[serde(rename = "reviewHash")]
        review_hash: String,
        #[serde(rename = "appliedPaths")]
        applied_paths: Vec<String>,
    },
    CodingCheckout {
        #[serde(rename = "workspaceId")]
        workspace_id: String,
        #[serde(rename = "baseRevision")]
        base_revision: String,
        files: u32,
    },
    Connection {
        models: Vec<String>,
    },
    Content {
        parts: Vec<MessagePart>,
    },
    ImportedAsset {
        asset: crate::storage::models::AssetRef,
    },
    Dictation {
        text: String,
        recording: Option<crate::storage::models::AssetRef>,
    },
    Voice {
        transcript: String,
    },
    Transcription {
        #[serde(rename = "assetId")]
        asset_id: String,
        text: String,
    },
}
pub type JobObserver = Arc<dyn Fn(CapabilityJob) + Send + Sync>;

#[derive(Clone)]
pub struct JobContext {
    pub token: CancellationToken,
    runtime: AgentRuntime,
    id: String,
    work: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>>,
}
pub(super) struct JobControl {
    token: CancellationToken,
    pub(super) snapshot: CapabilityJob,
    observer: Option<JobObserver>,
    pub(super) finished: bool,
    pub(super) children: Vec<String>,
}

impl JobContext {
    /// Keep native connector cleanup owned by job admission even if its caller is cancelled.
    pub(crate) async fn owned<T: Send + 'static>(
        &self,
        task: impl std::future::Future<Output = AppResult<T>> + Send + 'static,
    ) -> AppResult<T> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let handle = tokio::spawn(async move {
            let _ = tx.send(task.await);
        });
        self.work.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(handle);
        rx.await.map_err(|_| AppError::Internal("Native connector work stopped unexpectedly.".into()))?
    }
    /// Stop and gate release linearize on the same private registry lock.
    pub(crate) fn analysis_gate(&self) -> crate::agent::tools::sandbox::GateRelease {
        let ctx = self.clone();
        Arc::new(move |path| {
            let jobs = ctx.runtime.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if ctx.token.is_cancelled() || !jobs.get(&ctx.id).is_some_and(|j| !j.finished && !j.token.is_cancelled()) {
                return Err(crate::agent::tools::ToolError::Cancelled);
            }
            std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|_| {
                crate::agent::tools::ToolError::Failed("Could not release the analysis startup gate.".into())
            })?;
            Ok(())
        })
    }
    pub(crate) fn track_device(&self, work: impl FnOnce() + Send + 'static) {
        self.work.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(tokio::task::spawn_blocking(work));
    }
    pub(crate) fn id(&self) -> &str {
        &self.id
    }
    pub(super) fn owns(&self, runtime: &AgentRuntime, owner: &str) -> bool {
        Arc::ptr_eq(&self.runtime.inner, &runtime.inner)
            && !self.token.is_cancelled()
            && runtime.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&self.id).is_some_and(
                |j| !j.finished && !j.token.is_cancelled() && j.snapshot.conversation_id.as_deref() == Some(owner),
            )
    }
    /// Registration and Stop share this lock; the token stays linked even if Stop races the
    /// subsequent run insertion. A caller cannot manufacture this backend-owned proof.
    pub(super) fn register_child(&self, runtime: &AgentRuntime, owner: &str, id: &str) -> AppResult<CancellationToken> {
        if !Arc::ptr_eq(&self.runtime.inner, &runtime.inner) {
            return Err(AppError::Security("Voice session no longer owns this conversation.".into()));
        }
        let mut jobs = runtime.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let job = jobs
            .get_mut(&self.id)
            .filter(|j| !j.finished && !j.token.is_cancelled() && j.snapshot.conversation_id.as_deref() == Some(owner))
            .ok_or_else(|| AppError::Security("Voice session no longer owns this conversation.".into()))?;
        let token = job.token.child_token();
        job.children.push(id.into());
        Ok(token)
    }
    pub(crate) async fn agent_turn(
        &self,
        request: StartRunRequest,
        sink: Arc<dyn crate::agent::events::EventSink>,
        owner: &str,
    ) -> AppResult<()> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let ctx = self.clone();
        let owner = owner.to_string();
        let handle = tokio::spawn(async move {
            let result = ctx.runtime.start_run_admitted(request, sink, &owner, Some(&ctx)).await;
            let _ = tx.send(result);
        });
        self.work.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(handle);
        rx.await.map_err(|_| AppError::Internal("Voice turn admission stopped unexpectedly.".into()))?
    }
    /// Capability executors must use this seam for blocking imports/processing. Cancelling the
    /// async request does not release lifecycle admission until the real blocking work returns.
    pub async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        let owner = self
            .runtime
            .inner
            .jobs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&self.id)
            .filter(|job| job.snapshot.capability == "python-analysis")
            .and_then(|job| job.snapshot.conversation_id.clone());
        let workspace_access =
            if let Some(owner) = owner { Some(self.runtime.workspace_access(&owner).read_owned().await) } else { None };
        if self.token.is_cancelled() {
            return Err(AppError::InvalidInput("Operation cancelled before processing.".into()));
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        let handle = tokio::task::spawn_blocking(move || {
            let _workspace_access = workspace_access;
            let _ = tx.send(work());
        });
        self.work.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(handle);
        rx.await.map_err(|_| AppError::Internal("Capability processing stopped unexpectedly.".into()))?
    }
    pub async fn progress(&self, value: u8) -> AppResult<()> {
        let _guard = self.runtime.inner.lifecycle.lock().await;
        if self.token.is_cancelled() {
            return Ok(());
        }
        let (job, observer) = {
            let mut jobs = self.runtime.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(control) = jobs.get_mut(&self.id) else {
                return Ok(());
            };
            control.snapshot.progress = value.min(99).max(control.snapshot.progress);
            control.snapshot.updated_at = crate::storage::now_ms();
            (control.snapshot.clone(), control.observer.clone())
        };
        self.runtime.job_db(job.conversation_id.as_deref())?.with(|c| save(c, &job))?;
        if let Some(observer) = observer {
            observer(job);
        }
        Ok(())
    }
}

pub fn save(conn: &rusqlite::Connection, job: &CapabilityJob) -> AppResult<()> {
    conn.execute("INSERT INTO capability_jobs(id,conversation_id,state_json,updated_at) VALUES(?1,?2,?3,?4) ON CONFLICT(id) DO UPDATE SET state_json=excluded.state_json,updated_at=excluded.updated_at", rusqlite::params![job.id,job.conversation_id,serde_json::to_string(job)?,job.updated_at])?;
    Ok(())
}

fn list(conn: &rusqlite::Connection) -> AppResult<Vec<CapabilityJob>> {
    let mut stmt = conn.prepare("SELECT id,state_json FROM capability_jobs ORDER BY updated_at DESC LIMIT 200")?;
    let raw =
        stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
    Ok(raw
        .into_iter()
        .filter_map(|(id, value)| match serde_json::from_str::<CapabilityJob>(&value) {
            Ok(job) => Some(job),
            Err(_) => {
                tracing::warn!(job=%id, "capability job record is damaged; skipped");
                None
            }
        })
        .collect())
}

pub fn mark_interrupted(conn: &rusqlite::Connection) -> AppResult<()> {
    let mut stmt = conn.prepare("SELECT id FROM capability_jobs WHERE NOT json_valid(state_json)")?;
    let damaged = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    for id in damaged {
        tracing::warn!(job=%id, "capability job record is damaged; left untouched");
    }
    // CASE guarantees json_extract never sees malformed JSON; a bare AND does not guarantee order.
    let mut stmt = conn.prepare(
        "SELECT id,state_json FROM capability_jobs WHERE CASE WHEN json_valid(state_json) THEN json_extract(state_json,'$.status') END='running'",
    )?;
    let raw =
        stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    for (id, value) in raw {
        let mut job: CapabilityJob = match serde_json::from_str(&value) {
            Ok(job) => job,
            Err(_) => {
                tracing::warn!(job=%id, "capability job record is damaged; left untouched");
                continue;
            }
        };
        job.status = JobStatus::Interrupted;
        job.error = Some("The app stopped before this operation completed. Start it again to retry.".into());
        job.updated_at = crate::storage::now_ms();
        save(conn, &job)?;
    }
    Ok(())
}

fn persist_result(conn: &mut rusqlite::Connection, job: &CapabilityJob) -> AppResult<()> {
    let tx = conn.transaction()?;
    if job.status == JobStatus::Completed {
        if let (Some(owner), Some(CapabilityResult::Transcription { asset_id, text })) =
            (&job.conversation_id, &job.result)
        {
            crate::storage::assets::get(&tx, owner, asset_id)?;
            crate::storage::assets::save_context_with_pdf_state(&tx, asset_id, text, None)?;
        }
        if let (Some(owner), Some(CapabilityResult::Content { parts })) = (&job.conversation_id, &job.result) {
            let message = StoredMessage {
                id: job.id.clone(),
                conversation_id: owner.clone(),
                parent_id: conversations::head(&tx, owner)?,
                role: MessageRole::Assistant,
                parts: parts.clone(),
                status: MessageStatus::Complete,
                stop_reason: Some("stop".into()),
                provider: None,
                model: Some(job.capability.clone()),
                usage: None,
                error: None,
                created_at: job.updated_at,
            };
            // Idempotent retry cannot reparent a successfully published result.
            if messages::insert_if_absent(&tx, &message)? {
                conversations::set_head(&tx, owner, &message.id)?;
            }
        }
    }
    save(&tx, job)?;
    tx.commit()?;
    Ok(())
}

impl AgentRuntime {
    fn job_db(&self, owner: Option<&str>) -> AppResult<Db> {
        match owner {
            Some(id) => self.inner.db.for_conversation(id),
            None => Ok(self.inner.db.clone()),
        }
    }
    /// Backend-only executor seam. IPC exposes concrete operations, never arbitrary closures/run IDs.
    pub async fn start_capability_job<F, Fut>(
        &self,
        capability: &str,
        conversation: Option<String>,
        observer: Option<JobObserver>,
        task: F,
    ) -> AppResult<String>
    where
        F: FnOnce(JobContext) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = AppResult<CapabilityResult>> + Send + 'static,
    {
        let _guard = self.inner.lifecycle.lock().await;
        if self.inner.stopping.load(Ordering::SeqCst) {
            return Err(AppError::InvalidInput("The app is preparing to restart.".into()));
        }
        if self.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len() >= 16 {
            return Err(AppError::InvalidInput("Wait for existing operations or save their results first.".into()));
        }
        if let Some(owner) = &conversation {
            self.check_profile_admission(owner)?;
            if capability.starts_with("automation")
                && self
                    .inner
                    .automation_stopping
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .contains(owner)
            {
                return Err(AppError::InvalidInput("Wait for automation to finish stopping.".into()));
            }
            if self.inner.closing_temporary.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(owner) {
                return Err(AppError::NotFound("Temporary chat has closed.".into()));
            }
            if self.is_running(owner) || self.unsaved_runs().iter().any(|r| r.message.conversation_id == *owner) {
                return Err(AppError::InvalidInput("An operation is already active in this conversation.".into()));
            }
            self.job_db(Some(owner))?.with(|c| {
                if crate::storage::context::is_library(c, owner)? {
                    return Err(AppError::Security("Project libraries cannot run capability jobs.".into()));
                }
                conversations::get(c, owner)
            })?;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let snapshot = CapabilityJob {
            id: id.clone(),
            conversation_id: conversation,
            capability: capability.into(),
            status: JobStatus::Running,
            progress: 0,
            result: None,
            error: None,
            updated_at: crate::storage::now_ms(),
        };
        self.job_db(snapshot.conversation_id.as_deref())?.with(|c| save(c, &snapshot))?;
        let token = CancellationToken::new();
        self.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(
            id.clone(),
            JobControl {
                token: token.clone(),
                snapshot: snapshot.clone(),
                observer: observer.clone(),
                finished: false,
                children: Vec::new(),
            },
        );
        if let Some(observer) = &observer {
            observer(snapshot);
        }
        let rt = self.clone();
        let job_id = id.clone();
        tokio::spawn(async move {
            let work = Arc::new(Mutex::new(Vec::new()));
            let ctx = JobContext { token: token.clone(), runtime: rt.clone(), id: job_id.clone(), work: work.clone() };
            let outcome = tokio::select! { biased; _=token.cancelled()=>None, value=task(ctx)=>Some(value) };
            // Dropping the voice future cannot detach its selected-agent turn. Keep the parent
            // reservation until canonical final-save/approval cleanup and actual device work end.
            let blocking = std::mem::take(&mut *work.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
            for handle in blocking {
                let _ = handle.await;
            }
            let children = rt
                .inner
                .jobs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&job_id)
                .map(|j| j.children.clone())
                .unwrap_or_default();
            for child in &children {
                if rt.inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains_key(child) {
                    rt.cancel_run(child);
                }
            }
            while children
                .iter()
                .any(|id| rt.inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains_key(id))
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let _guard = rt.inner.lifecycle.lock().await;
            let mut job = rt
                .inner
                .jobs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&job_id)
                .unwrap()
                .snapshot
                .clone();
            job.updated_at = crate::storage::now_ms();
            if token.is_cancelled() || rt.inner.stopping.load(Ordering::SeqCst) {
                job.status = JobStatus::Cancelled;
            } else {
                match outcome {
                    Some(Ok(result)) => {
                        job.status = JobStatus::Completed;
                        job.progress = 100;
                        job.result = Some(result);
                    }
                    Some(Err(error)) => {
                        job.status = JobStatus::Failed;
                        job.error = Some(match error {
                            AppError::InvalidInput(_)
                            | AppError::NotConfigured(_)
                            | AppError::Security(_)
                            | AppError::Provider(_) => {
                                crate::security::redact::redact(&error.to_string()).chars().take(1000).collect()
                            }
                            _ => "Operation failed. Check the selected file or service setup and try again.".into(),
                        });
                    }
                    None => job.status = JobStatus::Cancelled,
                }
            }
            let saved = rt.job_db(job.conversation_id.as_deref()).and_then(|db| db.with(|c| persist_result(c, &job)));
            if saved.is_ok() {
                rt.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&job_id);
            } else {
                job.error = Some("Result not saved. Retry saving or explicitly discard it before closing.".into());
                let mut jobs = rt.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let control = jobs.get_mut(&job_id).unwrap();
                control.snapshot = job.clone();
                control.finished = true;
            }
            if let Some(observer) = observer {
                observer(job);
            }
        });
        Ok(id)
    }
    pub fn cancel_capability_job(&self, id: &str) {
        let children =
            if let Some(job) = self.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(id) {
                job.token.cancel();
                job.children.clone()
            } else {
                Vec::new()
            };
        for child in children {
            self.cancel_run(&child);
        }
    }
    pub async fn capability_jobs(&self) -> AppResult<Vec<CapabilityJob>> {
        let mut jobs = self.inner.db.call(|c| list(c)).await?;
        for db in self.inner.db.temporary_databases() {
            jobs.extend(db.call(|c| list(c)).await?);
        }
        for control in self.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).values() {
            jobs.retain(|j| j.id != control.snapshot.id);
            jobs.push(control.snapshot.clone());
        }
        jobs.sort_by_key(|j| std::cmp::Reverse(j.updated_at));
        Ok(jobs)
    }
    pub(super) fn has_capability(&self, owner: &str) -> bool {
        self.inner
            .jobs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .any(|c| c.snapshot.conversation_id.as_deref() == Some(owner))
    }
    pub(super) fn unsaved_capabilities(&self) -> bool {
        self.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).values().any(|c| c.finished)
    }
    pub(super) async fn quiesce_capabilities(&self) -> AppResult<()> {
        for control in self.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).values() {
            control.token.cancel();
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if self.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).values().all(|c| c.finished) {
                break;
            }
            if Instant::now() >= deadline {
                return Err(AppError::InvalidInput("Operations are still stopping. Try again shortly.".into()));
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if self.unsaved_capabilities() {
            return Err(AppError::InvalidInput("Save or discard the pending capability result first.".into()));
        }
        self.inner.mcp.drain(None, None).await?;
        self.inner.automation.drain(None).await;
        Ok(())
    }
    pub async fn resolve_capability_save(&self, id: &str, discard: bool) -> AppResult<()> {
        let _guard = self.inner.lifecycle.lock().await;
        let mut job = {
            let jobs = self.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let control = jobs
                .get(id)
                .filter(|c| c.finished)
                .ok_or_else(|| AppError::NotFound("No unsaved capability result.".into()))?;
            control.snapshot.clone()
        };
        job.error = None;
        if discard {
            job.result = None;
            job.status = JobStatus::Cancelled;
        }
        self.job_db(job.conversation_id.as_deref())?.with(|c| persist_result(c, &job))?;
        let control = self.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(id).unwrap();
        if let Some(observer) = control.observer {
            observer(job);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn temporary_close_cancels_each_capability_kind_seals_admission_and_preserves_other_owner() {
        let rt = runtime();
        let other = rt
            .start_capability_job("research", Some("c".into()), None, |_| {
                std::future::pending::<AppResult<CapabilityResult>>()
            })
            .await
            .unwrap();
        for capability in ["attachment-import", "image", "web-research", "python-analysis"] {
            let owner = rt.create_temporary_conversation("main".into(), None, None).await.unwrap().id;
            let (entered, ready) = tokio::sync::oneshot::channel();
            let (release, wait) = std::sync::mpsc::channel();
            rt.start_capability_job(capability, Some(owner.clone()), None, move |ctx| async move {
                let token = ctx.token.clone();
                ctx.blocking(move || {
                    let _ = entered.send(token);
                    let _ = wait.recv();
                    Ok(())
                })
                .await?;
                Ok(CapabilityResult::Connection { models: vec![] })
            })
            .await
            .unwrap();
            let token = ready.await.unwrap();
            let closing = rt.clone();
            let close = tokio::spawn(async move { closing.close_temporary_chats(Some("main")).await });
            tokio::time::timeout(Duration::from_secs(2), token.cancelled()).await.unwrap();
            assert!(!close.is_finished(), "actual blocking work must drain before purge");
            assert!(rt
                .start_capability_job("late-image", Some(owner.clone()), None, |_| async {
                    Ok(CapabilityResult::Connection { models: vec![] })
                })
                .await
                .is_err());
            assert!(rt.is_running("c"), "another conversation's capability must remain active");
            release.send(()).unwrap();
            close.await.unwrap().unwrap();
            assert!(rt.inner.db.for_conversation(&owner).is_err());
            assert!(!rt.capability_jobs().await.unwrap().iter().any(|j| j.conversation_id.as_deref() == Some(&owner)));
        }
        rt.cancel_capability_job(&other);
        tokio::time::timeout(Duration::from_secs(2), async {
            while rt.is_running("c") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }
    #[tokio::test]
    async fn artifact_failed_final_save_retains_bytes_without_publishing_then_retries_once() {
        use crate::storage::{artifacts, assets, models::ArtifactVersion};
        let rt = runtime();
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().to_path_buf();
        let db = rt.inner.db.clone();
        db.with(|c|{let asset=assets::import(c,&profile,"c","report.md",&b"original"[..])?;artifacts::record(c,"c",&ArtifactVersion{id:"doc".into(),version:1,title:"Report".into(),asset})?;c.execute_batch("CREATE TRIGGER fail_artifact_save BEFORE INSERT ON messages BEGIN SELECT RAISE(FAIL,'fixture save failure'); END;")?;Ok(())}).unwrap();
        let work_db = db.clone();
        let id = rt
            .start_capability_job("artifact-edit", Some("c".into()), None, move |ctx| async move {
                let token = ctx.token.clone();
                let artifact = ctx
                    .blocking(move || {
                        artifacts::revise(
                            &work_db,
                            &profile,
                            "c",
                            "doc",
                            1,
                            artifacts::Revision::Text("changed".into()),
                            &token,
                        )
                    })
                    .await?;
                Ok(CapabilityResult::Content { parts: vec![MessagePart::Artifact { artifact }] })
            })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while !rt.unsaved_capabilities() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        db.with(|c| {
            assert_eq!(artifacts::get(c, "c", "doc", None)?.version, 1);
            c.execute_batch("DROP TRIGGER fail_artifact_save")?;
            Ok(())
        })
        .unwrap();
        rt.resolve_capability_save(&id, false).await.unwrap();
        db.with(|c| {
            assert_eq!(artifacts::get(c, "c", "doc", None)?.version, 2);
            assert_eq!(artifacts::versions(c, "c", "doc", None)?.len(), 2);
            assert_eq!(messages::list_for_conversation(c, "c")?.len(), 1);
            Ok(())
        })
        .unwrap();
        assert!(rt.resolve_capability_save(&id, false).await.is_err());
    }
    #[tokio::test]
    async fn analysis_stop_after_output_staging_does_not_publish_a_version() {
        use crate::storage::{artifacts, assets, models::ArtifactVersion};
        let rt = runtime();
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().to_path_buf();
        let db = rt.inner.db.clone();
        db.with(|c| {
            let asset = assets::import(c, &profile, "c", "report.md", &b"original"[..])?;
            artifacts::record(c, "c", &ArtifactVersion { id: "doc".into(), version: 1, title: "Report".into(), asset })
        })
        .unwrap();
        let (staged_tx, staged_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let work_db = db.clone();
        let id = rt
            .start_capability_job("python-analysis", Some("c".into()), None, move |ctx| async move {
                let token = ctx.token.clone();
                let artifact = ctx
                    .blocking(move || {
                        let artifact = artifacts::revise(
                            &work_db,
                            &profile,
                            "c",
                            "doc",
                            1,
                            artifacts::Revision::Text("changed".into()),
                            &token,
                        )?;
                        let _ = staged_tx.send(());
                        release_rx.recv().unwrap();
                        Ok(artifact)
                    })
                    .await?;
                Ok(CapabilityResult::Content { parts: vec![MessagePart::Artifact { artifact }] })
            })
            .await
            .unwrap();
        staged_rx.await.unwrap();
        rt.cancel_capability_job(&id);
        release_tx.send(()).unwrap();
        rt.prepare_data_change().await.unwrap();
        db.with(|c| {
            assert_eq!(
                artifacts::get(c, "c", "doc", None)?.version,
                1,
                "cancelled staged output must not become a published version"
            );
            Ok(())
        })
        .unwrap();
    }
    #[tokio::test]
    async fn analysis_workspace_revocation_cancels_and_waits_for_real_blocking_work() {
        let rt = runtime();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let id = rt
            .start_capability_job("python-analysis", Some("c".into()), None, move |ctx| async move {
                ctx.blocking(move || {
                    let _ = started_tx.send(());
                    release_rx.recv().unwrap();
                    Ok(())
                })
                .await?;
                Ok(CapabilityResult::Content { parts: vec![] })
            })
            .await
            .unwrap();
        started_rx.await.unwrap();
        let worker = rt.clone();
        let change = tokio::spawn(async move { worker.set_workspace("c", None).await });
        tokio::time::sleep(Duration::from_millis(30)).await;
        let finished_early = change.is_finished();
        let cancelled = rt.inner.jobs.lock().unwrap().get(&id).is_some_and(|j| j.token.is_cancelled());
        release_tx.send(()).unwrap();
        change.await.unwrap().unwrap();
        rt.prepare_data_change().await.unwrap();
        assert!(!finished_early, "workspace revocation returned before actual analysis work stopped");
        assert!(cancelled, "workspace revocation must Stop analysis, not wait for its full timeout");
    }
    #[tokio::test]
    async fn analysis_stop_before_native_gate_never_releases_user_code() {
        let rt = runtime();
        let dir = tempfile::tempdir().unwrap();
        let gate_path = dir.path().join(".limits-ready");
        let check_path = gate_path.clone();
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let id = rt
            .start_capability_job("python-analysis", Some("c".into()), None, move |ctx| async move {
                let gate = ctx.analysis_gate();
                ctx.blocking(move || {
                    let _ = ready_tx.send(());
                    release_rx.recv().unwrap();
                    assert!(matches!(gate(&gate_path), Err(crate::agent::tools::ToolError::Cancelled)));
                    Ok(())
                })
                .await?;
                Ok(CapabilityResult::Content { parts: vec![] })
            })
            .await
            .unwrap();
        ready_rx.await.unwrap();
        rt.cancel_capability_job(&id);
        assert!(rt.is_running("c"));
        release_tx.send(()).unwrap();
        rt.prepare_data_change().await.unwrap();
        assert!(!check_path.exists());
    }
    #[tokio::test]
    async fn imported_asset_job_persists_without_an_empty_assistant_turn_and_keeps_context() {
        let rt = runtime();
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().to_path_buf();
        let db = rt.inner.db.clone();
        let id = rt
            .start_capability_job("attachment-import", Some("c".into()), None, move |ctx| async move {
                let token = ctx.token.clone();
                let asset = ctx
                    .blocking(move || {
                        db.with(|c| {
                            crate::storage::assets::import_cancellable(
                                c,
                                &profile,
                                "c",
                                "owned.txt",
                                &b"local source"[..],
                                &token,
                            )
                        })
                    })
                    .await?;
                Ok(CapabilityResult::ImportedAsset { asset })
            })
            .await
            .unwrap();
        loop {
            let jobs = rt.capability_jobs().await.unwrap();
            let job = jobs.iter().find(|j| j.id == id).unwrap();
            if job.status != JobStatus::Running {
                assert_eq!(job.status, JobStatus::Completed);
                let Some(CapabilityResult::ImportedAsset { asset }) = &job.result else {
                    panic!("missing imported asset")
                };
                rt.inner
                    .db
                    .with(|c| {
                        assert!(crate::storage::assets::context(c, &asset.id)?.unwrap().contains("local source"));
                        assert!(messages::list_for_conversation(c, "c")?.is_empty());
                        Ok(())
                    })
                    .unwrap();
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    #[tokio::test]
    async fn failed_capability_keeps_actionable_redacted_error_for_both_observers() {
        let rt = runtime();
        let id = rt
            .start_capability_job("web-research", Some("c".into()), None, |_| async {
                Err(AppError::InvalidInput("Service HTTP 429. Retry this research later.".into()))
            })
            .await
            .unwrap();
        loop {
            let jobs = rt.capability_jobs().await.unwrap();
            let job = jobs.iter().find(|j| j.id == id).unwrap();
            if job.status != JobStatus::Running {
                assert!(job.error.as_ref().unwrap().contains("429"));
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    fn runtime() -> AgentRuntime {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            conversations::create(c, "c", None, None, None)?;
            Ok(())
        })
        .unwrap();
        AgentRuntime::new(
            db,
            Arc::new(crate::security::secrets::MemoryStore::default()),
            Arc::new(ToolRegistry::builtin()),
            None,
            RuntimeConfig::default(),
        )
    }
    #[test]
    fn startup_interrupts_jobs_beyond_the_observation_page() {
        let rt = runtime();
        rt.inner
            .db
            .with(|c| {
                for n in 0..205 {
                    save(
                        c,
                        &CapabilityJob {
                            id: n.to_string(),
                            conversation_id: None,
                            capability: "test".into(),
                            status: JobStatus::Running,
                            progress: 0,
                            result: None,
                            error: None,
                            updated_at: n,
                        },
                    )?;
                }
                mark_interrupted(c)?;
                let remaining: i64 = c.query_row(
                    "SELECT count(*) FROM capability_jobs WHERE json_extract(state_json,'$.status')='running'",
                    [],
                    |r| r.get(0),
                )?;
                assert_eq!(remaining, 0);
                Ok(())
            })
            .unwrap();
    }
    fn test_job(id: &str, status: JobStatus, updated_at: i64) -> CapabilityJob {
        CapabilityJob {
            id: id.into(),
            conversation_id: None,
            capability: "test".into(),
            status,
            progress: 0,
            result: None,
            error: None,
            updated_at,
        }
    }
    fn insert_raw_job(c: &rusqlite::Connection, id: &str, state: &str, updated_at: i64) -> rusqlite::Result<usize> {
        c.execute(
            "INSERT INTO capability_jobs(id,conversation_id,state_json,updated_at) VALUES(?1,NULL,?2,?3)",
            rusqlite::params![id, state, updated_at],
        )
    }
    #[test]
    fn startup_recovery_skips_damaged_job_records_without_failing() {
        let rt = runtime();
        rt.inner
            .db
            .with(|c| {
                save(c, &test_job("valid", JobStatus::Running, 1))?;
                insert_raw_job(c, "malformed", "{not json", 2)?;
                insert_raw_job(c, "wrong-shape", r#"{"status":"running"}"#, 3)?;
                mark_interrupted(c)?;
                let valid = list(c)?.into_iter().find(|j| j.id == "valid").unwrap();
                assert_eq!(valid.status, JobStatus::Interrupted);
                assert!(valid.error.is_some());
                for (id, expected) in [("malformed", "{not json"), ("wrong-shape", r#"{"status":"running"}"#)] {
                    let state: String =
                        c.query_row("SELECT state_json FROM capability_jobs WHERE id = ?1", [id], |r| r.get(0))?;
                    assert_eq!(state, expected);
                }
                Ok(())
            })
            .unwrap();
    }
    #[test]
    fn list_returns_only_parseable_job_records() {
        let rt = runtime();
        rt.inner
            .db
            .with(|c| {
                save(c, &test_job("valid", JobStatus::Completed, 1))?;
                insert_raw_job(c, "malformed", "{not json", 2)?;
                insert_raw_job(c, "wrong-shape", r#"{"status":"running"}"#, 3)?;
                let ids: Vec<String> = list(c)?.into_iter().map(|j| j.id).collect();
                assert_eq!(ids, vec!["valid".to_string()]);
                Ok(())
            })
            .unwrap();
    }
    #[tokio::test]
    async fn cancellation_drains_real_blocking_work_before_releasing_admission() {
        let rt = runtime();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (finish_tx, finish_rx) = std::sync::mpsc::channel();
        let id = rt
            .start_capability_job("test", Some("c".into()), None, |ctx| async move {
                ctx.blocking(move || {
                    let _ = started_tx.send(());
                    finish_rx.recv().unwrap();
                    Ok(())
                })
                .await?;
                Ok(CapabilityResult::Content { parts: vec![] })
            })
            .await
            .unwrap();
        started_rx.await.unwrap();
        rt.cancel_capability_job(&id);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(rt.is_running("c"));
        finish_tx.send(()).unwrap();
        rt.prepare_data_change().await.unwrap();
        assert!(!rt.is_running("c"));
        assert_eq!(rt.capability_jobs().await.unwrap()[0].status, JobStatus::Cancelled);
    }
    #[tokio::test]
    async fn dropped_import_caller_does_not_release_profile_fence() {
        let rt = runtime();
        let worker = rt.clone();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (finish_tx, finish_rx) = std::sync::mpsc::channel();
        let caller = tokio::spawn(async move {
            worker
                .profile_operation(move |_| {
                    let _ = started_tx.send(());
                    finish_rx.recv().unwrap();
                    Ok(())
                })
                .await
        });
        started_rx.await.unwrap();
        caller.abort();
        let change = rt.prepare_data_change();
        tokio::pin!(change);
        let premature = tokio::time::timeout(Duration::from_millis(30), &mut change).await.is_ok();
        finish_tx.send(()).unwrap();
        assert!(!premature, "caller cancellation must not detach a profile writer");
        change.await.unwrap();
    }
    #[tokio::test]
    async fn jobs_admit_once_and_cancel_before_profile_replacement() {
        let rt = runtime();
        let id = rt
            .start_capability_job("test", Some("c".into()), None, |_| async { std::future::pending().await })
            .await
            .unwrap();
        assert!(rt.is_running("c"));
        assert!(rt
            .start_capability_job("test", Some("c".into()), None, |_| async {
                Ok(CapabilityResult::Content { parts: vec![] })
            })
            .await
            .is_err());
        rt.prepare_data_change().await.unwrap();
        assert!(!rt.is_running("c"));
        let job = rt.capability_jobs().await.unwrap().into_iter().find(|j| j.id == id).unwrap();
        assert_eq!(job.status, JobStatus::Cancelled);
        assert!(job.result.is_none());
        assert!(rt
            .start_capability_job("test", None, None, |_| async { Ok(CapabilityResult::Content { parts: vec![] }) })
            .await
            .is_err());
    }
    #[tokio::test]
    async fn result_is_durable_and_shared_observers_see_terminal_state() {
        let rt = runtime();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let sender = Arc::new(Mutex::new(Some(tx)));
        let observer: JobObserver = Arc::new(move |job| {
            if job.status != JobStatus::Running {
                if let Some(tx) = sender.lock().unwrap().take() {
                    let _ = tx.send(job);
                }
            }
        });
        let id = rt
            .start_capability_job("test", None, Some(observer), |_| async {
                Ok(CapabilityResult::Connection { models: vec!["vision-model".into()] })
            })
            .await
            .unwrap();
        let terminal = tokio::time::timeout(Duration::from_secs(2), rx).await.unwrap().unwrap();
        assert_eq!(terminal.status, JobStatus::Completed);
        assert_eq!(terminal.id, id);
        assert_eq!(rt.capability_jobs().await.unwrap()[0], terminal);
    }
    #[tokio::test]
    async fn unsaved_content_holds_admission_and_retries_without_duplicate_messages() {
        let rt = runtime();
        rt.inner.db.with(|c| {
            c.execute_batch("CREATE TRIGGER fail_capability BEFORE INSERT ON messages BEGIN SELECT RAISE(FAIL, 'disk full'); END;")?;
            Ok(())
        }).unwrap();
        let id = rt
            .start_capability_job("test", Some("c".into()), None, |_| async {
                Ok(CapabilityResult::Content { parts: vec![MessagePart::Text { text: "keep this answer".into() }] })
            })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while !rt.unsaved_capabilities() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert!(rt.is_running("c"));
        assert!(rt.prepare_data_change().await.is_err());
        assert!(rt.capability_jobs().await.unwrap()[0].result.is_some());
        rt.inner
            .db
            .with(|c| {
                c.execute_batch("DROP TRIGGER fail_capability")?;
                Ok(())
            })
            .unwrap();
        rt.resolve_capability_save(&id, false).await.unwrap();
        assert!(!rt.is_running("c"));
        rt.inner
            .db
            .with(|c| {
                assert_eq!(messages::list_for_conversation(c, "c")?.len(), 1);
                assert_eq!(conversations::head(c, "c")?, Some(id.clone()));
                Ok(())
            })
            .unwrap();
        assert!(rt.resolve_capability_save(&id, false).await.is_err());
    }
}
