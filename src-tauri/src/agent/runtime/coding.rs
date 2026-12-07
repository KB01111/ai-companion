//! Explicit user checkout operations. These never enter the model tool registry.
use super::*;
use crate::{
    agent::prime::{checkout, checkout_lifecycle, checkout_patch, checkout_state, VerifiedPrimeAssets},
    storage::coding_workspaces::{self, CheckoutReady, PatchReview},
};
use std::path::PathBuf;

pub(super) struct PrimeInstallation {
    root: PathBuf,
    assets: tokio::sync::Mutex<Option<Arc<VerifiedPrimeAssets>>>,
}
impl PrimeInstallation {
    pub(super) async fn assets(&self, cancel: CancellationToken) -> AppResult<Arc<VerifiedPrimeAssets>> {
        let mut cached = self.assets.lock().await;
        if let Some(assets) = cached.as_ref() {
            if cancel.is_cancelled() {
                return Err(AppError::InvalidInput("Operation cancelled.".into()));
            }
            return Ok(assets.clone());
        }
        let root = self.root.clone();
        let assets = tokio::task::spawn_blocking(move || {
            VerifiedPrimeAssets::verify(
                &root,
                include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/prime-runtime.lock.json")),
                &cancel,
            )
        })
        .await
        .map_err(|_| AppError::Internal("Prime runtime verification stopped.".into()))?
        .map_err(|error| AppError::NotConfigured(format!("Prime runtime setup: {error}")))?;
        *cached = Some(assets.clone());
        Ok(assets)
    }
}
fn error(error: anyhow::Error) -> AppError {
    AppError::InvalidInput(crate::security::redact::redact(&error.to_string()))
}
pub(super) fn private_parent(db: &Db) -> AppResult<PathBuf> {
    let profile = db
        .profile_path()?
        .ok_or_else(|| AppError::Security("Saved Coding checkouts require a saved data profile.".into()))?;
    let parent = profile.join("coding-workspaces");
    match std::fs::create_dir(&parent) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    Ok(parent)
}
impl AgentRuntime {
    /// Common admission holds the lifecycle fence. Historical work gets a new
    /// checkout without changing later files or replaying a recorded tool call.
    pub(super) async fn restore_coding_branch(
        &self,
        store: &Db,
        conversation: &str,
        head: &str,
        runtime_identity: &str,
        cancel: CancellationToken,
    ) -> AppResult<coding_workspaces::CodingWorkspace> {
        let (owner, selected, identity) = (conversation.to_string(), head.to_string(), runtime_identity.to_string());
        let (source, saved, reservation, visible_head) = store.call(move |conn| {
            let tx = conn.transaction()?;
            let (source,saved) = coding_workspaces::find_snapshot(&tx,&owner,&selected,&identity)?.ok_or_else(|| AppError::NotConfigured(
                "This Coding branch has no compatible saved filesystem state. Select it in history and prepare a private checkout in Context.".into()))?;
            let visible_head = conversations::head(&tx,&owner)?.map(|head|format!("message:{head}")).unwrap_or_else(||"root".into());
            let reservation = coding_workspaces::reserve_at_head(&tx,&owner,&identity,&selected)?;
            tx.commit()?;
            Ok((source,saved,reservation,visible_head))
        }).await?;
        let parent = private_parent(store)?;
        let lease = reservation.clone();
        let source_id = source.id.clone();
        let source_snapshot = saved.id.to_string();
        let worker_cancel = cancel.clone();
        let mut work = tokio::task::spawn_blocking(move || {
            let source = checkout::load_registered(&parent, &source)?;
            let prepared = checkout_state::fork(&source, &saved, &lease, &parent, &worker_cancel)?;
            let initial =
                checkout_state::capture(&prepared, &lease.anchor_head, &lease.runtime_identity, &worker_cancel)?;
            Ok::<_, anyhow::Error>((prepared, initial))
        });
        let restored = tokio::select! {
            restored=&mut work=>restored.map_err(|_|anyhow::anyhow!("Coding branch restoration stopped")),
            _=tokio::time::sleep(Duration::from_secs(50))=>{
                cancel.cancel();
                let _ = work.await;
                Err(anyhow::anyhow!("Coding branch restoration exceeded its bound"))
            }
        }
        .and_then(|result| result);
        let result = match restored {
            Ok((prepared, state)) if !cancel.is_cancelled() => {
                let lease = reservation.clone();
                store
                    .call(move |conn| {
                        let tx = conn.transaction()?;
                        let ready = coding_workspaces::complete_preparation_at_head(
                            &tx,
                            &lease,
                            CheckoutReady {
                                base_revision: prepared.evidence.base_revision,
                                baseline_hash: prepared.baseline_hash,
                                file_count: prepared.evidence.file_count,
                            },
                            &visible_head,
                        )?;
                        coding_workspaces::record_snapshot(&tx, &state)?;
                        crate::storage::audit::log(
                            &tx,
                            "coding.branch_restored",
                            None,
                            Some(&ready.id),
                            json!({"sourceWorkspaceId":source_id,"sourceSnapshotId":source_snapshot,"head":state.head}),
                        )?;
                        tx.commit()?;
                        Ok(ready)
                    })
                    .await
            }
            Ok(_) => Err(AppError::InvalidInput("Coding branch restoration was cancelled.".into())),
            Err(cause) => Err(error(cause)),
        };
        if let Err(cause) = &result {
            let detail = redact(&cause.to_string());
            let _ = store.call(move |conn| coding_workspaces::fail_preparation(conn, &reservation, &detail)).await;
        }
        result
    }
    pub(crate) fn configure_prime_installation(&self, root: PathBuf) -> AppResult<()> {
        if !root.is_absolute() {
            return Err(AppError::Security("Prime requires its installed resource directory.".into()));
        }
        let mut installation = self.inner.prime_installation.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if installation.is_some() {
            return Err(AppError::Internal("Prime installation is already configured.".into()));
        }
        *installation = Some(Arc::new(PrimeInstallation { root, assets: tokio::sync::Mutex::new(None) }));
        Ok(())
    }
    pub(crate) fn native_prime_available(&self) -> bool {
        self.inner.prime_installation.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some()
    }
    pub(super) fn prime_installation(&self) -> AppResult<Arc<PrimeInstallation>> {
        self.inner
            .prime_installation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| AppError::NotConfigured("Install a Helios build with the native Coding runtime.".into()))
    }
    pub(crate) async fn prepare_coding_checkout_owned(
        &self,
        conversation: String,
        replacement: Option<coding_workspaces::CodingWorkspaceReplacement>,
        observer: Option<jobs::JobObserver>,
    ) -> AppResult<String> {
        let installation = self.prime_installation()?;
        self.inner.db.with(|conn| coding_workspaces::current(conn, &conversation))?;
        let runtime = self.clone();
        self.start_capability_job("coding-checkout", Some(conversation.clone()), observer, move |job| {
            let owned = job.clone();
            async move {
                job.owned(async move {
                    let _workspace = runtime.workspace_access(&conversation).read_owned().await;
                    let assets = installation.assets(owned.token.clone()).await?;
                    if owned.token.is_cancelled() {
                        return Err(AppError::InvalidInput("Coding preparation was cancelled.".into()));
                    }
                    let parent = private_parent(&runtime.inner.db)?;
                    let owner = conversation.clone();
                    let identity = assets.identity().to_string();
                    let reservation = runtime
                        .inner
                        .db
                        .call(move |conn| coding_workspaces::reserve_replacement(conn, &owner, &identity, replacement))
                        .await?;
                    let prepared =
                        checkout::prepare_registered(assets, &parent, &reservation, owned.token.clone()).await;
                    let prepared = match prepared {
                        Ok(prepared) => prepared,
                        Err(cause) => {
                            let lease = reservation.clone();
                            let detail = crate::security::redact::redact(&cause.to_string());
                            runtime
                                .inner
                                .db
                                .call(move |conn| coding_workspaces::fail_preparation(conn, &lease, &detail))
                                .await?;
                            return Err(error(cause));
                        }
                    };
                    if owned.token.is_cancelled() {
                        let lease = reservation.clone();
                        runtime
                            .inner
                            .db
                            .call(move |conn| {
                                coding_workspaces::fail_preparation(conn, &lease, "Coding preparation was cancelled.")
                            })
                            .await?;
                        let id = uuid::Uuid::parse_str(&prepared.id)
                            .map_err(|_| AppError::Internal("Invalid managed checkout identity.".into()))?;
                        let cleanup_owner = conversation.clone();
                        tokio::task::spawn_blocking(move || {
                            checkout_lifecycle::remove(&parent, id, Some(&cleanup_owner))
                        })
                        .await
                        .map_err(|_| AppError::Internal("Coding cleanup stopped.".into()))?
                        .map_err(error)?;
                        return Err(AppError::InvalidInput("Coding preparation was cancelled.".into()));
                    }
                    let head = reservation.anchor_head.clone();
                    let identity = reservation.runtime_identity.clone();
                    let capture_cancel = owned.token.clone();
                    let captured = tokio::task::spawn_blocking(move || {
                        checkout_state::capture(&prepared, &head, &identity, &capture_cancel)
                            .map(|state| (prepared, state))
                    })
                    .await
                    .map_err(|_| AppError::Internal("Initial Coding state capture stopped.".into()))?;
                    let (prepared, initial_state) = match captured {
                        Ok(captured) => captured,
                        Err(cause) => {
                            let lease = reservation.clone();
                            let detail = crate::security::redact::redact(&cause.to_string());
                            runtime
                                .inner
                                .db
                                .call(move |conn| coding_workspaces::fail_preparation(conn, &lease, &detail))
                                .await?;
                            return Err(error(cause));
                        }
                    };
                    let evidence = CheckoutReady {
                        base_revision: prepared.evidence.base_revision,
                        file_count: prepared.evidence.file_count,
                        baseline_hash: prepared.baseline_hash,
                    };
                    let commit_lease = reservation.clone();
                    let ready = match runtime
                        .inner
                        .db
                        .call(move |conn| {
                            let tx = conn.transaction()?;
                            let ready = coding_workspaces::complete_preparation(&tx, &commit_lease, evidence)?;
                            coding_workspaces::record_snapshot(&tx, &initial_state)?;
                            tx.commit()?;
                            Ok(ready)
                        })
                        .await
                    {
                        Ok(ready) => ready,
                        Err(cause) => {
                            let detail = cause.to_string();
                            // Keep sealed data if a completion write was uncertain. Only
                            // an original still-preparing row can be invalidated here.
                            let _ = runtime
                                .inner
                                .db
                                .call(move |conn| coding_workspaces::fail_preparation(conn, &reservation, &detail))
                                .await;
                            return Err(cause);
                        }
                    };
                    Ok(jobs::CapabilityResult::CodingCheckout {
                        workspace_id: ready.id,
                        base_revision: ready.base_revision.expect("ready evidence"),
                        files: ready.file_count,
                    })
                })
                .await
            }
        })
        .await
    }
    pub(crate) async fn preview_coding_patch(&self, conversation: String, id: String) -> AppResult<PatchReview> {
        let record = self
            .conversation_operation(conversation.clone(), move |conn| coding_workspaces::get(conn, &conversation, &id))
            .await?;
        let parent = private_parent(&self.inner.db)?;
        tokio::task::spawn_blocking(move || {
            let checkout = checkout::load_registered(&parent, &record)?;
            crate::agent::prime::checkout_patch::review(&checkout, &CancellationToken::new())
        })
        .await
        .map_err(|_| AppError::Internal("Coding patch review stopped.".into()))?
        .map_err(error)
    }

    /// An exact native user review is required in all three approval modes.
    /// Job ownership lasts through rollback and the final SQLite reconciliation.
    pub(crate) async fn apply_coding_patch_owned(
        &self,
        conversation: String,
        id: String,
        expected_revision: i64,
        review_hash: String,
        observer: Option<jobs::JobObserver>,
    ) -> AppResult<String> {
        if review_hash.len() != 64 || !review_hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(AppError::InvalidInput("Refresh the exact patch review before applying.".into()));
        }
        self.prime_installation()?;
        let runtime = self.clone();
        self.start_capability_job("coding-apply", Some(conversation.clone()), observer, move |job| {
            let cancel = job.token.clone();
            async move {
                job.owned(async move {
                    let _workspace = runtime.workspace_access(&conversation).read_owned().await;
                    let parent = private_parent(&runtime.inner.db)?;
                    let owner = conversation.clone();
                    let workspace_id = id.clone();
                    let record = runtime.inner.db.call(move |conn| {
                        let current = coding_workspaces::current(conn, &owner)?
                            .ok_or_else(|| AppError::Security("This branch has no current Coding checkout.".into()))?;
                        if current.id != workspace_id || current.revision != expected_revision
                            || current.status != coding_workspaces::CheckoutStatus::Ready {
                            return Err(AppError::Security("Coding patch review changed; refresh it before applying.".into()));
                        }
                        Ok(current)
                    }).await?;
                    let prepared = tokio::task::spawn_blocking(move || checkout::load_registered(&parent, &record))
                        .await.map_err(|_| AppError::Internal("Coding checkout verification stopped.".into()))?.map_err(error)?;
                    if cancel.is_cancelled() {
                        return Err(AppError::InvalidInput("Patch application was cancelled.".into()));
                    }
                    let applying = runtime.inner.db.call(move |conn| coding_workspaces::begin_apply(conn, &conversation, &id, expected_revision)).await?;
                    // Keep the revision included in the reviewed hash. The Applying lease
                    // is a separate CAS token for finalization, not a replacement review.
                    let applied = tokio::task::spawn_blocking(move || {
                        let result = checkout_patch::apply(&prepared, &review_hash, &cancel);
                        let unsettled = checkout_patch::needs_reconciliation(&prepared).unwrap_or(true);
                        (result, unsettled)
                    }).await;
                    let (result, unsettled) = match applied {
                        Ok(outcome) => outcome,
                        Err(_) => (Err(anyhow::anyhow!("Coding patch application stopped unexpectedly.")), true),
                    };
                    let audit_result = result.as_ref().ok().map(|result| serde_json::json!({
                        "reviewHash": result.review_hash, "appliedPaths": result.applied_paths,
                    }));
                    runtime.inner.db.call(move |conn| {
                        let tx = conn.transaction()?;
                        let finished = coding_workspaces::finish_apply(&tx, &applying, unsettled)?;
                        crate::storage::audit::log(&tx, "coding.patch_application", None, Some(&applying.id),
                            serde_json::json!({"conversationId":applying.conversation_id,"reconciliation":unsettled,"result":audit_result}))?;
                        tx.commit()?;
                        Ok(finished)
                    }).await?;
                    let result = result.map_err(error)?;
                    tracing::info!(review_hash=%result.review_hash, files=result.applied_paths.len(), "Reviewed Coding patch applied");
                    Ok(jobs::CapabilityResult::CodingPatch {
                        review_hash: result.review_hash, applied_paths: result.applied_paths,
                    })
                }).await
            }
        }).await
    }
}

/// Runs after the provider, every owned process and every native tool task drained.
pub(super) async fn capture_run_state(db: &Db, run: &str) -> AppResult<Option<coding_workspaces::CodingSnapshot>> {
    let run = run.to_string();
    let lease = db.call(move |conn| coding_workspaces::run_workspace(conn, &run)).await?;
    let Some((record, head)) = lease else { return Ok(None) };
    let parent = private_parent(db)?;
    let cancel = CancellationToken::new();
    let worker_cancel = cancel.clone();
    let mut work = tokio::task::spawn_blocking(move || {
        let prepared = checkout::load_registered(&parent, &record)?;
        checkout_state::capture(&prepared, &head, &record.runtime_identity, &worker_cancel)
    });
    let result = tokio::select! {
        result=&mut work=>result,
        _=tokio::time::sleep(Duration::from_secs(50))=>{
            cancel.cancel();
            let _ = work.await;
            return Err(AppError::InvalidInput("Coding filesystem capture exceeded its cleanup bound. Retained work needs reconciliation.".into()));
        }
    };
    result.map_err(|_| AppError::Internal("Coding filesystem capture stopped.".into()))?.map(Some).map_err(error)
}

#[cfg(test)]
mod tests;
