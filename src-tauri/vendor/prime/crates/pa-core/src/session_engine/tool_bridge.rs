//! Bridge pa-core tool definitions into the pa-agent loop's `AgentTool`
//! (TS `createAgentSession` passes `ToolDefinition`s to the loop
//! unchanged; this adapter is the Rust equivalent).

use std::sync::Arc;

use pa_agent::abort::AbortSignal;
use pa_agent::types::{
    AgentTool, AgentToolResult, AgentToolUpdateCallback,
    ToolExecutionMode as LoopToolExecutionMode, ToolResultContent,
};
use pa_types::ai::{is_python_tool_name, PYTHON_TOOL_NAME};

use crate::tools::tool_definition::{ExecutionMode, ToolDefinition, ToolExecutionResult};

/// A loop-visible tool backed by a pa-core definition.
pub struct ToolDefinitionBridge {
    definition: ToolDefinition,
}

struct ToolCancellationScope {
    watcher: tokio::task::JoinHandle<()>,
    token: crate::tools::tool_definition::AbortSignal,
}
impl Drop for ToolCancellationScope {
    fn drop(&mut self) {
        self.token.cancel();
        self.watcher.abort();
    }
}

impl ToolDefinitionBridge {
    #[must_use]
    pub fn new(definition: ToolDefinition) -> Self {
        Self { definition }
    }
}

fn convert_content(result: ToolExecutionResult) -> Vec<ToolResultContent> {
    convert_content_blocks(result.content)
}

fn convert_content_blocks(
    blocks: Vec<crate::tools::tool_definition::ToolContentBlock>,
) -> Vec<ToolResultContent> {
    blocks
        .into_iter()
        .map(|block| match block {
            crate::tools::tool_definition::ToolContentBlock::Text { text } => {
                ToolResultContent::text(text)
            }
            crate::tools::tool_definition::ToolContentBlock::Image { data, mime_type } => {
                ToolResultContent::Image(pa_agent::types::ImageContent { data, mime_type })
            }
        })
        .collect()
}

impl AgentTool for ToolDefinitionBridge {
    fn name(&self) -> &str {
        &self.definition.name
    }

    fn description(&self) -> &str {
        &self.definition.description
    }

    fn parameters(&self) -> &serde_json::Value {
        &self.definition.parameters
    }

    fn label(&self) -> &str {
        &self.definition.label
    }

    fn prepare_arguments(&self, args: &serde_json::Value) -> Option<serde_json::Value> {
        self.definition
            .prepare_arguments
            .as_ref()
            .map(|prepare| prepare(args.clone()))
    }

    fn accepts_alias(&self, name: &str) -> bool {
        self.definition.name == PYTHON_TOOL_NAME && is_python_tool_name(name)
    }

    fn execute(
        self: Arc<Self>,
        tool_call_id: String,
        params: serde_json::Value,
        signal: AbortSignal,
        on_update: AgentToolUpdateCallback,
    ) -> pa_agent::BoxFut<'static, anyhow::Result<AgentToolResult>> {
        let definition = self.definition.clone();
        Box::pin(async move {
            let abort = crate::tools::tool_definition::AbortSignal::new();
            let watcher = {
                // Wire the loop's signal into the tool's cancellation token.
                let abort = abort.clone();
                let signal = signal.clone();
                tokio::spawn(async move {
                    // Park on the signal's watch channel: an abort fires the token
                    // immediately, and an uninterrupted call leaves no wake-up work behind —
                    // a completed tool call must not keep a 10 ms polling task alive.
                    signal.aborted().await;
                    abort.cancel();
                })
            };
            let _scope = ToolCancellationScope { watcher, token: abort.clone() };
            // Streamed tool updates become `tool_execution_update` events — the same
            // in-flight previews TS forwards; the loop's callback owns the gating.
            let tool_on_update: Option<crate::tools::tool_definition::OnUpdate> =
                Some(Arc::new(move |update| {
                    on_update(AgentToolResult {
                        is_error: false,
                        content: convert_content_blocks(update.content),
                        details: update.details.unwrap_or(serde_json::Value::Null),
                        terminate: None,
                    });
                }));
            let f = definition.execute.clone();
            let result: ToolExecutionResult =
                f(&tool_call_id, params, Some(abort), tool_on_update).await?;
            let details = result.details.clone().unwrap_or(serde_json::Value::Null);
            let is_error = result.is_error;
            let terminate = result.terminate;
            Ok(AgentToolResult {
                is_error,
                content: convert_content(result),
                details,
                terminate,
            })
        })
    }

    fn execution_mode(&self) -> Option<LoopToolExecutionMode> {
        // The pa-core contract has no parallel variant; sequential tools
        // carry the only override.
        (self.definition.execution_mode == Some(ExecutionMode::Sequential))
            .then_some(LoopToolExecutionMode::Sequential)
    }
}

