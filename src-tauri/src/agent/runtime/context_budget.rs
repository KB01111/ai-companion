//! Local estimates and request-only trimming. Stored and Rig canonical history stay intact.
use rig_core::message::{Message, UserContent};

/// UTF-8 bytes penalize non-Latin text; a 25% margin and framing allowance are added below.
pub fn estimate(text: &str) -> u64 {
    (text.len() as u64).div_ceil(3) + text.chars().filter(|c| !c.is_ascii()).count() as u64
}

fn message_tokens(message: &Message) -> u64 {
    estimate(&serde_json::to_string(message).expect("Rig messages serialize")) + 12
}

pub fn capacity(explicit: Option<u32>, metadata: Option<u32>) -> (u64, bool) {
    let known = explicit.or(metadata).filter(|v| *v > 0);
    (u64::from(known.unwrap_or(4096)), known.is_none())
}

pub fn bounded(
    history: &[Message],
    prompt: &Message,
    original: usize,
    fixed: u64,
    capacity: u64,
    output: u64,
) -> Result<(Vec<Message>, usize, u64), String> {
    // The original history length is fixed at run start. Later User(ToolResult) messages
    // belong to the current request and can never become removable old turns.
    let original = original.min(history.len());
    let mut starts = vec![0];
    starts.extend((1..original).filter(|&i| matches!(&history[i], Message::User { content } if content.iter().any(|c| !matches!(c, UserContent::ToolResult(_))))));
    if original > 0 {
        starts.push(original);
    }
    let mut input = fixed + message_tokens(prompt) + history.iter().map(message_tokens).sum::<u64>();
    let mut previous = 0;
    for start in starts {
        input -= history[previous..start].iter().map(message_tokens).sum::<u64>();
        previous = start;
        let total = input.saturating_add(input.div_ceil(4)).saturating_add(128).saturating_add(output);
        if total <= capacity {
            return Ok((history[start..].to_vec(), start, total));
        }
    }
    Err(format!("The current request and its tool results exceed the {capacity}-token context window (including {output} output tokens). Shorten the request or app context, reduce max output tokens, or set a larger supported context window in model Parameters."))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn omits_complete_old_turns_without_mutating_history() {
        let history = vec![
            Message::user("old".repeat(4000)),
            Message::assistant("answer"),
            Message::user("recent"),
            Message::assistant("answer"),
        ];
        let (sent, omitted, total) = bounded(&history, &Message::user("current"), 4, 100, 4096, 1024).unwrap();
        assert_eq!(omitted, 2);
        assert_eq!(sent, history[2..]);
        assert_eq!(history.len(), 4);
        assert!(total <= 4096);
    }
    #[test]
    fn rejects_oversize_unicode_current_request() {
        assert!(bounded(&[], &Message::user("界😀".repeat(4000)), 0, 100, 4096, 1024)
            .unwrap_err()
            .contains("context window"));
    }
    #[test]
    fn never_trims_current_request_on_later_rounds() {
        let history = vec![
            Message::user("old".repeat(4000)),
            Message::assistant("done"),
            Message::user("current".repeat(4000)),
            Message::assistant("tool call"),
        ];
        assert!(bounded(&history, &Message::user("tool result"), 2, 100, 4096, 1024).is_err());
    }
    #[test]
    fn capacity_precedence_and_unknown_fallback() {
        assert_eq!(capacity(Some(8192), Some(32768)), (8192, false));
        assert_eq!(capacity(None, Some(32768)), (32768, false));
        assert_eq!(capacity(None, None), (4096, true));
    }
    #[test]
    fn fallback_fits_normal_request_with_all_native_tool_schemas() {
        use crate::agent::tools::{
            sandbox::{SandboxPrefs, SandboxTool, UnavailableBackend},
            ToolRegistry,
        };
        use std::sync::Arc;
        let tools = ToolRegistry::builtin().with(Arc::new(SandboxTool::new(
            Arc::new(UnavailableBackend),
            Arc::new(|| SandboxPrefs {
                enabled: true,
                backend: crate::settings::SandboxBackendChoice::ProcessContainer,
            }),
            std::env::temp_dir(),
        )));
        let definitions = tools
            .all()
            .iter()
            .map(|t| {
                let s = t.spec();
                estimate(
                    &serde_json::json!({"name":s.name,"description":s.description,"parameters":s.input_schema})
                        .to_string(),
                ) + 16
            })
            .sum::<u64>();
        let extras: serde_json::Value =
            serde_json::from_str(include_str!("../../../../tests/companion-context.fixture.json")).unwrap();
        let frontend: Vec<super::super::frontend::FrontendToolSpec> =
            serde_json::from_value(extras["tools"].clone()).unwrap();
        let context: Vec<super::super::frontend::ContextItem> =
            serde_json::from_value(extras["context"].clone()).unwrap();
        let definitions = definitions
            + frontend
                .iter()
                .map(|s| {
                    estimate(
                        &serde_json::json!({"name":s.name,"description":s.description,"parameters":s.parameters})
                            .to_string(),
                    ) + 16
                })
                .sum::<u64>();
        let mut system = super::super::history::system_prompt(None, Some("C:\\workspace"), true);
        system.push_str(&super::super::frontend::context_prompt(&context).unwrap());
        system.push_str(&super::super::frontend::tools_prompt(&frontend).unwrap());
        let (_, _, total) = bounded(
            &[],
            &Message::user("Please read the README and explain this project."),
            0,
            estimate(&system) + definitions,
            4096,
            1024,
        )
        .unwrap();
        assert!(total <= 4096);
    }
    #[test]
    fn old_tool_exchanges_are_indivisible_and_current_results_cannot_be_trimmed() {
        use rig_core::message::{
            AssistantContent, AssistantMessage, ToolCall, ToolFunction, ToolName, ToolResultContent,
        };
        let call = ToolCall::from_wire(
            "call1",
            ToolFunction::new(ToolName::new("read_text_file").unwrap(), serde_json::json!({})),
        );
        let assistant = Message::Assistant(AssistantMessage::new(vec![AssistantContent::ToolCall(call.clone())]));
        let result = Message::tool_results(vec![call.result(vec![ToolResultContent::text("x".repeat(12000))])]);
        let old = vec![Message::user("old request"), assistant.clone(), result.clone(), Message::assistant("done")];
        let (sent, omitted, _) = bounded(&old, &Message::user("new request"), 4, 100, 4096, 1024).unwrap();
        assert!(sent.is_empty());
        assert_eq!(omitted, 4);
        let mut later = old.clone();
        later.extend([Message::user("current request"), assistant]);
        assert!(bounded(&later, &result, 4, 100, 4096, 1024).is_err());
    }
}
