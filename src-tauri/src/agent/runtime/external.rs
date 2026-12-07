//! Runs whose agent loop is owned by an external harness (Pi Durable, in the webview).
//!
//! The harness decides *when* to ask the model again, *which* tool calls to run and *when* the run
//! is over, and it checkpoints that loop durably. Everything that needs trust stays here:
//!
//! * the **provider call** (keys are read from the keyring and never leave Rust, requests go
//!   through the provider guard, the context budget and the retry policy),
//! * **tool execution** (the same two-phase prepare → approve → execute pipeline, sandbox, audit
//!   and approval events the Rig loop uses),
//! * **history**: the in-flight assistant message is Rust's [`RunShared`] state, so the model
//!   context of every turn is rebuilt from what Rust itself recorded, and the final turn is
//!   persisted by [`RunTask::finish`] exactly like a Rig run. The harness only receives plain data
//!   (text, tool calls, results) and sends back decisions.
//!
//! Events keep flowing over the run's normal sink, so the UI, notifications and observation
//! snapshots cannot tell which harness drives the loop.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use futures_util::StreamExt;
use rig_core::{
    completion::{CompletionRequest, Effort, ToolDefinition},
    message::{AssistantContent, ToolName},
    streaming::{Item, StreamEvent},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use specta::Type;
use tokio::sync::watch;

use super::{
    context_budget, finish_label, history, reasoning, AgentEventPayload, AgentRuntime, EventSink, MessagePart, Outcome,
    RunDriver, RunTask, StartRunRequest, ToolFailureKind,
};
use crate::{
    agent::providers::{guard::GuardError, ProviderError, ProviderErrorKind},
    error::{AppError, AppResult},
    security::redact::redact,
    settings::AgentHarness,
};

/// One tool the harness may offer the model. Interface tools run in the webview but are still
/// executed through [`AgentRuntime::harness_tool`], which waits for the UI's answer.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    pub interface: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessRunInfo {
    pub provider: String,
    pub model: String,
    pub tools: Vec<HarnessToolSpec>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

/// What one model turn produced. The text was already streamed to the UI as `message.delta`.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessTurn {
    pub finish_reason: String,
    pub text: String,
    pub tool_calls: Vec<HarnessToolCall>,
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessToolResult {
    pub is_error: bool,
    /// The text the model should see, already bounded.
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum HarnessOutcomeKind {
    Completed,
    Cancelled,
    Failed,
}

/// How the harness says the run ended.
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessOutcome {
    pub kind: HarnessOutcomeKind,
    pub finish_reason: Option<String>,
    pub message: Option<String>,
}

/// Rust-side state of a run a harness drives. Registered at admission, ready once the run's
/// context was prepared.
pub(super) struct ExternalRun {
    ready: watch::Sender<Option<Arc<RunTask>>>,
    /// The provider guard admits a run once; later turns only go through `attempt`.
    admitted: AtomicBool,
    /// Set by whoever ends the run first (the harness, or the cancel backstop).
    ending: AtomicBool,
    /// Retain the existing sequential harness contract; the broker receives explicit IDs.
    tool_slot: tokio::sync::Mutex<()>,
    /// Turns never overlap either: each one reads what the previous turn recorded.
    turn_slot: tokio::sync::Mutex<()>,
}

impl ExternalRun {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            ready: watch::channel(None).0,
            admitted: AtomicBool::new(false),
            ending: AtomicBool::new(false),
            tool_slot: tokio::sync::Mutex::new(()),
            turn_slot: tokio::sync::Mutex::new(()),
        })
    }

    async fn task(&self) -> AppResult<Arc<RunTask>> {
        let mut rx = self.ready.subscribe();
        loop {
            if let Some(task) = rx.borrow_and_update().clone() {
                return Ok(task);
            }
            rx.changed().await.map_err(|_| AppError::NotFound("This run is no longer active.".into()))?;
        }
    }
}

/// Grace period for a harness to report the end of a cancelled run before Rust ends it.
const FINISH_GRACE: std::time::Duration = std::time::Duration::from_secs(10);

