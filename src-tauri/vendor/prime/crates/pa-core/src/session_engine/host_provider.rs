//! An execution-owned host boundary below every embedded model call. No global registry.
use pa_agent::stream::{LlmContext, ModelStream, StreamFn, StreamRequestOptions};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallPurpose {
    Main,
    SideQuestion,
    Compaction,
    BranchSummary,
    Refinement,
    Auxiliary,
}

pub trait HostProvider: Send + Sync {
    fn stream(
        &self,
        purpose: CallPurpose,
        model: pa_agent::types::Model,
        context: LlmContext,
        options: StreamRequestOptions,
    ) -> pa_agent::BoxFut<'static, anyhow::Result<Box<dyn ModelStream>>>;
}

pub fn stream_fn(provider: Arc<dyn HostProvider>, purpose: CallPurpose) -> StreamFn {
    Arc::new(move |model, context, options| provider.stream(purpose, model, context, options))
}

/// Auxiliary calls use the same stream as the main loop, retaining the authoritative terminal
/// message and live summary deltas. Dropping this future drops the host stream as well.
pub async fn complete(
    provider: Option<&Arc<dyn HostProvider>>,
    purpose: CallPurpose,
    model: &pa_types::ai::Model,
    context: pa_types::ai::Context,
    options: pa_ai::types::SimpleStreamOptions,
    on_delta: Option<super::compaction_exec::SummaryDeltaSink>,
) -> anyhow::Result<pa_types::ai::AssistantMessage> {
    let provider = provider.ok_or_else(|| anyhow::anyhow!("host provider is required"))?;
    let convert =
        |value: serde_json::Value| serde_json::from_value(value).map_err(anyhow::Error::from);
    let model = serde_json::from_value(serde_json::to_value(model)?)?;
    let context = LlmContext {
        system_prompt: context.system_prompt,
        messages: context
            .messages
            .into_iter()
            .map(|m| convert(serde_json::to_value(m)?))
            .collect::<anyhow::Result<_>>()?,
        tools: context
            .tools
            .unwrap_or_default()
            .into_iter()
            .map(|t| serde_json::from_value(serde_json::to_value(t)?).map_err(anyhow::Error::from))
            .collect::<anyhow::Result<_>>()?,
    };
    let cancel = options.base.signal.clone().unwrap_or_default();
    let request = StreamRequestOptions {
        max_tokens: options.base.max_tokens,
        temperature: options.base.temperature,
        // Keys, endpoint headers, payload hooks, and model routing are never borrowed from Prime.
        ..Default::default()
    };
    let mut stream = tokio::select! {
        biased;
        _ = cancel.cancelled() => anyhow::bail!("host provider request cancelled"),
        stream = provider.stream(purpose, model, context, request) => stream?,
    };
    loop {
        let event = tokio::select! {
            biased;
            _ = cancel.cancelled() => { stream.close(); anyhow::bail!("host provider request cancelled"); },
            event = stream.next_event() => event,
        };
        let Some(event) = event else { break };
        if let pa_agent::stream::AssistantMessageEvent::TextDelta { delta, .. } = &event {
            if let Some(sink) = &on_delta {
                sink(delta);
            }
        }
        if let Some(message) = event.terminal_message() {
            return Ok(serde_json::from_value(serde_json::to_value(message)?)?);
        }
    }
    anyhow::bail!("host provider stream ended without an authoritative terminal message")
}
