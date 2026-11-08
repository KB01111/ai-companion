//! A task grant belongs to one immutable run and is shared only by that run's children.
use super::*;
use crate::storage::agent_profiles::ApprovalMode;

pub(super) struct RunApprovalPolicy {
    pub mode: ApprovalMode,
    pub scope: Value,
    pub task: tokio::sync::Mutex<bool>,
}
impl RunApprovalPolicy {
    pub fn review_each_action() -> Self {
        Self { mode: ApprovalMode::ReviewEachAction, scope: Value::Null, task: tokio::sync::Mutex::new(false) }
    }
    #[cfg(any(test, all(windows, feature = "prime-runtime-preview")))]
    pub fn contained(mode: ApprovalMode, scope: Value) -> Self {
        Self { mode, scope, task: tokio::sync::Mutex::new(false) }
    }
    pub fn eligible(&self, tool: &dyn Tool) -> bool {
        !self.scope.is_null() && tool.contained_task_work()
    }
}
