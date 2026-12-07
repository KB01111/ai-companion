//! Versioned agent event protocol.
//!
//! The runtime emits these events for every run; the UI, notifications and the graphics layer all
//! derive their state from them. Every event carries correlation IDs and a per-run sequence
//! number so consumers can detect gaps, reordering and stale runs. Terminal events include the
//! authoritative message parts, so a consumer that missed deltas can reconcile.

use std::sync::Mutex;

use serde::Serialize;
use serde_json::Value as JsonValue;
use specta::Type;

use super::tools::ApprovalPreview;
use crate::{
    error::ErrorCode,
    storage::models::{MessagePart, Usage},
};

/// Bump when an incompatible change is made to the shapes below.
pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentEvent {
    pub v: u32,
    /// Monotonic per run, starting at 0.
    pub seq: u32,
    pub run_id: String,
    pub conversation_id: String,
    /// Milliseconds since the Unix epoch.
    pub at: i64,
    pub payload: AgentEventPayload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum ToolFailureKind {
    Error,
    Denied,
    Rejected,
    Expired,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum RuntimePhase {
    Preparing,
    Running,
    Draining,
    Completed,
    Incomplete,
    Cancelled,
    Failed,
    Unsaved,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SubagentProgress {
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub status: String,
    pub note: Option<String>,
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeProgress {
    pub engine: String,
    pub profile_id: String,
    pub phase: RuntimePhase,
    pub subagents: Vec<SubagentProgress>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "type", rename_all_fields = "camelCase")]
pub enum AgentEventPayload {
    #[serde(rename = "run.started")]
    RunStarted { assistant_message_id: String, user_message_id: String, provider: String, model: String },
    #[serde(rename = "context.updated")]
    ContextUpdated {
        context_window: u64,
        fallback: bool,
        omitted_messages: usize,
        #[serde(skip_serializing_if = "Option::is_none")]
        runtime_notice: Option<String>,
    },
    #[serde(rename = "runtime.updated")]
    RuntimeUpdated { runtime: RuntimeProgress },
    /// An incremental text chunk. Chunks are deltas; the UI accumulates them.
    #[serde(rename = "message.delta")]
    MessageDelta { text: String },
    /// One model response (a "step") finished; the run may continue with tool results.
    #[serde(rename = "message.completed")]
    MessageCompleted { finish_reason: String },
    #[serde(rename = "tool.proposed")]
    ToolProposed { tool_call_id: String, tool_name: String, args: JsonValue, args_text: String },
    #[serde(rename = "tool.approval_required")]
    ToolApprovalRequired {
        tool_call_id: String,
        approval_id: String,
        /// Echoed back with the decision so approval is bound to exactly what was displayed.
        params_hash: String,
        preview: ApprovalPreview,
        expires_at: i64,
    },
    /// An interface tool the UI layer must run; answer with `submit_frontend_tool_result`.
    #[serde(rename = "tool.frontend_call")]
    ToolFrontendCall { tool_call_id: String, tool_name: String, args: JsonValue },
    #[serde(rename = "tool.started")]
    ToolStarted { tool_call_id: String },
    #[serde(rename = "tool.completed")]
    ToolCompleted { tool_call_id: String, result: JsonValue },
    #[serde(rename = "tool.failed")]
    ToolFailed {
        tool_call_id: String,
        kind: ToolFailureKind,
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        result: Option<JsonValue>,
    },
    #[serde(rename = "usage.updated")]
    UsageUpdated { usage: Usage },
    #[serde(rename = "run.completed")]
    RunCompleted { finish_reason: String, title: Option<String>, parts: Vec<MessagePart> },
    #[serde(rename = "run.cancelled")]
    RunCancelled { parts: Vec<MessagePart> },
    #[serde(rename = "run.failed")]
    RunFailed { code: ErrorCode, message: String, retryable: bool, parts: Vec<MessagePart> },
    #[serde(rename = "run.unsaved")]
    RunUnsaved { message: String, parts: Vec<MessagePart> },
}

impl AgentEventPayload {
    /// The dotted event name, e.g. `message.delta`.
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::RunStarted { .. } => "run.started",
            Self::ContextUpdated { .. } => "context.updated",
            Self::RuntimeUpdated { .. } => "runtime.updated",
            Self::MessageDelta { .. } => "message.delta",
            Self::MessageCompleted { .. } => "message.completed",
            Self::ToolProposed { .. } => "tool.proposed",
            Self::ToolApprovalRequired { .. } => "tool.approval_required",
            Self::ToolFrontendCall { .. } => "tool.frontend_call",
            Self::ToolStarted { .. } => "tool.started",
            Self::ToolCompleted { .. } => "tool.completed",
            Self::ToolFailed { .. } => "tool.failed",
            Self::UsageUpdated { .. } => "usage.updated",
            Self::RunCompleted { .. } => "run.completed",
            Self::RunCancelled { .. } => "run.cancelled",
            Self::RunFailed { .. } => "run.failed",
            Self::RunUnsaved { .. } => "run.unsaved",
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            Self::RunCompleted { .. } | Self::RunCancelled { .. } | Self::RunFailed { .. } | Self::RunUnsaved { .. }
        )
    }
}

/// Where run events go. The production sink forwards to a Tauri `Channel`; tests collect them.
pub trait EventSink: Send + Sync {
    fn emit(&self, event: AgentEvent);
}

impl EventSink for tauri::ipc::Channel<AgentEvent> {
    fn emit(&self, event: AgentEvent) {
        // The window may be hidden or reloaded; the run continues regardless and its result is
        // persisted by the backend.
        let _ = self.send(event);
    }
}

#[derive(Default)]
pub struct VecSink(pub Mutex<Vec<AgentEvent>>);

impl EventSink for VecSink {
    fn emit(&self, event: AgentEvent) {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(event);
    }
}

impl VecSink {
    pub fn events(&self) -> Vec<AgentEvent> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
    pub fn types(&self) -> Vec<&'static str> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().map(|e| e.payload.type_name()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_serialize_with_dotted_type_tags_and_camel_case() {
        let ev = AgentEvent {
            v: PROTOCOL_VERSION,
            seq: 3,
            run_id: "r".into(),
            conversation_id: "c".into(),
            at: 1,
            payload: AgentEventPayload::ToolFailed {
                result: None,
                tool_call_id: "t1".into(),
                kind: ToolFailureKind::Rejected,
                message: "no".into(),
            },
        };
        let v = serde_json::to_value(&ev).unwrap();
        assert_eq!(v["v"], 1);
        assert_eq!(v["runId"], "r");
        assert_eq!(v["payload"]["type"], "tool.failed");
        assert_eq!(v["payload"]["toolCallId"], "t1");
        assert_eq!(v["payload"]["kind"], "rejected");
    }

    #[test]
    fn every_payload_type_name_matches_its_serialized_tag() {
        let payloads = vec![
            AgentEventPayload::MessageDelta { text: "x".into() },
            AgentEventPayload::MessageCompleted { finish_reason: "stop".into() },
            AgentEventPayload::RunCancelled { parts: vec![] },
            AgentEventPayload::ToolStarted { tool_call_id: "t".into() },
        ];
        for p in payloads {
            let v = serde_json::to_value(&p).unwrap();
            assert_eq!(v["type"], p.type_name());
        }
    }
}
