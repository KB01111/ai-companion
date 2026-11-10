//! Joins sealed runtime data to the exact authoritative SQLite branch.
use super::{
    assets,
    checkpoints::{CheckpointOwner, CheckpointStore, NamespaceState, PrimeCheckpointData, SealedCheckpoint},
    namespace::OpaqueNamespace,
    PrimeRunContext,
};
use crate::storage::{
    prime_sessions::{self, Scope},
    Db,
};
use anyhow::{ensure, Result};
use pa_agent::types::AgentMessage;
use std::{path::Path, sync::Arc};

pub(crate) struct SessionState {
    db: Db,
    owner: CheckpointOwner,
    store: Arc<CheckpointStore>,
}
pub(crate) struct StateStart {
    pub state: Option<SessionState>,
    pub messages: Option<Vec<AgentMessage>>,
    pub notice: Option<String>,
    pub namespace: Option<Arc<OpaqueNamespace>>,
}
impl SessionState {
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn begin(
        db: Db,
        context: &PrimeRunContext,
        runtime_id: String,
        history_tip_id: String,
        previous_tip: Option<String>,
        workspace_revision: Option<String>,
        original_repository: Option<&Path>,
    ) -> Result<StateStart> {
        let Some(profile) = db.profile_path()? else {
            // Pure in-memory hosts have no durable filesystem owner.
            return Ok(StateStart { state: None, messages: None, notice: None, namespace: None });
        };
        let identity = context.identity();
        let owner = CheckpointOwner {
            run_id: identity.run_id.clone(),
            prime_session_id: identity.prime_session_id.clone(),
            conversation_id: identity.conversation_id.clone(),
            branch_id: identity.branch_id.clone(),
            profile_id: identity.profile_id.clone(),
            workspace_id: identity.workspace_id.clone(),
            runtime_id,
            history_tip_id,
            workspace_revision,
        };
        let _profile_lease = assets::lock_private_ancestors(&profile)?;
        let root = dunce::canonicalize(&profile)?.join("prime-checkpoints");
        let mut denied = context.writable();
        denied.push(context.assets().root().into());
        if let Some(original) = original_repository {
            denied.push(dunce::canonicalize(original)?);
        }
        for path in &denied {
            ensure!(
                !assets::within(&root, path) && !assets::within(path, &root),
                "Checkpoint storage overlaps an execution or repository grant"
            );
        }
        match std::fs::create_dir(&root) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        let denied_refs = denied.iter().map(|path| path.as_path()).collect::<Vec<_>>();
        let store = Arc::new(CheckpointStore::open(&root, &denied_refs)?);
        let lookup_owner = owner.clone();
        let lookup_tip = previous_tip.clone();
        let saved = db
            .call(move |conn| {
                previous_tip
                    .as_deref()
                    .map(|tip| {
                        prime_sessions::find_ready(
                            conn,
                            &scope(&lookup_owner),
                            tip,
                            lookup_owner.workspace_revision.as_deref(),
                        )
                    })
                    .transpose()
                    .map(Option::flatten)
            })
            .await?;
        let mut messages = None;
        let mut notice = None;
        let mut pending_namespace = None;
        if let Some(saved) = saved {
            let mut prior_owner = owner.clone();
            prior_owner.run_id = saved.run_id.clone();
            prior_owner.prime_session_id = saved.prime_session_id.clone();
            prior_owner.history_tip_id =
                lookup_tip.clone().ok_or_else(|| anyhow::anyhow!("Saved Prime state has no selected history tip"))?;
            let loader = store.clone();
            let descriptor = saved.checkpoint.clone();
            let restored = tokio::task::spawn_blocking(move || {
                let mut data = loader.load(&descriptor, &prior_owner)?;
                let namespace = data.namespace.take().map(OpaqueNamespace::load).transpose()?;
                Ok::<_, anyhow::Error>((data.messages, namespace))
            })
            .await?;
            match restored {
                Ok((saved_messages, namespace)) => {
                    let check_owner = owner.clone();
                    let expected = saved.clone();
                    let still_current = db
                        .call(move |conn| {
                            let current = prime_sessions::find_ready(
                                conn,
                                &scope(&check_owner),
                                lookup_tip.as_deref().unwrap_or(""),
                                check_owner.workspace_revision.as_deref(),
                            )?;
                            Ok(current.is_some_and(|current| {
                                current.run_id == expected.run_id
                                    && current.revision == expected.revision
                                    && current.checkpoint == expected.checkpoint
                            }))
                        })
                        .await?;
                    if still_current {
                        let run = owner.run_id.clone();
                        let checkpoint = saved.checkpoint.id().to_string();
                        let source = saved.run_id.clone();
                        db.call(move |conn| {
                            crate::storage::audit::log(
                                conn,
                                "prime.checkpoint_restored",
                                Some(&run),
                                None,
                                serde_json::json!({"sourceRunId":source,"checkpointId":checkpoint}),
                            )
                        })
                        .await?;
                        messages = Some(saved_messages);
                        pending_namespace = namespace;
                    } else {
                        notice = Some(
                            "Saved history changed while restoring session state. Continuing from saved history."
                                .into(),
                        );
                    }
                }
                Err(error) => {
                    let run = saved.run_id;
                    let reason = error.to_string();
                    db.call(move |conn| prime_sessions::invalidate_run(conn, &run, &reason)).await?;
                    notice =
                        Some("Previous session state could not be restored. Continuing from saved history.".into());
                }
            }
        }
        let insert_owner = owner.clone();
        db.call(move |conn| {
            prime_sessions::begin(
                conn,
                &scope(&insert_owner),
                &insert_owner.run_id,
                &insert_owner.prime_session_id,
                &insert_owner.history_tip_id,
            )
        })
        .await?;
        Ok(StateStart { state: Some(Self { db, owner, store }), messages, notice, namespace: pending_namespace })
    }
    pub(crate) async fn seal_with_namespace(
        &self,
        messages: Vec<AgentMessage>,
        namespace: Option<NamespaceState>,
    ) -> Result<SealedCheckpoint> {
        let store = self.store.clone();
        let owner = self.owner.clone();
        tokio::task::spawn_blocking(move || store.seal(&owner, &PrimeCheckpointData { messages, namespace })).await?
    }
    pub(crate) async fn complete(&self, sealed: &SealedCheckpoint) -> Result<()> {
        let run = self.owner.run_id.clone();
        let descriptor = sealed.descriptor.clone();
        let revision = self.owner.workspace_revision.clone();
        self.db.call(move |conn| prime_sessions::complete(conn, &run, 1, &descriptor, revision.as_deref())).await?;
        Ok(())
    }
    pub(crate) async fn invalidate(&self, reason: &str) -> Result<()> {
        let run = self.owner.run_id.clone();
        let reason = reason.to_string();
        self.db.call(move |conn| prime_sessions::invalidate_run(conn, &run, &reason)).await?;
        Ok(())
    }
}
fn scope(owner: &CheckpointOwner) -> Scope<'_> {
    Scope {
        conversation_id: &owner.conversation_id,
        branch_id: &owner.branch_id,
        profile_id: &owner.profile_id,
        workspace_id: &owner.workspace_id,
        runtime_id: &owner.runtime_id,
    }
}
