use crate::agent::prime::{checkpoints::SealedCheckpoint, session_state::SessionState};

pub(crate) struct PrimeFinalization {
    pub(crate) execution_drained: bool,
    pub(in crate::agent::runtime) coding_state: Option<crate::storage::coding_workspaces::CodingSnapshot>,
    pub(in crate::agent::runtime) coding_state_failed: bool,
    pub(super) children_drained: bool,
    pub(super) context: Option<std::sync::Arc<crate::agent::prime::PrimeRunContext>>,
    pub(super) provider: Option<std::sync::Arc<crate::agent::prime::provider::PrimeProvider>>,
    pub(super) state: Option<SessionState>,
    pub(super) sealed: Result<Option<SealedCheckpoint>, String>,
    pub(super) notice: Option<String>,
    pub(super) guard_notice: Option<std::sync::Arc<std::sync::Mutex<Option<String>>>>,
    pub(crate) runtime: Option<crate::agent::events::RuntimeProgress>,
}
impl Default for PrimeFinalization {
    fn default() -> Self {
        Self {
            execution_drained: false,
            coding_state: None,
            coding_state_failed: false,
            children_drained: true,
            context: None,
            provider: None,
            state: None,
            sealed: Ok(None),
            notice: None,
            guard_notice: None,
            runtime: None,
        }
    }
}
impl PrimeFinalization {
    pub(in crate::agent::runtime) async fn capture_coding(&mut self, db: &crate::storage::Db, run: &str) {
        match super::super::coding::capture_run_state(db, run).await {
            Ok(state) => self.coding_state = state,
            Err(error) => {
                tracing::error!(%error,"Coding filesystem state could not be sealed");
                self.coding_state_failed = true;
                let notice = "Coding filesystem state could not be saved. The answer and private files are retained for inspection; prepare fresh work before continuing.";
                self.notice = Some(match self.notice.take() {
                    Some(previous) => format!("{previous} {notice}"),
                    None => notice.into(),
                });
            }
        }
    }
    /// Also runs for failures before SessionEngine construction, so original
    /// directory leases and auxiliary requests cannot escape finalization.
    pub(super) async fn drain(&mut self) -> crate::error::AppResult<()> {
        let context = match self.context.take() {
            Some(context) => context.revoke_and_drain().await.map_err(super::prime_error),
            None => Ok(()),
        };
        let provider = match self.provider.take() {
            Some(provider) => provider.drain().await.map_err(super::prime_error),
            None => Ok(()),
        };
        self.execution_drained = self.children_drained && context.is_ok() && provider.is_ok();
        context?;
        provider?;
        if !self.children_drained {
            return Err(crate::error::AppError::Security("Prime child cleanup was not confirmed.".into()));
        }
        Ok(())
    }
    pub(crate) async fn after_save(mut self, saved: bool, eligible: bool) -> Option<String> {
        if let Some(notice) = self
            .guard_notice
            .as_ref()
            .and_then(|notice| notice.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone())
        {
            self.notice = Some(match self.notice {
                Some(previous) => format!("{previous} {notice}"),
                None => notice,
            });
        }
        let Some(state) = self.state else {
            return self.notice;
        };
        if !saved || !eligible {
            let _ = state.invalidate("The run ended without a complete saved answer").await;
            return self.notice;
        }
        let result = match self.sealed {
            Ok(Some(sealed)) => state.complete(&sealed).await.map_err(|error| error.to_string()),
            Ok(None) => Err("Prime did not produce a checkpoint".into()),
            Err(error) => Err(error),
        };
        match result {
            Ok(()) => self.notice,
            Err(error) => {
                let _ = state.invalidate(&error).await;
                Some("Your answer is saved. Session state could not be saved and will be rebuilt next turn.".into())
            }
        }
    }
}
