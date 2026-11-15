//! A task grant belongs to one immutable run and is shared only by that run's children.
//!
//! Two kinds of action can follow the profile's approval mode instead of always asking:
//! contained work (confined to the run's private checkout and scratch) and computer use
//! (driving the user's desktop or browser). Each has its own task grant, so approving one kind
//! for a task never approves the other.
use super::*;
use crate::storage::agent_profiles::ApprovalMode;

pub(super) struct RunApprovalPolicy {
    pub mode: ApprovalMode,
    pub scope: Value,
    pub task: tokio::sync::Mutex<bool>,
    pub computer: tokio::sync::Mutex<bool>,
}
impl RunApprovalPolicy {
    pub fn review_each_action() -> Self {
        Self {
            mode: ApprovalMode::ReviewEachAction,
            scope: Value::Null,
            task: tokio::sync::Mutex::new(false),
            computer: tokio::sync::Mutex::new(false),
        }
    }
    #[cfg(any(test, all(windows, feature = "prime-runtime")))]
    pub fn contained(mode: ApprovalMode, scope: Value) -> Self {
        Self { mode, scope, task: tokio::sync::Mutex::new(false), computer: tokio::sync::Mutex::new(false) }
    }
    pub fn eligible(&self, tool: &dyn Tool) -> bool {
        !self.scope.is_null() && (tool.contained_task_work() || tool.computer_use())
    }
    /// The task grant this tool's actions share.
    pub fn grant_for(&self, tool: &dyn Tool) -> &tokio::sync::Mutex<bool> {
        if tool.computer_use() {
            &self.computer
        } else {
            &self.task
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tools::{PermissionLevel, ToolSpec};

    struct Fixture(ToolSpec, bool, bool);
    #[async_trait::async_trait]
    impl Tool for Fixture {
        fn spec(&self) -> &ToolSpec {
            &self.0
        }
        fn contained_task_work(&self) -> bool {
            self.1
        }
        fn computer_use(&self) -> bool {
            self.2
        }
        async fn prepare(&self, _: &Value, _: &ToolContext) -> Result<Prepared, ToolError> {
            unreachable!()
        }
        async fn execute(&self, _: &Value, _: &ToolContext, _: &CancellationToken) -> Result<Value, ToolError> {
            unreachable!()
        }
    }
    fn tool(contained: bool, computer: bool) -> Fixture {
        Fixture(
            ToolSpec {
                name: "fixture",
                description: "",
                input_schema: Value::Null,
                output_schema: Value::Null,
                permission: PermissionLevel::Write,
            },
            contained,
            computer,
        )
    }

    #[test]
    fn computer_use_follows_the_profile_but_never_shares_the_contained_grant() {
        let policy = RunApprovalPolicy::contained(ApprovalMode::TaskApproval, serde_json::json!({"runId":"r"}));
        assert!(policy.eligible(&tool(false, true)));
        assert!(policy.eligible(&tool(true, false)));
        assert!(!policy.eligible(&tool(false, false)));
        assert!(std::ptr::eq(policy.grant_for(&tool(false, true)), &policy.computer));
        assert!(std::ptr::eq(policy.grant_for(&tool(true, false)), &policy.task));
        // Runs without a profile scope keep asking for every action.
        assert!(!RunApprovalPolicy::review_each_action().eligible(&tool(false, true)));
    }
}
