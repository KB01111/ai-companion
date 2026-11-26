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
/// Time the sidecar gets to report an aborted run before its process tree is ended.
const ABORT_GRACE: std::time::Duration = std::time::Duration::from_secs(3);
/// Largest tool result handed back to the model (the sidecar bounds it again).
const MAX_RESULT_CHARS: usize = 200_000;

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
    // Windows needs its system root for sockets and cryptography to work at all.
    for name in ["SystemRoot", "SYSTEMROOT", "windir"] {
        if let Ok(value) = std::env::var(name) {
            env.push((name.to_string(), value));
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
        let scratch = std::env::temp_dir().join("helios-harness").join(&s.run_id);
        let result = self.drive_harness(&config, &scratch).await;
        let _ = std::fs::remove_dir_all(&scratch);
        let outcome = match result {
            Ok(finish) => Outcome::Completed { finish },
            Err(_) if s.token.is_cancelled() => Outcome::Cancelled,
            Err(error) => Outcome::Failed(error),
        };
        runtime.phase = match &outcome {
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
                description: tool.description().to_string(),
                parameters: spec.input_schema.clone(),
                read_only: matches!(spec.permission, crate::agent::tools::PermissionLevel::Read),
            }
        });
        let interface = self.frontend_tools.iter().map(|spec| WireTool {
            name: spec.name.clone(),
            description: spec.description.clone(),
            parameters: spec.parameters.clone(),
            read_only: false,
        });
        native
            .chain(interface)
            .filter(|tool| {
                let valid = protocol::is_valid_tool_name(&tool.name)
                    && tool.parameters.get("type").and_then(Value::as_str) == Some("object");
                if !valid {
                    tracing::debug!("tool not offered to the harness: {}", tool.name);
                }
                valid
            })
            .collect()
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

        std::fs::create_dir_all(scratch)
            .map_err(|e| AppError::Io(format!("Could not prepare a harness workspace: {e}")))?;
        let tools = self.harness_tools();
        let run = protocol::run_command(&RunInput {
            run_id: &s.run_id,
            message: &prompt,
            instructions: &self.system,
            max_turns: u32::try_from(s.config.max_steps).unwrap_or(u32::MAX),
            provider: provider_id,
            endpoint_override: endpoint.as_deref(),
            model: &s.model_name,
            context_window: self.cached_capacity,
            max_tokens: self.settings.max_output_tokens,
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
            other => other,
        })
    }

    async fn pump_harness(&self, sidecar: &mut process::PiProcess, run: &str) -> AppResult<String> {
        let mut state = HarnessRunState::default();
        sidecar.send(run).await?;
        loop {
            let record = self.next_harness_record(sidecar, state.open_tools).await?;
            let Some(action) = protocol::parse(&record) else { continue };
            if let Some(done) = self.apply_harness_action(sidecar, &mut state, action).await {
                return done;
            }
        }
    }

    /// The next record the sidecar wrote. A stall ends the run, except while a tool runs (tools,
    /// including approvals the user has not answered yet, take as long as they need); cancellation
    /// asks the sidecar to stop and gives it a moment to say so.
    async fn next_harness_record(&self, sidecar: &mut process::PiProcess, open_tools: usize) -> AppResult<Value> {
        let s = &self.shared;
        let limit = (open_tools == 0).then_some(s.inner.config.idle_timeout);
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
        sidecar: &mut process::PiProcess,
        state: &mut HarnessRunState,
        action: HarnessAction,
    ) -> Option<AppResult<String>> {
        let s = &self.shared;
        match action {
            HarnessAction::Ready => {}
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
            HarnessAction::HostTool { id, name, args } => {
                state.open_tools += 1;
                let (is_error, content) = tokio::select! {
                    biased;
                    _ = s.token.cancelled() => (true, "The run was stopped.".to_string()),
                    result = self.run_host_tool(&id, &name, args) => result,
                };
                state.open_tools = state.open_tools.saturating_sub(1);
                let reply = protocol::tool_result_command(&id, is_error, &content);
                if let Err(error) = sidecar.send(&reply).await {
                    return Some(Err(error));
                }
            }
            HarnessAction::Usage { input, output } => {
                state.output_tokens = state.output_tokens.max(output);
                let usage = {
                    let mut st = s.state.lock().unwrap();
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
                (is_error, text.chars().take(MAX_RESULT_CHARS).collect())
            }
            (Ok(()), _) => (false, "Done.".into()),
            (Err(error), _) => {
                let message = redact(&error.to_string());
                s.set_tool_result(id, json!({ "error": message }), true);
                s.emit(AgentEventPayload::ToolFailed {
                    result: None,
                    tool_call_id: id.to_string(),
                    kind: ToolFailureKind::Error,
                    message: message.clone(),
                });
                (true, message)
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
                    || ["NODE_ENV", "NODE_NO_WARNINGS", "TEMP", "TMP", "SYSTEMROOT", "WINDIR"]
                        .contains(&upper.as_str()),
                "unexpected variable {name}"
            );
        }
        assert!(get("PATH").is_none() && get("USERPROFILE").is_none() && get("HELIOS_AI_DATA_DIR").is_none());
        // The key never appears in the launch arguments.
        assert!(!node_args(&install(), &scratch).join(" ").contains("sk-secret"));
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