impl AgentRuntime {
    /// Start a run the given harness drives. `seed` carries the parts a previous attempt of the
    /// same assistant message already produced, so a run recovered after a restart continues with
    /// the context it had instead of starting over.
    pub async fn start_harness_run(
        &self,
        req: StartRunRequest,
        sink: Arc<dyn EventSink>,
        owner: &str,
        harness: AgentHarness,
        seed: Vec<MessagePart>,
    ) -> AppResult<()> {
        match harness {
            AgentHarness::Rig => self.start_run_owned(req, sink, owner).await,
            AgentHarness::PiDurable => {
                #[cfg(all(windows, feature = "prime-runtime"))]
                if self.native_prime_available() {
                    return Err(AppError::Security("Legacy interrupted runs are available for inspection. Continuing starts a fresh Prime run without replaying prior actions.".into()));
                }
                for part in &seed {
                    if !matches!(part, MessagePart::Text { .. } | MessagePart::ToolCall { .. }) {
                        return Err(AppError::InvalidInput("Only text and tool calls can seed a run.".into()));
                    }
                }
                self.start_run_inner(req, sink, owner, None, RunDriver::Pi(seed)).await
            }
        }
    }

    fn external_run(&self, run_id: &str) -> AppResult<Arc<ExternalRun>> {
        self.inner
            .external
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(run_id)
            .cloned()
            .ok_or_else(|| AppError::NotFound("This run is no longer active.".into()))
    }

    /// The tools the harness may offer for this run and the model it will talk to.
    pub async fn harness_run_info(&self, run_id: &str) -> AppResult<HarnessRunInfo> {
        let task = self.external_run(run_id)?.task().await?;
        Ok(task.harness_info())
    }

    /// Run ONE model turn: stream it to the UI, record it, and return what the harness needs to
    /// decide what to do next.
    pub async fn harness_turn(&self, run_id: &str) -> AppResult<HarnessTurn> {
        let run = self.external_run(run_id)?;
        let task = run.task().await?;
        let _turn = run.turn_slot.lock().await;
        task.harness_turn(&run).await
    }

    /// Run ONE tool call through the approval gate, sandbox and audit trail. The call must be one the
    /// model made in this run; its recorded arguments are used (`_args` is only kept for the wire shape). A tool that is
    /// denied, rejected, expired, cancelled or fails is reported as an error result for the model;
    /// only an unknown run is an error of this call.
    pub async fn harness_tool(
        &self,
        run_id: &str,
        call_id: &str,
        name: &str,
        _args: Value,
    ) -> AppResult<HarnessToolResult> {
        let run = self.external_run(run_id)?;
        let task = run.task().await?;
        let _slot = run.tool_slot.lock().await;
        task.harness_tool(call_id, name).await
    }

    /// End the run: persist the finished turn into history and emit the terminal event.
    pub async fn harness_finish(&self, run_id: &str, outcome: HarnessOutcome) -> AppResult<()> {
        let run = self.external_run(run_id)?;
        let task = run.task().await?;
        if run.ending.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let outcome = match outcome.kind {
            HarnessOutcomeKind::Completed => {
                Outcome::Completed { finish: outcome.finish_reason.unwrap_or_else(|| "stop".into()) }
            }
            HarnessOutcomeKind::Cancelled => Outcome::Cancelled,
            HarnessOutcomeKind::Failed => Outcome::Failed(AppError::Internal(
                outcome.message.filter(|m| !m.trim().is_empty()).unwrap_or_else(|| "The agent harness failed.".into()),
            )),
        };
        task.finish(outcome).await;
        Ok(())
    }
}

