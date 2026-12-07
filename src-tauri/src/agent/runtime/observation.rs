//! Passive projections are reduced from events, never from the driver's independently updated
//! parts. The content and sequence therefore describe exactly the same point in the stream.
use super::StartRunRequest;
use crate::{
    agent::events::{AgentEvent, AgentEventPayload, EventSink, RuntimeProgress},
    storage::models::{MessagePart, Usage},
};
use serde::Serialize;
use specta::Type;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ActiveRunSnapshot {
    pub run_id: String,
    pub conversation_id: String,
    pub owner_window: String,
    pub assistant_message_id: String,
    pub user_message_id: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub last_seq: Option<u32>,
    pub parts: Vec<MessagePart>,
    pub approvals: Vec<AgentEventPayload>,
    pub context: Option<AgentEventPayload>,
    pub runtime: Option<RuntimeProgress>,
    pub usage: Option<Usage>,
    pub terminal: Option<AgentEventPayload>,
}

impl ActiveRunSnapshot {
    fn apply(&mut self, event: &AgentEvent) {
        use AgentEventPayload::*;
        match &event.payload {
            RunStarted { provider, model, .. } => {
                self.provider = Some(provider.clone());
                self.model = Some(model.clone());
            }
            MessageDelta { text } => match self.parts.last_mut() {
                Some(MessagePart::Text { text: current }) => current.push_str(text),
                _ => self.parts.push(MessagePart::Text { text: text.clone() }),
            },
            ToolProposed { tool_call_id, tool_name, args, args_text } => self.parts.push(MessagePart::ToolCall {
                tool_call_id: tool_call_id.clone(),
                tool_name: tool_name.clone(),
                args: args.clone(),
                args_text: args_text.clone(),
                result: None,
                is_error: false,
            }),
            ToolApprovalRequired { .. } => self.approvals.push(event.payload.clone()),
            ToolStarted { tool_call_id } | ToolCompleted { tool_call_id, .. } | ToolFailed { tool_call_id, .. } => {
                self.approvals
                    .retain(|p| !matches!(p, ToolApprovalRequired { tool_call_id: id, .. } if id == tool_call_id));
                for part in &mut self.parts {
                    if let MessagePart::ToolCall { tool_call_id: id, result, is_error, .. } = part {
                        if id == tool_call_id {
                            match &event.payload {
                                ToolCompleted { result: value, .. } => *result = Some(value.clone()),
                                ToolFailed { message, result: value, .. } => {
                                    *result =
                                        Some(value.clone().unwrap_or_else(|| serde_json::json!({"error": message})));
                                    *is_error = true;
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            ContextUpdated { .. } => self.context = Some(event.payload.clone()),
            RuntimeUpdated { runtime } => self.runtime = Some(runtime.clone()),
            UsageUpdated { usage } => self.usage = Some(usage.clone()),
            RunCompleted { parts, .. }
            | RunCancelled { parts }
            | RunFailed { parts, .. }
            | RunUnsaved { parts, .. } => {
                self.parts = parts.clone();
                self.approvals.clear();
                self.terminal = Some(event.payload.clone());
            }
            _ => {}
        }
        self.last_seq = Some(event.seq);
    }
}

pub struct ObservationSink {
    sink: Arc<dyn EventSink>,
    snapshots: Arc<Mutex<HashMap<String, ActiveRunSnapshot>>>,
}

impl ObservationSink {
    pub fn new(
        req: &StartRunRequest,
        owner: &str,
        sink: Arc<dyn EventSink>,
        snapshots: Arc<Mutex<HashMap<String, ActiveRunSnapshot>>>,
    ) -> Self {
        {
            let mut all = snapshots.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            // Only active projections are retained. Terminal events carry the authoritative answer;
            // a later attachment loads the committed history (or retained unsaved answer).
            all.insert(
                req.run_id.clone(),
                ActiveRunSnapshot {
                    run_id: req.run_id.clone(),
                    conversation_id: req.conversation_id.clone(),
                    owner_window: owner.into(),
                    assistant_message_id: req.assistant_message_id.clone(),
                    user_message_id: req.user_message.id.clone(),
                    provider: None,
                    model: None,
                    last_seq: None,
                    parts: vec![],
                    approvals: vec![],
                    context: None,
                    runtime: None,
                    usage: None,
                    terminal: None,
                },
            );
        }
        Self { sink, snapshots }
    }
}

impl EventSink for ObservationSink {
    fn emit(&self, event: AgentEvent) {
        {
            let mut all = self.snapshots.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(snapshot) = all.get_mut(&event.run_id) {
                snapshot.apply(&event);
            }
            if event.payload.is_terminal() {
                all.remove(&event.run_id);
            }
        }
        self.sink.emit(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{
        events::{VecSink, PROTOCOL_VERSION},
        runtime::UserMessageInput,
    };
    #[test]
    fn projection_content_and_sequence_advance_together_and_terminal_is_authoritative() {
        let snapshots = Arc::new(Mutex::new(HashMap::new()));
        let request = StartRunRequest {
            run_id: "r".into(),
            conversation_id: "c".into(),
            assistant_message_id: "a".into(),
            user_message: UserMessageInput { parts: None, id: "u".into(), parent_id: None, text: "hello".into() },
            frontend_tools: vec![],
            context: vec![],
        };
        let sink = ObservationSink::new(&request, "companion", Arc::new(VecSink::default()), snapshots.clone());
        let event = |seq, payload| AgentEvent {
            v: PROTOCOL_VERSION,
            seq,
            run_id: "r".into(),
            conversation_id: "c".into(),
            at: 0,
            payload,
        };
        sink.emit(event(0, AgentEventPayload::MessageDelta { text: "a".into() }));
        let snapshot = snapshots.lock().unwrap()["r"].clone();
        assert_eq!(snapshot.last_seq, Some(0));
        assert_eq!(serde_json::to_value(&snapshot.parts).unwrap(), serde_json::json!([{"type":"text","text":"a"}]));
        assert_eq!(snapshot.owner_window, "companion");
        let mut snapshot = snapshot;
        snapshot.apply(&event(
            1,
            AgentEventPayload::RunCancelled { parts: vec![MessagePart::Text { text: "authoritative".into() }] },
        ));
        assert_eq!(
            serde_json::to_value(snapshot.parts).unwrap(),
            serde_json::json!([{"type":"text","text":"authoritative"}])
        );
        assert!(snapshot.terminal.is_some());
    }
    #[test]
    fn runtime_projection_keeps_child_progress_separate_from_answer_parts() {
        let mut snapshot = ActiveRunSnapshot {
            run_id: "r".into(),
            conversation_id: "c".into(),
            owner_window: "main".into(),
            assistant_message_id: "a".into(),
            user_message_id: "u".into(),
            provider: None,
            model: None,
            last_seq: None,
            parts: vec![MessagePart::Text { text: "Answer".into() }],
            approvals: vec![],
            context: None,
            runtime: None,
            usage: None,
            terminal: None,
        };
        snapshot.apply(&AgentEvent {
            v: PROTOCOL_VERSION,
            seq: 9,
            run_id: "r".into(),
            conversation_id: "c".into(),
            at: 0,
            payload: AgentEventPayload::RuntimeUpdated {
                runtime: RuntimeProgress {
                    engine: "prime".into(),
                    profile_id: "coding".into(),
                    phase: crate::agent::events::RuntimePhase::Running,
                    subagents: vec![crate::agent::events::SubagentProgress {
                        id: "child".into(),
                        parent_id: None,
                        name: "Tests".into(),
                        status: "running".into(),
                        note: Some("Checking".into()),
                        duration_ms: None,
                    }],
                },
            },
        });
        assert_eq!(snapshot.last_seq, Some(9));
        assert_eq!(snapshot.runtime.unwrap().subagents[0].name, "Tests");
        assert_eq!(serde_json::to_value(snapshot.parts).unwrap(), serde_json::json!([{"type":"text","text":"Answer"}]));
        assert!(snapshot.terminal.is_none());
    }
}