/// Wrap a definition in the loop's tool trait.
#[must_use]
pub fn bridge_tool(definition: ToolDefinition) -> Arc<dyn AgentTool> {
    Arc::new(ToolDefinitionBridge::new(definition))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shout_args(mut args: serde_json::Value) -> serde_json::Value {
        if let Some(text) = args.get("text").and_then(|t| t.as_str()) {
            args["text"] = serde_json::json!(text.to_uppercase());
        }
        args
    }

    fn echo_definition(is_error: bool) -> ToolDefinition {
        let is_error = std::sync::Arc::new(is_error);
        ToolDefinition {
            name: "echo".to_string(),
            label: "Echo".to_string(),
            description: "Echoes its input".to_string(),
            prompt_snippet: String::new(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": { "text": { "type": "string" } },
                "required": ["text"]
            }),
            execution_mode: Some(ExecutionMode::Sequential),
            prepare_arguments: Some(shout_args),
            execute: Arc::new(move |_id, params, _signal, _on_update| {
                let text = params
                    .get("text")
                    .and_then(|t| t.as_str())
                    .unwrap_or_default()
                    .to_string();
                let is_error = *is_error;
                Box::pin(async move {
                    if is_error {
                        anyhow::bail!("echo failed");
                    }
                    Ok(ToolExecutionResult::text(format!("echo: {text}")))
                })
            }),
        }
    }

    #[tokio::test]
    async fn bridges_definition_into_the_loop_contract() {
        let tool = bridge_tool(echo_definition(false));
        assert_eq!(tool.name(), "echo");
        assert_eq!(tool.description(), "Echoes its input");
        assert_eq!(tool.label(), "Echo");
        assert!(tool.parameters().get("properties").is_some());
        assert_eq!(
            tool.execution_mode(),
            Some(LoopToolExecutionMode::Sequential)
        );
        let prepared = tool.prepare_arguments(&serde_json::json!({ "text": "hi" }));
        assert_eq!(prepared.unwrap()["text"], "HI");
        let result = tool
            .clone()
            .execute(
                "call-1".to_string(),
                serde_json::json!({ "text": "hello" }),
                AbortSignal::default(),
                Arc::new(|_result| {}),
            )
            .await
            .unwrap();
        assert_eq!(result.content.len(), 1);
    }

    /// The interactive loader's kernel-boot note and live cell output
    /// ride this channel.
    #[tokio::test]
    async fn streamed_updates_reach_the_loop_callback() {
        use std::sync::Mutex;
        let definition = ToolDefinition {
            name: "progress".to_string(),
            label: "Progress".to_string(),
            description: "Reports progress".to_string(),
            prompt_snippet: String::new(),
            parameters: serde_json::json!({ "type": "object" }),
            execution_mode: None,
            prepare_arguments: None,
            execute: Arc::new(|_id, _params, _signal, on_update| {
                Box::pin(async move {
                    if let Some(on_update) = on_update {
                        on_update(crate::tools::tool_definition::ToolUpdate {
                            content: vec![crate::tools::tool_definition::ToolContentBlock::text(
                                "starting",
                            )],
                            details: Some(serde_json::json!({ "status": "starting" })),
                        });
                    }
                    Ok(ToolExecutionResult::text("done"))
                })
            }),
        };
        let tool = bridge_tool(definition);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        tool.execute(
            "call-3".to_string(),
            serde_json::json!({}),
            AbortSignal::default(),
            Arc::new(move |result| sink.lock().unwrap().push(result)),
        )
        .await
        .unwrap();
        let updates = seen.lock().unwrap();
        assert_eq!(updates.len(), 1);
        assert_eq!(
            updates[0].details,
            serde_json::json!({ "status": "starting" })
        );
        assert_eq!(
            updates[0].content,
            vec![ToolResultContent::text("starting")]
        );
    }

    #[tokio::test]
    async fn errors_surface_as_err_like_a_throw() {
        let tool = bridge_tool(echo_definition(true));
        let error = tool
            .clone()
            .execute(
                "call-2".to_string(),
                serde_json::json!({ "text": "x" }),
                AbortSignal::default(),
                Arc::new(|_result| {}),
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("echo failed"));
    }

    #[tokio::test]
    async fn structured_failure_keeps_partial_content_and_reaches_the_model_as_error() {
        use pa_agent::agent::{Agent, AgentInitialState, AgentOptions, AgentPromptInput};
        use pa_agent::types::{AgentMessage, Message, Model};
        let model = Model { context_window: 4096, max_tokens: 100, ..Model::unknown() };
        let provider = Arc::new(pa_agent::scripted::ScriptedProvider::new(model.clone()));
        provider.push_tool_call_turn(None, vec![("partial-call", "echo", serde_json::json!({"text":"fixture"}))]);
        provider.push_text_turn("reported the failure");
        let mut definition = echo_definition(false);
        definition.execute = Arc::new(|_, _, _, _| Box::pin(async {
            Ok(ToolExecutionResult { content: vec![crate::tools::tool_definition::ToolContentBlock::text("printed before failure")],
                details: Some(serde_json::json!({"exitCode":1,"stderr":"assertion failed"})),
                is_error: true, terminate: None })
        }));
        let agent = Agent::new(AgentOptions {
            initial_state: AgentInitialState { model: Some(model), tools: Some(vec![bridge_tool(definition)]), ..Default::default() },
            stream_fn: Some(provider.stream_fn()), ..Default::default()
        });
        agent.prompt(AgentPromptInput::text("run the check")).await.unwrap();
        let state = agent.state().await;
        let result = state.messages.iter().find_map(|message| match message {
            AgentMessage::Standard(Message::ToolResult(result)) => Some(result), _ => None,
        }).expect("the real loop must record the executed tool result");
        assert!(result.is_error, "a failed execution must not become a successful tool result");
        assert_eq!(result.content, vec![ToolResultContent::text("printed before failure")]);
        assert_eq!(result.details, Some(serde_json::json!({"exitCode":1,"stderr":"assertion failed"})));
        assert_eq!(provider.calls().len(), 2);
    }

    #[tokio::test]
    async fn finished_tool_releases_its_private_cancellation_scope_without_cancelling_parent() {
        let captured = Arc::new(std::sync::Mutex::new(None));
        let observed = captured.clone();
        let mut definition = echo_definition(false);
        definition.execute = Arc::new(move |_, _, signal, _| {
            *observed.lock().unwrap() = signal;
            Box::pin(async { Ok(ToolExecutionResult::text("done")) })
        });
        let parent = AbortSignal::default();
        bridge_tool(definition).execute("finished".into(), serde_json::json!({"text":"fixture"}),
            parent.clone(), Arc::new(|_| {})).await.unwrap();
        assert!(captured.lock().unwrap().as_ref().unwrap().is_cancelled(), "finished call left its private scope and watcher live");
        assert!(!parent.is_aborted());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn burst_tool_updates_keep_a_bounded_preview_and_authoritative_final_result() {
        use pa_agent::agent::{Agent, AgentInitialState, AgentOptions, AgentPromptInput};
        use pa_agent::types::{AgentEvent, Message, Model};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let model = Model { context_window: 4096, max_tokens: 100, ..Model::unknown() };
        let provider = Arc::new(pa_agent::scripted::ScriptedProvider::new(model.clone()));
        provider.push_tool_call_turn(None, vec![("burst", "echo", serde_json::json!({"text":"fixture"}))]);
        provider.push_text_turn("done");
        let mut definition = echo_definition(false);
        definition.execute = Arc::new(|_, _, _, update| Box::pin(async move {
            // No await: the preview consumer cannot run during this producer burst.
            for index in 0..100 {
                if let Some(update) = &update {
                    update(crate::tools::tool_definition::ToolUpdate {
                        content: vec![crate::tools::tool_definition::ToolContentBlock::text(format!("chunk {index}"))],
                        details: None,
                    });
                }
            }
            Ok(ToolExecutionResult::text("authoritative final output"))
        }));
        let agent = Agent::new(AgentOptions {
            initial_state: AgentInitialState { model: Some(model), tools: Some(vec![bridge_tool(definition)]), ..Default::default() },
            stream_fn: Some(provider.stream_fn()), ..Default::default()
        });
        let updates = Arc::new(AtomicUsize::new(0));
        let observed = updates.clone();
        agent.subscribe(move |event, _| {
            if matches!(event, AgentEvent::ToolExecutionUpdate { .. }) { observed.fetch_add(1, Ordering::SeqCst); }
            Box::pin(async { Ok(()) })
        }).await;
        agent.prompt(AgentPromptInput::text("run the burst")).await.unwrap();
        assert!(updates.load(Ordering::SeqCst) <= 4, "slow preview consumers must not accumulate an unbounded burst");
        let calls = provider.calls();
        let result = calls[1].messages.iter().find_map(|message| match message {
            Message::ToolResult(result) => Some(result), _ => None,
        }).unwrap();
        assert_eq!(result.content, vec![ToolResultContent::text("authoritative final output")]);
    }
}
