//! The Helios harness engine driver: a run whose agent loop belongs to the harness sidecar.
//!
//! The sidecar decides *when* to ask the model again, plans, delegates and shapes the answer. This
//! side keeps everything that needs trust: admission, the conversation history, the event stream,
//! cancellation, the save, **and every tool**. A tool call the sidecar makes is a request here; it
//! runs through the same prepare, approve, execute broker (workspace confinement, sandbox, audit,
//! exact approvals) as on every other engine, and only its recorded result goes back to the model.

use std::path::Path;

use serde_json::{json, Value};

use super::*;
use crate::{
    agent::events::{RuntimePhase, RuntimeProgress},
    agent::harness::{
        locate::{self, HarnessInstall},
        protocol::{self, Answer, HarnessAction, RunInput, WireTool},
    },
    agent::pi::{
        process::{self, PiLine, SpawnConfig},
        protocol as pi_protocol,
    },
    agent::providers::ProviderErrorKind,
    settings::AgentEngine,
};

/// Earlier conversation replayed to the harness, in characters.
const HISTORY_BUDGET_CHARS: usize = 48_000;
/// Time the sidecar gets to announce `ready` after spawn. A warm start takes well under a second,
/// but the first start after an install or update is much slower: Windows Defender scans Node.js
/// and each module the first time it is read, while the background integrity check reads the same
/// files. Desktop acceptance saw 15 seconds run out on exactly that first chat. The user can stop
/// the run at any time meanwhile.
const STARTUP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// What a startup failure says, with the sidecar's own last words when it left any.
fn startup_failure(what: &str, stderr: &str) -> String {
    if stderr.trim().is_empty() {
        what.to_string()
    } else {
        format!("{what} {}", redact(stderr.trim()))
    }
}
/// Time the sidecar gets to report an aborted run before its process tree is ended.
const ABORT_GRACE: std::time::Duration = std::time::Duration::from_secs(3);

pub(crate) struct HarnessRunConfig {
    install: HarnessInstall,
    pub(super) profile_id: String,
}

impl AgentRuntime {
    /// The harness configuration when this message should run on the Helios harness.
    ///
    /// `None` means Prime runs it: another engine is selected, the runtime is not installed or too
    /// old (the Settings page says so), or the message carries attachments the text-only harness
    /// cannot take. Falling back is always to the more contained engine.
    pub(super) fn harness_run_config(&self, req: &StartRunRequest) -> AppResult<Option<HarnessRunConfig>> {
        let settings = self.inner.db.with(|c| crate::settings::load(c))?;
        if settings.agent_engine != AgentEngine::Harness {
            return Ok(None);
        }
        if req
            .user_message
            .parts
            .as_ref()
            .is_some_and(|parts| parts.iter().any(|p| matches!(p, UserPartInput::Asset { .. })))
        {
            return Ok(None);
        }
        match locate::locate() {
            Ok(install) => Ok(Some(HarnessRunConfig { install, profile_id: String::new() })),
            Err(reason) => {
                tracing::warn!("Helios harness unavailable, using Prime: {reason}");
                Ok(None)
            }
        }
    }
}