impl RunTask {
    /// Entry point of a harness-driven run, spawned instead of [`RunTask::execute`].
    pub(super) async fn execute_external(mut self, run: Arc<ExternalRun>, seed: Vec<MessagePart>, harness: &str) {
        self.registered_tools = self.collect_native_tools();
        let s = self.shared.clone();
        s.emit(AgentEventPayload::RunStarted {
            assistant_message_id: s.assistant_id.clone(),
            user_message_id: s.user_id.clone(),
            provider: s.provider.clone(),
            model: s.model_name.clone(),
        });
        {
            let (run_id, harness) = (s.run_id.clone(), harness.to_string());
            // Best effort: the audit trail names the harness that ran, but a failed note must not
            // stop the run.
            let _ =
                s.db.call(move |c| {
                    crate::storage::audit::log(c, "run.harness", Some(&run_id), None, json!({ "harness": harness }))
                })
                .await;
        }
        s.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).parts.extend(seed);
        let prepared = self.prepare_context().await;
        let task = Arc::new(self);
        run.ready.send_replace(Some(task.clone()));
        match prepared {
            Ok(()) => {}
            Err(error) => {
                // Claim the ending first: the harness may already be calling `harness_finish`.
                if !run.ending.swap(true, Ordering::SeqCst) {
                    let outcome = if s.token.is_cancelled() { Outcome::Cancelled } else { Outcome::Failed(error) };
                    task.finish(outcome).await;
                }
                return;
            }
        }
        // Backstop: a cancelled run whose harness never reports back (window closed, crashed)
        // must not hold the app open.
        s.token.cancelled().await;
        tokio::time::sleep(FINISH_GRACE).await;
        if !run.ending.swap(true, Ordering::SeqCst) {
            task.finish(Outcome::Cancelled).await;
        }
    }

    fn harness_info(&self) -> HarnessRunInfo {
        let native = self.registered_tools.iter().map(|tool| {
            let spec = tool.spec();
            HarnessToolSpec {
                name: tool.name().to_string(),
                description: tool.description().to_string(),
                parameters: spec.input_schema.clone(),
                interface: false,
            }
        });
        let interface = self.frontend_tools.iter().map(|spec| HarnessToolSpec {
            name: spec.name.clone(),
            description: spec.description.clone(),
            parameters: spec.parameters.clone(),
            interface: true,
        });
        HarnessRunInfo {
            provider: self.shared.provider.clone(),
            model: self.shared.model_name.clone(),
            tools: native.chain(interface).collect(),
        }
    }

    /// The model messages this run produced so far, rebuilt from what Rust recorded.
    fn run_messages(&self) -> Vec<rig_core::message::Message> {
        let produced: Vec<MessagePart> = self
            .shared
            .parts()
            .into_iter()
            .filter(|p| matches!(p, MessagePart::Text { .. } | MessagePart::ToolCall { .. }))
            .collect();
        history::expand_assistant(&produced)
    }

    fn tool_definitions(&self) -> Vec<ToolDefinition> {
        let native = self.registered_tools.iter().filter_map(|tool| {
            let name = ToolName::new(tool.name().to_string()).ok()?;
            Some(ToolDefinition::new(name, tool.description().to_string(), tool.spec().input_schema.clone()))
        });
        let interface = self.frontend_tools.iter().filter_map(|spec| {
            let name = ToolName::new(spec.name.clone()).ok()?;
            Some(ToolDefinition::new(name, spec.description.clone(), spec.parameters.clone()))
        });
        native.chain(interface).collect()
    }

    async fn harness_turn(&self, run: &ExternalRun) -> AppResult<HarnessTurn> {
        let s = &self.shared;
        if s.token.is_cancelled() {
            return Err(ProviderError::new(ProviderErrorKind::Cancelled, "The run was cancelled.").into());
        }
        let cfg = s.inner.config.clone();
        let (capacity, fallback) = self.budget_capacity();
        let output = u64::from(self.settings.max_output_tokens.unwrap_or(1024));

        let mut all = self.history.clone();
        all.push(self.prompt.clone());
        all.extend(self.run_messages());
        let (prompt, earlier) = all.split_last().ok_or_else(|| AppError::Internal("Empty model context.".into()))?;
        let (bounded, omitted, estimate) = context_budget::bounded_for_model(
            earlier,
            prompt,
            self.history.len(),
            self.fixed_tokens(),
            capacity,
            output,
            &s.model_name,
        )
        .map_err(AppError::InvalidInput)?;
        s.emit(AgentEventPayload::ContextUpdated {
            context_window: capacity,
            fallback,
            omitted_messages: self.summarized_messages + omitted,
            runtime_notice: None,
        });
        let guard = &s.inner.guard;
        if !run.admitted.swap(true, Ordering::SeqCst) {
            guard.admit(self.provider_id, estimate).map_err(AppError::from)?;
        }

        let request = || -> AppResult<CompletionRequest> {
            let mut request = CompletionRequest::new(prompt.clone())
                .messages(bounded.clone())
                .preamble(self.system.clone())
                .tools(self.tool_definitions())
                .max_tokens(output);
            if let Some(t) = self.settings.temperature {
                request = request.temperature(f64::from(t));
            }
            if let Some(reasoning) = &self.reasoning {
                request = request.reasoning(match reasoning.as_str() {
                    "low" => Effort::Low,
                    "medium" => Effort::Medium,
                    "high" => Effort::High,
                    _ => return Err(AppError::InvalidInput("Unsupported reasoning control.".into())),
                });
            }
            Ok(request)
        };

        let mut attempt = 0u32;
        loop {
            let produced = AtomicBool::new(false);
            let result = guard
                .attempt(self.provider_id, || async {
                    let request = request()?;
                    self.stream_turn(request, &produced).await
                })
                .await;
            let err = match result {
                Ok(turn) => return Ok(turn),
                Err(GuardError::Refused(refused)) => return Err(refused.into()),
                Err(GuardError::Failed(err)) => err,
            };
            let retryable = matches!(&err, AppError::Provider(p) if p.retryable());
            if !retryable || attempt >= cfg.max_retries || produced.load(Ordering::SeqCst) {
                return Err(err);
            }
            let delay = match &err {
                AppError::Provider(p) => p.retry_after().map(|d| d.min(std::time::Duration::from_secs(20))),
                _ => None,
            }
            .unwrap_or(cfg.retry_base_delay * 2u32.pow(attempt));
            if !s.conversation_id.starts_with("temporary-") {
                tracing::warn!(attempt, ?delay, "provider request failed, retrying: {}", redact(&err.to_string()));
            }
            attempt += 1;
            tokio::select! {
                biased;
                _ = s.token.cancelled() => {
                    return Err(ProviderError::new(ProviderErrorKind::Cancelled, "The run was cancelled.").into())
                }
                _ = tokio::time::sleep(delay) => {}
            }
        }
    }

    /// One provider request, streamed to the UI and recorded in the run's parts.
    async fn stream_turn(&self, request: CompletionRequest, produced: &AtomicBool) -> AppResult<HarnessTurn> {
        let s = &self.shared;
        let idle = s.inner.config.idle_timeout;
        let mut stream = Box::pin(self.model.stream(request).map_err(|e| ProviderError::from_rig(&e))?);
        let mut text = String::new();
        let mut calls: Vec<HarnessToolCall> = Vec::new();
        loop {
            let next = tokio::select! {
                biased;
                // Returning drops the stream, which aborts the provider request.
                _ = s.token.cancelled() => {
                    return Err(ProviderError::new(ProviderErrorKind::Cancelled, "The run was cancelled.").into())
                }
                r = tokio::time::timeout(idle, stream.next()) => r,
            };
            let item = match next {
                Ok(Some(Ok(item))) => item,
                Ok(Some(Err(e))) => return Err(ProviderError::from_rig(&e).into()),
                Ok(None) => break,
                Err(_) => {
                    return Err(ProviderError::new(ProviderErrorKind::Timeout, "The model stopped responding.").into());
                }
            };
            let Item::Event(event) = item else { continue };
            match event {
                StreamEvent::Text { text: delta, .. } if !delta.is_empty() => {
                    produced.store(true, Ordering::SeqCst);
                    text.push_str(&delta);
                    s.push_text(&delta);
                    s.emit(AgentEventPayload::MessageDelta { text: delta });
                }
                StreamEvent::End { content: AssistantContent::ToolCall(call), .. } => {
                    produced.store(true, Ordering::SeqCst);
                    let (id, name, arguments) = (
                        call.id.wire().into_owned(),
                        call.function.name.as_str().to_string(),
                        call.function.arguments_value(),
                    );
                    s.ensure_proposed(&id, &name, &arguments);
                    calls.push(HarnessToolCall { id, name, arguments });
                }
                StreamEvent::End { content: AssistantContent::Reasoning(block), .. } => {
                    if let Some(summary) =
                        reasoning::provider_summary(block.native.as_ref().map(|n| &n.item), block.redacted)
                    {
                        s.state
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .parts
                            .push(MessagePart::ReasoningSummary { text: summary });
                    }
                }
                _ => {}
            }
        }
        let response = stream.partial();
        let finish = finish_label(response.finish_reason().as_ref());
        let (input_tokens, output_tokens) = (response.usage.input_tokens, response.usage.output_tokens);
        let usage = {
            let mut st = s.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(i) = input_tokens {
                st.usage.input_tokens = Some(i as u32);
            }
            if let Some(o) = output_tokens {
                st.output_tokens += o as u32;
                st.usage.output_tokens = Some(st.output_tokens);
            }
            st.usage.clone()
        };
        s.emit(AgentEventPayload::UsageUpdated { usage });
        s.emit(AgentEventPayload::MessageCompleted { finish_reason: finish.clone() });
        if s.checkpoint().await.is_err() {
            return Err(AppError::Database("Saving progress failed.".into()));
        }
        Ok(HarnessTurn {
            finish_reason: finish,
            text,
            tool_calls: calls,
            input_tokens: input_tokens.map(|n| n as u32),
            output_tokens: output_tokens.map(|n| n as u32),
        })
    }

    async fn harness_tool(&self, call_id: &str, name: &str) -> AppResult<HarnessToolResult> {
        let s = &self.shared;
        if call_id.is_empty() || call_id.len() > 200 {
            return Err(AppError::InvalidInput("invalid tool call id".into()));
        }
        // Only a call the model actually made in this run, and that has no result yet, may run.
        // The arguments are the ones Rust recorded from the provider, never the caller's.
        let args = s
            .parts()
            .into_iter()
            .find_map(|part| match part {
                MessagePart::ToolCall { tool_call_id, tool_name, args, result: None, .. }
                    if tool_call_id == call_id && tool_name == name =>
                {
                    Some(args)
                }
                _ => None,
            })
            .ok_or_else(|| AppError::Security("That tool call was not requested by the model in this run.".into()))?;
        let outcome = if let Some(tool) = self.registered_tools.iter().find(|t| t.name() == name).cloned() {
            let rx = s.start_native_tool(call_id.to_string(), tool, name.to_string(), args);
            rx.await
                .unwrap_or_else(|_| Err(super::BrokerError::other("Native tool task ended unexpectedly")))
                .map(|_| ())
        } else if self.frontend_tools.iter().any(|t| t.name == name) {
            s.run_frontend_tool(call_id, name, args).await.map(|_| ())
        } else {
            return Err(AppError::InvalidInput(format!("The tool '{name}' is not available in this run.")));
        };
        // The run's recorded part is the source of truth for what the model is told.
        let recorded = s.parts().into_iter().find_map(|part| match part {
            MessagePart::ToolCall { tool_call_id, result, is_error, .. } if tool_call_id == call_id => {
                Some((result, is_error))
            }
            _ => None,
        });
        Ok(match (outcome, recorded) {
            (_, Some((Some(result), is_error))) => {
                HarnessToolResult { is_error, content: history::tool_result_text(&result) }
            }
            (Ok(()), _) => HarnessToolResult { is_error: false, content: "Done.".into() },
            (Err(error), _) => {
                let message = redact(&error.to_string());
                s.set_tool_result(call_id, json!({ "error": message }), true);
                s.emit(AgentEventPayload::ToolFailed {
                    result: None,
                    tool_call_id: call_id.to_string(),
                    kind: ToolFailureKind::Error,
                    message: message.clone(),
                });
                HarnessToolResult { is_error: true, content: message }
            }
        })
    }
}
