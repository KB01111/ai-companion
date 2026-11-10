//! Resolve installed Prime authority while common run admission is held.
use super::*;
use crate::{
    agent::prime::{checkout, checkout_lifecycle, checkout_patch, lock_private_ancestors},
    storage::coding_workspaces::{self, CheckoutStatus, CodingWorkspace},
};

#[derive(Clone)]
pub(super) struct OwnedScratch {
    state: Arc<ScratchOwner>,
}
struct ScratchOwner {
    parent: PathBuf,
    id: uuid::Uuid,
    conversation: String,
    executing: AtomicBool,
}
impl Drop for ScratchOwner {
    fn drop(&mut self) {
        // Before handoff no model, process or provider can use this directory.
        // Once execution starts, only the explicit drain path may remove it.
        if !self.executing.load(Ordering::SeqCst) {
            if let Err(error) = checkout_lifecycle::remove(&self.parent, self.id, Some(&self.conversation)) {
                tracing::error!(%error,"Unstarted Prime scratch retained for reconciliation");
            }
        }
    }
}
impl OwnedScratch {
    fn create(db: &Db, conversation: &str) -> AppResult<(Self, PathBuf)> {
        let profile = db
            .profile_path()?
            .ok_or_else(|| AppError::NotConfigured("Prime requires its managed session storage.".into()))?;
        let _profile_lease = lock_private_ancestors(&profile).map_err(prime_error)?;
        let parent = profile.join("prime-scratch");
        match std::fs::create_dir(&parent) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        let _parent_lease = lock_private_ancestors(&parent).map_err(prime_error)?;
        let parent = dunce::canonicalize(parent)?;
        let id = uuid::Uuid::new_v4();
        let root = parent.join(id.to_string());
        std::fs::create_dir(&root)?;
        checkout_lifecycle::initialize(&root, id, conversation).map_err(prime_error)?;
        let owner = Self {
            state: Arc::new(ScratchOwner {
                parent,
                id,
                conversation: conversation.into(),
                executing: AtomicBool::new(false),
            }),
        };
        let scratch = root.join("work");
        std::fs::create_dir(&scratch)?;
        Ok((owner, scratch))
    }
    pub(super) fn begin_execution(&self) {
        self.state.executing.store(true, Ordering::SeqCst);
    }
    pub(super) async fn remove(self) -> AppResult<()> {
        self.state.executing.store(true, Ordering::SeqCst);
        tokio::task::spawn_blocking(move || {
            checkout_lifecycle::remove(&self.state.parent, self.state.id, Some(&self.state.conversation))
        })
        .await
        .map_err(|_| AppError::Internal("Prime scratch cleanup stopped.".into()))?
        .map_err(prime_error)
    }
}

impl AgentRuntime {
    pub(in crate::agent::runtime) async fn installed_prime_turn(
        &self,
        request: &StartRunRequest,
        parent: Option<&jobs::JobContext>,
    ) -> AppResult<(PrimePreviewConfig, Option<CodingWorkspace>)> {
        use crate::storage::agent_profiles::AgentProfileId;
        let store = self.inner.db.for_conversation(&request.conversation_id)?;
        let (conversation, profile) = store.with(|conn| {
            let conversation = conversations::get(conn, &request.conversation_id)?;
            let profile = crate::storage::agent_profiles::get(conn, conversation.profile_id)?;
            if let Some(parent) = &request.user_message.parent_id {
                if messages::get(conn, parent)?.is_none_or(|message| message.conversation_id != conversation.id) {
                    return Err(AppError::Security("The requested branch is outside this chat.".into()));
                }
            }
            Ok((conversation, profile))
        })?;
        let cancel = parent.map(|parent| parent.token.child_token()).unwrap_or_default();
        let assets = self.prime_installation()?.assets(cancel.clone()).await?;
        let mut coding = None;
        let mut private_checkout = None;
        let mut project_instructions = None;
        let (branch_id, workspace_id) = if conversation.profile_id == AgentProfileId::Coding
            && conversation.workspace_path.is_some()
        {
            let branch = request
                .user_message
                .parent_id
                .as_deref()
                .map(|id| format!("message:{id}"))
                .unwrap_or_else(|| "root".into());
            let record = match store.with(|conn| coding_workspaces::at_head(conn, &conversation.id, &branch))? {
                Some(record) => record,
                None => {
                    self.restore_coding_branch(
                        &store,
                        &conversation.id,
                        &branch,
                        assets.identity(),
                        cancel.child_token(),
                    )
                    .await?
                }
            };
            if record.status != CheckoutStatus::Ready || record.runtime_identity != assets.identity() {
                return Err(AppError::NotConfigured("This Coding checkout needs reconciliation with the installed runtime. Inspect its retained files before preparing fresh work.".into()));
            }
            let profile_path =
                store.profile_path()?.ok_or_else(|| AppError::Security("Saved Coding storage is missing.".into()))?;
            let checkout_parent = profile_path.join("coding-workspaces");
            let lease = record.clone();
            let token = cancel.clone();
            let prepared = tokio::task::spawn_blocking(move || {
                let prepared = checkout::load_registered(&checkout_parent, &lease)?;
                let instructions = checkout_patch::project_instructions(&prepared, &token)?;
                Ok::<_, anyhow::Error>((prepared, instructions))
            })
            .await
            .map_err(|_| AppError::Internal("Coding authority verification stopped.".into()))?
            .map_err(prime_error)?;
            private_checkout = Some(prepared.0.checkout);
            project_instructions = prepared.1;
            let identity = (record.branch_id.clone(), record.id.clone());
            coding = Some(record);
            identity
        } else {
            if conversation.workspace_path.is_some() {
                return Err(AppError::InvalidInput("Use a Coding chat to work with a repository.".into()));
            }
            (format!("chat:{}", conversation.id), format!("chat:{}", conversation.id))
        };
        let (scratch_owner, scratch) = OwnedScratch::create(&store, &conversation.id)?;
        Ok((
            PrimePreviewConfig {
                assets,
                scratch,
                private_checkout,
                profile_id: profile.id.as_str().into(),
                branch_id,
                workspace_id,
                grants_revision: u64::try_from(profile.revision)
                    .map_err(|_| AppError::Security("Invalid profile revision.".into()))?,
                original_repository: None,
                project_instructions,
                owned_scratch: Some(scratch_owner),
            },
            coding,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn failed_admission_cleans_scratch_but_execution_requires_explicit_drain_cleanup() {
        let profile = tempfile::tempdir().unwrap();
        let db = Db::open(&profile.path().join("helios.sqlite")).unwrap();
        let (owner, scratch) = OwnedScratch::create(&db, "personal").unwrap();
        let root = scratch.parent().unwrap().to_path_buf();
        drop(owner);
        assert!(!root.exists(), "Unstarted admission must not accumulate session scratch");
        let (owner, scratch) = OwnedScratch::create(&db, "personal").unwrap();
        let root = scratch.parent().unwrap().to_path_buf();
        owner.begin_execution();
        drop(owner);
        assert!(root.exists(), "Execution cannot be cleaned by dropping an async owner");
        checkout_lifecycle::collect_scratch_at_startup(profile.path()).unwrap();
        assert!(!root.exists());
    }
}