fn text_of(parts: &[MessagePart]) -> String {
    parts
        .iter()
        .filter_map(|part| match part {
            MessagePart::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The environment the sidecar starts with: nothing inherited, only what it needs.
fn sidecar_env(install: &HarnessInstall, scratch: &Path, api_key: &str) -> Vec<(String, String)> {
    let mut env = vec![
        ("HELIOS_HARNESS_DATA_DIR".to_string(), scratch.display().to_string()),
        ("HELIOS_HARNESS_SKILLS_DIR".to_string(), install.skills.display().to_string()),
        ("HELIOS_HARNESS_API_KEY".to_string(), api_key.to_string()),
        ("NODE_ENV".to_string(), "production".to_string()),
        ("NODE_NO_WARNINGS".to_string(), "1".to_string()),
        ("TEMP".to_string(), scratch.display().to_string()),
        ("TMP".to_string(), scratch.display().to_string()),
    ];
    // Windows needs its system root for sockets/crypto; forward explicit proxy/CA vars when present.
    for name in [
        "SystemRoot",
        "SYSTEMROOT",
        "windir",
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "NO_PROXY",
        "no_proxy",
        "NODE_EXTRA_CA_CERTS",
    ] {
        if let Ok(value) = std::env::var(name) {
            if !value.trim().is_empty() {
                env.push((name.to_string(), value));
            }
        }
    }
    env
}

/// Node arguments: a memory ceiling, and the permission model so the sidecar can read only its own
/// runtime and scratch directory, write only the scratch directory, and start no process or worker.
fn node_args(install: &HarnessInstall, scratch: &Path) -> Vec<String> {
    vec![
        "--permission".into(),
        format!("--allow-fs-read={}", install.root.display()),
        format!("--allow-fs-read={}", scratch.display()),
        format!("--allow-fs-write={}", scratch.display()),
        "--max-old-space-size=768".into(),
        install.entry.display().to_string(),
    ]
}

/// Mutable state of one harness run while the sidecar's output is consumed.
#[derive(Default)]
struct HarnessRunState {
    open_tools: usize,
    streamed_any: bool,
    output_tokens: u32,
    finish: Option<String>,
}

fn broker_failure_kind(error: &super::BrokerError) -> ToolFailureKind {
    match error {
        super::BrokerError::Cancelled(_) => ToolFailureKind::Cancelled,
        super::BrokerError::Denied(_) => ToolFailureKind::Denied,
        super::BrokerError::Rejected(_) => ToolFailureKind::Rejected,
        super::BrokerError::Expired(_) => ToolFailureKind::Expired,
        super::BrokerError::InvalidArguments(_) | super::BrokerError::Failed(_) => ToolFailureKind::Error,
    }
}

impl RunTask {
    pub(super) async fn execute_harness(mut self, config: HarnessRunConfig) {
        let s = self.shared.clone();
        self.registered_tools = self.collect_native_tools();
        s.emit(AgentEventPayload::RunStarted {
            assistant_message_id: s.assistant_id.clone(),
            user_message_id: s.user_id.clone(),
            provider: s.provider.clone(),
            model: s.model_name.clone(),
        });
        let mut runtime = RuntimeProgress {
            engine: "harness".into(),
            profile_id: config.profile_id.clone(),
            phase: RuntimePhase::Running,
            subagents: vec![],
        };
        s.emit(AgentEventPayload::RuntimeUpdated { runtime: runtime.clone() });
        {
            let run_id = s.run_id.clone();
            // Best effort: the audit trail records which engine ran this.
            let _ =
                s.db.call(move |c| {
                    crate::storage::audit::log(c, "run.engine", Some(&run_id), None, json!({ "engine": "harness" }))
                })
                .await;
        }
        let scratch = crate::agent::harness::scratch::for_run(&s.run_id);
        let result = self.drive_harness(&config, &scratch).await;
        let _ = tokio::fs::remove_dir_all(&scratch).await;
        let outcome = match result {
            Ok(finish) => Outcome::Completed { finish },
            Err(_) if s.token.is_cancelled() => Outcome::Cancelled,
            Err(error) => Outcome::Failed(error),
        };
        runtime.phase = match &outcome {
            Outcome::Completed { finish } if finish == "max_steps" => RuntimePhase::Incomplete,
            Outcome::Completed { .. } => RuntimePhase::Completed,
            Outcome::Cancelled => RuntimePhase::Cancelled,
            Outcome::Failed(_) => RuntimePhase::Failed,
        };
        s.emit(AgentEventPayload::RuntimeUpdated { runtime });
        self.finish_inner(outcome, None).await;
    }

    /// The tools the harness may call: Helios's tools for this run and the app's interface tools.
    fn harness_tools(&self) -> Vec<WireTool> {
        let native = self.registered_tools.iter().map(|tool| {
            let spec = tool.spec();
            WireTool {
                name: tool.name().to_string(),
                description: protocol::truncate_utf16(tool.description(), protocol::MAX_TOOL_DESCRIPTION_UTF16),
                parameters: spec.input_schema.clone(),
                read_only: matches!(spec.permission, crate::agent::tools::PermissionLevel::Read),
            }
        });
        let interface = self.frontend_tools.iter().map(|spec| WireTool {
            name: spec.name.clone(),
            description: protocol::truncate_utf16(&spec.description, protocol::MAX_TOOL_DESCRIPTION_UTF16),
            parameters: spec.parameters.clone(),
            read_only: false,
        });
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for tool in native.chain(interface) {
            let schema_bytes = serde_json::to_vec(&tool.parameters).map(|b| b.len()).unwrap_or(usize::MAX);
            let valid = protocol::is_valid_tool_name(&tool.name)
                && !protocol::is_reserved_tool_name(&tool.name)
                && tool.parameters.get("type").and_then(Value::as_str) == Some("object")
                && !protocol::has_forbidden_tenant_param(&tool.parameters)
                && schema_bytes <= protocol::MAX_TOOL_SCHEMA_BYTES
                && seen.insert(tool.name.clone());
            if !valid {
                tracing::debug!("tool not offered to the harness: {}", tool.name);
                continue;
            }
            out.push(tool);
            if out.len() >= protocol::MAX_TOOLS {
                tracing::warn!("harness tool list capped at {} tools", protocol::MAX_TOOLS);
                break;
            }
        }
        out
    }

    fn effective_idle_timeout(&self) -> std::time::Duration {
        crate::agent::providers::idle_timeout(self.provider_id, self.shared.config.idle_timeout)
    }

    async fn drive_harness(&self, config: &HarnessRunConfig, scratch: &Path) -> AppResult<String> {
        let s = &self.shared;
        let (conversation, user_id) = (s.conversation_id.clone(), s.user_id.clone());
        let branch = s.db.call(move |c| messages::branch(c, &conversation, &user_id)).await?;
        let Some((current, earlier)) = branch.split_last() else {
            return Err(AppError::Internal("The conversation has no message to answer.".into()));
        };
        if current.parts.iter().any(|part| !matches!(part, MessagePart::Text { .. })) {
            return Err(AppError::InvalidInput(
                "The Helios harness accepts text only. Remove the attachment, or switch the engine to Prime.".into(),
            ));
        }
        let history: Vec<(bool, String)> = earlier
            .iter()
            .filter_map(|message| {
                let from_user = match message.role {
                    MessageRole::User => true,
                    MessageRole::Assistant => false,
                    _ => return None,
                };
                Some((from_user, text_of(&message.parts)))
            })
            .collect();
        let prompt = pi_protocol::compose_prompt(&history, &text_of(&current.parts), HISTORY_BUDGET_CHARS);

        let provider_id = self.provider_id;
        // Respect Helios's circuit breaker and pacing guard before spawning a sidecar run.
        s.inner.guard.admit(provider_id, 1)?;
        let (api_key, endpoint) = {
            let key = s
                .inner
                .secrets
                .get(&provider_account(provider_id.as_str()))?
                .filter(|k| !k.trim().is_empty())
                .ok_or_else(|| AppError::from(ProviderError::not_configured(provider_id)))?;
            let endpoints = s.inner.db.with(|c| endpoint_overrides(c))?;
            (key, endpoints.get(provider_id.as_str()).cloned())
        };

        tokio::fs::create_dir_all(scratch)
            .await
            .map_err(|e| AppError::Io(format!("Could not prepare a harness workspace: {e}")))?;
        let tools = self.harness_tools();
        let has_computer_use = self.registered_tools.iter().any(|t| t.name().starts_with("computer_"));
        let max_steps = if has_computer_use { s.config.computer_use_steps } else { s.config.max_steps };
        let idle = self.effective_idle_timeout();
        let run = protocol::run_command(&RunInput {
            run_id: &s.run_id,
            message: &prompt,
            instructions: &self.system,
            max_turns: u32::try_from(max_steps).unwrap_or(u32::MAX),
            provider: provider_id,
            endpoint_override: endpoint.as_deref(),
            model: &s.model_name,
            context_window: self.settings.context_window.or(self.cached_capacity),
            max_tokens: self.settings.max_output_tokens,
            temperature: self.settings.temperature,
            thinking_level: self.reasoning.as_deref(),
            model_timeout_ms: u64::try_from(idle.as_millis()).ok(),
            model_max_retries: Some(s.config.max_retries),
            subagents: s.config.subagents,
            tools: &tools,
        });

        let mut sidecar = process::spawn(&SpawnConfig {
            command: config.install.node.clone(),
            cwd: scratch.to_path_buf(),
            args: node_args(&config.install, scratch),
            env: Some(sidecar_env(&config.install, scratch, &api_key)),
            label: "the Helios harness",
        })?;
        let outcome = self.pump_harness(&mut sidecar, &run).await;
        let detail = sidecar.stderr_summary();
        sidecar.shutdown().await;
        outcome.map_err(|error| match error {
            AppError::Io(message) if !detail.is_empty() => AppError::Io(format!("{message} {detail}")),
            AppError::Internal(message) if !detail.is_empty() && !message.contains(':') => {
                AppError::Internal(format!("{message} ({detail})"))
            }
            other => other,
        })
    }

    async fn wait_for_ready(&self, sidecar: &mut process::PiProcess) -> AppResult<()> {
        let s = &self.shared;
        loop {
            let next = tokio::select! {
                biased;
                _ = s.token.cancelled() => {
                    return Err(ProviderError::new(ProviderErrorKind::Cancelled, "The run was cancelled.").into());
                }
                line = tokio::time::timeout(STARTUP_TIMEOUT, sidecar.lines.recv()) => line,
            };
            match next {
                Err(_) => {
                    let message = startup_failure(
                        &format!("The Helios harness took too long to start ({} s).", STARTUP_TIMEOUT.as_secs()),
                        &sidecar.stderr_summary(),
                    );
                    return Err(ProviderError::new(ProviderErrorKind::Timeout, message).into());
                }
                Ok(None | Some(PiLine::Closed)) => {
                    // `drive_harness` appends the sidecar's stderr to I/O errors.
                    return Err(AppError::Io("The Helios harness exited during startup.".into()));
                }
                Ok(Some(PiLine::Skipped)) => {}
                Ok(Some(PiLine::Record(record))) => match protocol::parse(&record) {
                    Some(HarnessAction::Ready) => return Ok(()),
                    Some(HarnessAction::Error(message)) => return Err(AppError::Internal(redact(&message))),
                    _ => {}
                },
            }
        }
    }

    async fn pump_harness(&self, sidecar: &mut process::PiProcess, run: &str) -> AppResult<String> {
        let mut state = HarnessRunState::default();
        self.wait_for_ready(sidecar).await?;
        sidecar.send(run).await?;
        let mut pending_host_tools: VecDeque<(String, String, Value)> = VecDeque::new();
        loop {
            if let Some((id, name, args)) = pending_host_tools.pop_front() {
                if let Some(done) =
                    self.run_host_tool_pumping(sidecar, &mut state, &mut pending_host_tools, id, name, args).await
                {
                    return done;
                }
                continue;
            }
            let record = self.next_harness_record(sidecar, state.open_tools).await?;
            let Some(action) = protocol::parse(&record) else { continue };
            if let HarnessAction::HostTool { id, name, args } = action {
                pending_host_tools.push_back((id, name, args));
                continue;
            }
            if let Some(done) = self.apply_harness_action(&mut state, action).await {
                return done;
            }
        }
    }

    /// Execute one host tool while continuing to drain sidecar stdout so concurrent harness
    /// events can never fill the bounded line channel and deadlock the sidecar.
    async fn run_host_tool_pumping(
        &self,
        sidecar: &mut process::PiProcess,
        state: &mut HarnessRunState,
        pending_host_tools: &mut VecDeque<(String, String, Value)>,
        id: String,
        name: String,
        args: Value,
    ) -> Option<AppResult<String>> {
        let s = &self.shared;
        state.open_tools += 1;
        let tool_fut = self.run_host_tool(&id, &name, args);
        tokio::pin!(tool_fut);
        let (is_error, content) = loop {
            tokio::select! {
                biased;
                _ = s.token.cancelled() => {
                    let _ = sidecar.send(&protocol::abort_command()).await;
                    let _ = tokio::time::timeout(ABORT_GRACE, async {
                        while let Some(line) = sidecar.lines.recv().await {
                            if matches!(line, PiLine::Closed) { break; }
                        }
                    }).await;
                    state.open_tools = state.open_tools.saturating_sub(1);
                    return Some(Err(ProviderError::new(ProviderErrorKind::Cancelled, "The run was cancelled.").into()));
                }
                result = &mut tool_fut => break result,
                line = sidecar.lines.recv() => {
                    match line {
                        None | Some(PiLine::Closed) => {
                            state.open_tools = state.open_tools.saturating_sub(1);
                            return Some(Err(AppError::Io("The Helios harness exited while waiting for a tool result.".into())));
                        }
                        Some(PiLine::Skipped) => {}
                        Some(PiLine::Record(record)) => {
                            let Some(action) = protocol::parse(&record) else { continue };
                            match action {
                                HarnessAction::HostTool { id, name, args } => {
                                    pending_host_tools.push_back((id, name, args));
                                }
                                other => {
                                    if let Some(done) = self.apply_harness_action(state, other).await {
                                        state.open_tools = state.open_tools.saturating_sub(1);
                                        return Some(done);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        };
        state.open_tools = state.open_tools.saturating_sub(1);
        let reply = protocol::tool_result_command(&id, is_error, &content);
        if let Err(error) = sidecar.send(&reply).await {
            return Some(Err(error));
        }
        None
    }

    /// The next record the sidecar wrote. A stall ends the run, except while a tool runs (tools,
    /// including approvals the user has not answered yet, take as long as they need); cancellation
    /// asks the sidecar to stop and gives it a moment to say so.
    async fn next_harness_record(&self, sidecar: &mut process::PiProcess, open_tools: usize) -> AppResult<Value> {
        let s = &self.shared;
        let limit = (open_tools == 0).then(|| self.effective_idle_timeout());
        loop {
            let next = tokio::select! {
                biased;
                _ = s.token.cancelled() => {
                    let _ = sidecar.send(&protocol::abort_command()).await;
                    let _ = tokio::time::timeout(ABORT_GRACE, async {
                        while let Some(line) = sidecar.lines.recv().await {
                            if matches!(line, PiLine::Closed) { break; }
                        }
                    }).await;
                    return Err(ProviderError::new(ProviderErrorKind::Cancelled, "The run was cancelled.").into());
                }
                line = async {
                    match limit {
                        Some(limit) => tokio::time::timeout(limit, sidecar.lines.recv()).await.ok(),
                        None => Some(sidecar.lines.recv().await),
                    }
                } => line,
            };
            match next {
                None => {
                    return Err(ProviderError::new(
                        ProviderErrorKind::Timeout,
                        "The Helios harness stopped responding.",
                    )
                    .into());
                }
                Some(None | Some(PiLine::Closed)) => {
                    return Err(AppError::Io("The Helios harness exited before the answer was complete.".into()));
                }
                Some(Some(PiLine::Record(record))) => return Ok(record),
                Some(Some(PiLine::Skipped)) => {}
            }
        }
    }

    /// Apply one translated action. `Some` ends the run with that result.
    async fn apply_harness_action(
        &self,
        state: &mut HarnessRunState,
        action: HarnessAction,
    ) -> Option<AppResult<String>> {
        let s = &self.shared;
        match action {
            HarnessAction::Ready | HarnessAction::HostTool { .. } => {}
            HarnessAction::Text(delta) => {
                state.streamed_any = true;
                s.push_text(&delta);
                s.emit(AgentEventPayload::MessageDelta { text: delta });
            }
            HarnessAction::ToolStart { id, name } => {
                state.open_tools += 1;
                s.ensure_proposed(&id, &name, &json!({}));
                s.emit(AgentEventPayload::ToolStarted { tool_call_id: id });
            }
            HarnessAction::ToolEnd { id, name, is_error, output } => {
                state.open_tools = state.open_tools.saturating_sub(1);
                self.finish_harness_tool(id, name, output, is_error).await;
            }
            HarnessAction::Usage { input, output } => {
                state.output_tokens = state.output_tokens.max(output);
                let usage = {
                    let mut st = s.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    st.usage.input_tokens = Some(input);
                    st.usage.output_tokens = Some(state.output_tokens);
                    st.usage.clone()
                };
                s.emit(AgentEventPayload::UsageUpdated { usage });
            }
            HarnessAction::Done { status, answer, reason, detail } => {
                if let Some(text) = protocol::answer_if_nothing_streamed(state.streamed_any, &answer) {
                    s.push_text(text);
                    s.emit(AgentEventPayload::MessageDelta { text: text.to_string() });
                }
                let finish = match (status, reason.as_deref()) {
                    (Answer::Done, _) => "stop".to_string(),
                    (Answer::Unanswered, Some("turn_limit")) => "max_steps".to_string(),
                    (Answer::Unanswered, Some("aborted")) if s.token.is_cancelled() => {
                        return Some(Err(
                            ProviderError::new(ProviderErrorKind::Cancelled, "The run was cancelled.").into()
                        ));
                    }
                    (Answer::Unanswered, other) => {
                        let why = detail.filter(|d| !d.trim().is_empty()).or_else(|| other.map(str::to_string));
                        return Some(Err(AppError::Internal(redact(&format!(
                            "The Helios harness could not answer{}.",
                            why.map(|w| format!(": {w}")).unwrap_or_default()
                        )))));
                    }
                };
                state.finish = Some(finish.clone());
                s.emit(AgentEventPayload::MessageCompleted { finish_reason: finish.clone() });
                let _ = s.checkpoint().await;
                return Some(Ok(finish));
            }
            HarnessAction::Error(message) => return Some(Err(AppError::Internal(redact(&message)))),
        }
        None
    }

    /// Run one of Helios's tools for the harness and return what the model should see.
    ///
    /// The call goes through the broker exactly as on any engine: arguments are prepared and
    /// validated here, gated calls wait for the user's exact approval, and the recorded result,
    /// not the sidecar's opinion of it, is what comes back.
    async fn run_host_tool(&self, id: &str, name: &str, args: Value) -> (bool, String) {
        let s = &self.shared;
        let outcome = if let Some(tool) = self.registered_tools.iter().find(|t| t.name() == name).cloned() {
            let rx = s.start_native_tool(id.to_string(), tool, name.to_string(), args);
            rx.await
                .unwrap_or_else(|_| Err(super::BrokerError::other("Native tool task ended unexpectedly")))
                .map(|_| ())
        } else if self.frontend_tools.iter().any(|t| t.name == name) {
            let rx = s.start_frontend_tool(id.to_string(), name.to_string(), args, None);
            rx.await
                .unwrap_or_else(|_| Err(super::BrokerError::other("Interface tool task ended unexpectedly")))
                .map(|_| ())
        } else {
            return (true, format!("The tool '{name}' is not available in this run."));
        };
        let recorded = s.parts().into_iter().find_map(|part| match part {
            MessagePart::ToolCall { tool_call_id, result, is_error, .. } if tool_call_id == id => {
                Some((result, is_error))
            }
            _ => None,
        });
        match (outcome, recorded) {
            (_, Some((Some(result), is_error))) => {
                let text = history::tool_result_text(&result);
                (is_error, protocol::truncate_utf16(&text, protocol::MAX_RESULT_UTF16))
            }
            (Ok(()), _) => (false, "Done.".into()),
            (Err(error), _) => {
                let kind = broker_failure_kind(&error);
                let message = redact(&error.to_string());
                s.set_tool_result(id, json!({ "error": message }), true);
                s.emit(AgentEventPayload::ToolFailed {
                    result: None,
                    tool_call_id: id.to_string(),
                    kind,
                    message: message.clone(),
                });
                (true, protocol::truncate_utf16(&message, protocol::MAX_RESULT_UTF16))
            }
        }
    }

    /// Record a tool the harness ran itself (plan, artifacts, subagents) so the chat shows it.
    async fn finish_harness_tool(&self, id: String, name: String, output: String, is_error: bool) {
        let s = &self.shared;
        s.ensure_proposed(&id, &name, &json!({}));
        let value = if is_error { json!({ "error": output }) } else { json!({ "output": output }) };
        s.set_tool_result(&id, value.clone(), is_error);
        if is_error {
            s.emit(AgentEventPayload::ToolFailed {
                tool_call_id: id,
                kind: ToolFailureKind::Error,
                message: redact(&output),
                result: Some(value),
            });
        } else {
            s.emit(AgentEventPayload::ToolCompleted { tool_call_id: id, result: value });
        }
        let _ = s.checkpoint().await;
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn install() -> HarnessInstall {
        HarnessInstall {
            node: PathBuf::from("C:/app/harness-runtime/node.exe"),
            entry: PathBuf::from("C:/app/harness-runtime/dist/sidecar.js"),
            root: PathBuf::from("C:/app/harness-runtime"),
            skills: PathBuf::from("C:/app/harness-runtime/skills"),
            node_version: "v24.15.0".into(),
        }
    }

    #[test]
    fn the_sidecar_may_read_its_runtime_and_scratch_and_write_only_scratch() {
        let scratch = PathBuf::from("C:/temp/helios-harness/run-1");
        let args = node_args(&install(), &scratch);
        assert_eq!(args.first().map(String::as_str), Some("--permission"));
        assert_eq!(args.last().map(String::as_str), install().entry.to_str());
        let writes: Vec<&String> = args.iter().filter(|a| a.starts_with("--allow-fs-write=")).collect();
        assert_eq!(writes.len(), 1, "{args:?}");
        assert!(writes[0].ends_with("run-1"));
        let reads: Vec<&String> = args.iter().filter(|a| a.starts_with("--allow-fs-read=")).collect();
        assert_eq!(reads.len(), 2, "{args:?}");
        // No blanket grants, no process or worker permissions, and a bounded heap.
        for flag in [
            "--allow-child-process",
            "--allow-worker",
            "--allow-addons",
            "--allow-wasi",
            "--allow-fs-read=*",
            "--allow-fs-write=*",
        ] {
            assert!(!args.iter().any(|a| a == flag), "{flag}");
        }
        assert!(args.iter().any(|a| a.starts_with("--max-old-space-size=")));
    }

    #[test]
    fn the_sidecar_environment_is_minimal_and_carries_the_key_only_there() {
        let scratch = PathBuf::from("C:/temp/helios-harness/run-1");
        let env = sidecar_env(&install(), &scratch, "sk-secret");
        let get = |name: &str| env.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
        assert_eq!(get("HELIOS_HARNESS_API_KEY"), Some("sk-secret"));
        assert_eq!(get("NODE_ENV"), Some("production"));
        assert!(get("HELIOS_HARNESS_DATA_DIR").is_some_and(|v| v.ends_with("run-1")));
        assert!(get("HELIOS_HARNESS_SKILLS_DIR").is_some_and(|v| v.ends_with("skills")));
        // Nothing of the user's or the app's own environment is inherited.
        for (name, _) in &env {
            let upper = name.to_ascii_uppercase();
            assert!(
                upper.starts_with("HELIOS_HARNESS_")
                    || [
                        "NODE_ENV",
                        "NODE_NO_WARNINGS",
                        "TEMP",
                        "TMP",
                        "SYSTEMROOT",
                        "WINDIR",
                        "HTTPS_PROXY",
                        "HTTP_PROXY",
                        "NO_PROXY",
                        "NODE_EXTRA_CA_CERTS",
                    ]
                    .contains(&upper.as_str()),
                "unexpected variable {name}"
            );
        }
        assert!(get("PATH").is_none() && get("USERPROFILE").is_none() && get("HELIOS_AI_DATA_DIR").is_none());
        // The key never appears in the launch arguments.
        assert!(!node_args(&install(), &scratch).join(" ").contains("sk-secret"));
    }

    #[test]
    fn a_cold_first_start_has_time_and_a_failed_one_says_why() {
        // Desktop acceptance: the first chat after a fresh build ran out of 15 seconds while Defender
        // scanned the runtime; warm starts take well under a second.
        assert!(STARTUP_TIMEOUT >= std::time::Duration::from_secs(60));
        assert_eq!(startup_failure("It took too long.", "  \n"), "It took too long.");
        let message = startup_failure("It took too long.", "Error: Cannot find module 'x'");
        assert_eq!(message, "It took too long. Error: Cannot find module 'x'");
    }

    #[test]
    fn history_text_ignores_non_text_parts() {
        let parts = vec![
            MessagePart::Text { text: "one".into() },
            MessagePart::ReasoningSummary { text: "hidden".into() },
            MessagePart::Text { text: "two".into() },
        ];
        assert_eq!(
            text_of(&parts),
            "one
two"
        );
    }
}
