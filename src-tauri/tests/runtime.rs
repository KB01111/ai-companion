//! End-to-end tests of the agent runtime against mock provider servers.
//!
//! These exercise the real stack: Rig's provider clients and agent loop, the approval pipeline,
//! the tools, SQLite persistence and the event protocol. Only the network edge is faked, with
//! deterministic fixtures, so no API credentials are needed.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use helios_ai_lib::{
    agent::{
        events::{AgentEvent, AgentEventPayload, ToolFailureKind, VecSink},
        permissions::Decision,
        providers::{
            guard::{CircuitState, GuardConfig},
            ProviderId,
        },
        runtime::{
            frontend::{ContextItem, FrontendToolOutcome, FrontendToolSpec},
            AgentRuntime, RuntimeConfig, StartRunRequest, UserMessageInput,
        },
        tools::{
            ApprovalPreview, Gate, PermissionLevel, Prepared, Tool, ToolContext, ToolError, ToolRegistry, ToolSpec,
        },
    },
    error::ErrorCode,
    security::secrets::{provider_account, MemoryStore, SecretStore},
    storage::{
        conversations, kv, messages,
        models::{MessagePart, MessageStatus},
        Db,
    },
};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};
mod mcp_fixture {
    include!("fixtures/python.rs");
}

struct PausedWrite {
    spec: ToolSpec,
    entered: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    finished: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
}

struct PausedPreparation(PausedWrite);

#[async_trait::async_trait]
impl Tool for PausedPreparation {
    fn spec(&self) -> &ToolSpec {
        &self.0.spec
    }
    async fn prepare(&self, args: &Value, ctx: &ToolContext) -> Result<Prepared, ToolError> {
        let entered = self.0.entered.lock().unwrap().take().unwrap();
        let release = self.0.release.lock().unwrap().take().unwrap();
        let path = ctx.workspace()?.root().join("b.txt");
        tokio::task::spawn_blocking(move || {
            let _ = entered.send(());
            release.recv().unwrap();
            std::fs::read_to_string(path).unwrap()
        })
        .await
        .unwrap();
        self.0.prepare(args, ctx).await
    }
    async fn execute(&self, _: &Value, _: &ToolContext, _: &CancellationToken) -> Result<Value, ToolError> {
        panic!("stale preparation must never execute")
    }
}

#[tokio::test]
async fn workspace_removal_waits_for_actual_blocking_preparation_and_invalidates_its_result() {
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let tool = PausedPreparation(PausedWrite {
        spec: ToolSpec {
            name: "paused_prepare",
            description: "Test preparation",
            input_schema: json!({"type":"object"}),
            output_schema: json!({}),
            permission: PermissionLevel::Write,
        },
        entered: Mutex::new(Some(entered_tx)),
        release: Mutex::new(Some(release_rx)),
        finished: Mutex::new(None),
    });
    let h = harness_with_tools(Db::open_in_memory().unwrap(), config(), ToolRegistry::new(vec![Arc::new(tool)])).await;
    std::fs::write(h.workspace.path().join("b.txt"), "private old workspace content").unwrap();
    let sink = tool_run(&h, json!({}), "paused_prepare").await;
    entered_rx.await.unwrap();
    let rt = h.rt.clone();
    let revoke = tokio::spawn(async move { rt.set_workspace("conv1", None).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let returned_early = revoke.is_finished();
    release_tx.send(()).unwrap();
    revoke.await.unwrap().unwrap();
    let end = wait_terminal(&sink).await;
    assert!(!returned_early, "preparation's native worker must finish before removal succeeds");
    assert!(matches!(end.payload, AgentEventPayload::RunCancelled { .. }));
    assert!(!sink.events().iter().any(|e| matches!(
        e.payload,
        AgentEventPayload::ToolApprovalRequired { .. } | AgentEventPayload::ToolStarted { .. }
    )));
}

#[tokio::test]
async fn workspace_removal_waits_for_the_actual_blocking_execution() {
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let tool = PausedWrite {
        spec: ToolSpec {
            name: "paused_write",
            description: "Test write",
            input_schema: json!({"type":"object"}),
            output_schema: json!({}),
            permission: PermissionLevel::Write,
        },
        entered: Mutex::new(Some(entered_tx)),
        release: Mutex::new(Some(release_rx)),
        finished: Mutex::new(None),
    };
    let h = harness_with_tools(Db::open_in_memory().unwrap(), config(), ToolRegistry::new(vec![Arc::new(tool)])).await;
    let sink = tool_run(&h, json!({}), "paused_write").await;
    let approval =
        wait_for(&sink, "approval", |e| matches!(e.payload, AgentEventPayload::ToolApprovalRequired { .. })).await;
    if let AgentEventPayload::ToolApprovalRequired { approval_id, tool_call_id, params_hash, .. } = approval.payload {
        h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Approve).await.unwrap();
    }
    entered_rx.await.unwrap();
    let rt = h.rt.clone();
    let revoke = tokio::spawn(async move { rt.set_workspace("conv1", None).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let returned_early = revoke.is_finished();
    release_tx.send(()).unwrap();
    assert!(revoke.await.unwrap().unwrap().workspace_path.is_none());
    let end = wait_terminal(&sink).await;
    assert!(!returned_early, "workspace removal must wait until the real blocking worker is quiescent");
    assert!(matches!(end.payload, AgentEventPayload::RunCancelled { .. }));
}

#[tokio::test]
async fn workspace_replacement_cancels_pending_approval_without_waiting_for_the_user() {
    let h = harness().await;
    let sink = tool_run(&h, json!({"path":"new.txt", "content":"secret"}), "write_text_file").await;
    let approval =
        wait_for(&sink, "approval", |e| matches!(e.payload, AgentEventPayload::ToolApprovalRequired { .. })).await;
    let replacement = tempfile::tempdir().unwrap();
    tokio::time::timeout(
        Duration::from_secs(2),
        h.rt.set_workspace("conv1", Some(replacement.path().to_string_lossy().into_owned())),
    )
    .await
    .expect("approval must not hold an access lease")
    .unwrap();
    if let AgentEventPayload::ToolApprovalRequired { approval_id, tool_call_id, params_hash, .. } = approval.payload {
        assert!(
            h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Approve).await.is_err(),
            "the previous workspace approval must not replay"
        );
    }
    assert!(matches!(wait_terminal(&sink).await.payload, AgentEventPayload::RunCancelled { .. }));
    assert!(!h.workspace.path().join("new.txt").exists());
    assert!(!replacement.path().join("new.txt").exists());
}

#[async_trait::async_trait]
impl Tool for PausedWrite {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    async fn prepare(&self, _args: &Value, _ctx: &ToolContext) -> Result<Prepared, ToolError> {
        Ok(Prepared {
            params: json!({}),
            audit_summary: "paused write".into(),
            gate: Gate::RequireApproval(ApprovalPreview {
                action: "Write file".into(),
                target: "owned.txt".into(),
                params: vec![],
                effect: "Test write".into(),
                diff: None,
            }),
        })
    }
    async fn execute(
        &self,
        _params: &Value,
        ctx: &ToolContext,
        _cancel: &CancellationToken,
    ) -> Result<Value, ToolError> {
        let entered = self.entered.lock().unwrap().take().unwrap();
        let release = self.release.lock().unwrap().take().unwrap();
        let path = ctx.workspace()?.root().join("owned.txt");
        tokio::task::spawn_blocking(move || {
            let _ = entered.send(());
            release.recv().unwrap();
            std::fs::write(path, "completed after cancellation").unwrap();
        })
        .await
        .unwrap();
        if let Some(finished) = self.finished.lock().unwrap().take() {
            let _ = finished.send(());
        }
        Ok(json!({ "written": true }))
    }
}

#[tokio::test]
async fn cancellation_drains_owned_blocking_effect_and_reports_failed_result_audit() {
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let tool = PausedWrite {
        spec: ToolSpec {
            name: "paused_write",
            description: "Test write",
            input_schema: json!({ "type": "object", "properties": {} }),
            output_schema: json!({}),
            permission: PermissionLevel::Write,
        },
        entered: Mutex::new(Some(entered_tx)),
        release: Mutex::new(Some(release_rx)),
        finished: Mutex::new(None),
    };
    let h = harness_with_tools(Db::open_in_memory().unwrap(), config(), ToolRegistry::new(vec![Arc::new(tool)])).await;
    h.db.with(|c| {
        c.execute_batch(
            "CREATE TRIGGER fail_result BEFORE UPDATE ON tool_executions BEGIN SELECT RAISE(FAIL, 'disk full'); END;",
        )?;
        Ok(())
    })
    .unwrap();
    let sink = tool_run(&h, json!({}), "paused_write").await;
    let approval =
        wait_for(&sink, "approval", |e| matches!(e.payload, AgentEventPayload::ToolApprovalRequired { .. })).await;
    if let AgentEventPayload::ToolApprovalRequired { approval_id, tool_call_id, params_hash, .. } = approval.payload {
        h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Approve).await.unwrap();
    }
    entered_rx.await.unwrap();
    h.rt.cancel_run("run1");
    let quit_refused = h.rt.prepare_exit().await.is_err();
    let still_running = h.rt.active_run_count() == 1;
    let no_terminal = !sink.events().iter().any(|e| e.payload.is_terminal());
    // Always release the real blocking worker, including on the RED path.
    release_tx.send(()).unwrap();
    let end = wait_terminal(&sink).await;
    assert!(still_running, "cancel must retain ownership of the in-flight side effect");
    assert!(quit_refused, "quit must refuse to exit while a side effect is still owned");
    assert!(no_terminal, "no terminal result before the side effect and its audit are drained");
    assert!(h.workspace.path().join("owned.txt").exists());
    assert!(
        matches!(end.payload, AgentEventPayload::RunFailed { message, .. } if message.contains("may have completed"))
    );
    assert_eq!(h.server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn cancellation_during_post_action_audit_keeps_the_recording_continuation_owned() {
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let (finished_tx, finished_rx) = tokio::sync::oneshot::channel();
    let tool = PausedWrite {
        spec: ToolSpec {
            name: "paused_write",
            description: "Test write",
            input_schema: json!({ "type": "object", "properties": {} }),
            output_schema: json!({}),
            permission: PermissionLevel::Write,
        },
        entered: Mutex::new(Some(entered_tx)),
        release: Mutex::new(Some(release_rx)),
        finished: Mutex::new(Some(finished_tx)),
    };
    let h = harness_with_tools(Db::open_in_memory().unwrap(), config(), ToolRegistry::new(vec![Arc::new(tool)])).await;
    h.db.with(|c| {
        c.execute_batch(
            "CREATE TRIGGER fail_result BEFORE UPDATE ON tool_executions BEGIN SELECT RAISE(FAIL, 'disk full'); END;",
        )?;
        Ok(())
    })
    .unwrap();
    let sink = tool_run(&h, json!({}), "paused_write").await;
    let approval =
        wait_for(&sink, "approval", |e| matches!(e.payload, AgentEventPayload::ToolApprovalRequired { .. })).await;
    if let AgentEventPayload::ToolApprovalRequired { approval_id, tool_call_id, params_hash, .. } = approval.payload {
        h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Approve).await.unwrap();
    }
    entered_rx.await.unwrap();
    let (locked_tx, locked_rx) = tokio::sync::oneshot::channel();
    let (release_db_tx, release_db_rx) = std::sync::mpsc::channel();
    let db = h.db.clone();
    let held_db = std::thread::spawn(move || {
        db.with(|_| {
            let _ = locked_tx.send(());
            release_db_rx.recv().unwrap();
            Ok(())
        })
    });
    locked_rx.await.unwrap();
    release_tx.send(()).unwrap();
    // execute() sends this immediately before returning to the blocked result-audit await.
    finished_rx.await.unwrap();
    h.rt.cancel_run("run1");
    h.rt.shutdown(Duration::from_millis(100)).await;
    let still_running = h.rt.active_run_count() == 1;
    let no_terminal = !sink.events().iter().any(|e| e.payload.is_terminal());
    release_db_tx.send(()).unwrap();
    held_db.join().unwrap().unwrap();
    let end = wait_terminal(&sink).await;
    assert!(still_running && no_terminal, "cancellation must retain the pending post-action recording");
    assert!(h.workspace.path().join("owned.txt").exists());
    assert!(
        matches!(end.payload, AgentEventPayload::RunFailed { message, .. } if message.contains("may have completed"))
    );
    assert_eq!(h.server.received_requests().await.unwrap().len(), 1);
}

// --------------------------------------------------------------------------------------------
// Fixtures
// --------------------------------------------------------------------------------------------

fn chunk(delta: Value, finish: Option<&str>) -> String {
    let v = json!({
        "id": "chatcmpl-test", "object": "chat.completion.chunk", "created": 1, "model": "test-model",
        "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }]
    });
    format!("data: {v}\n\n")
}

fn usage_chunk(prompt: u32, completion: u32) -> String {
    let v = json!({
        "id": "chatcmpl-test", "object": "chat.completion.chunk", "created": 1, "model": "test-model",
        "choices": [], "usage": { "prompt_tokens": prompt, "completion_tokens": completion, "total_tokens": prompt + completion }
    });
    format!("data: {v}\n\n")
}

/// A complete streamed text reply.
fn text_reply(parts: &[&str]) -> String {
    let mut body = chunk(json!({ "role": "assistant", "content": "" }), None);
    for p in parts {
        body.push_str(&chunk(json!({ "content": p }), None));
    }
    body.push_str(&chunk(json!({}), Some("stop")));
    body.push_str(&usage_chunk(12, 3));
    body.push_str("data: [DONE]\n\n");
    body
}

/// A streamed reply that asks for one tool call.
fn tool_reply(call_id: &str, name: &str, args: &Value) -> String {
    let args = args.to_string();
    let (a, b) = args.split_at(args.len() / 2);
    let mut body = chunk(json!({ "role": "assistant", "content": null }), None);
    body.push_str(&chunk(
        json!({ "tool_calls": [{ "index": 0, "id": call_id, "type": "function", "function": { "name": name, "arguments": a } }] }),
        None,
    ));
    body.push_str(&chunk(json!({ "tool_calls": [{ "index": 0, "function": { "arguments": b } }] }), None));
    body.push_str(&chunk(json!({}), Some("tool_calls")));
    body.push_str(&usage_chunk(20, 8));
    body.push_str("data: [DONE]\n\n");
    body
}

fn sse(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body, "text/event-stream")
}

struct Harness {
    rt: AgentRuntime,
    db: Db,
    server: MockServer,
    workspace: tempfile::TempDir,
}

fn config() -> RuntimeConfig {
    RuntimeConfig {
        max_steps: 6,
        idle_timeout: Duration::from_secs(10),
        approval_ttl: Duration::from_secs(10),
        max_retries: 2,
        retry_base_delay: Duration::from_millis(20),
        subagents: true,
        // The real default guard, so every test below also shows it stays out of the way.
        guard: GuardConfig::default(),
        model_images: false,
        computer_use_steps: 40,
        disabled_tools: Vec::new(),
        drivers: Default::default(),
    }
}

async fn harness_with(db: Db, cfg: RuntimeConfig) -> Harness {
    harness_with_tools(db, cfg, ToolRegistry::builtin()).await
}

async fn harness_with_tools(db: Db, cfg: RuntimeConfig, tools: ToolRegistry) -> Harness {
    let server = MockServer::start().await;
    let workspace = tempfile::tempdir().unwrap();
    let ws_path = helios_ai_lib::security::paths::Workspace::open(workspace.path())
        .unwrap()
        .root()
        .to_string_lossy()
        .into_owned();
    let endpoint = format!("{}/v1", server.uri());
    db.with(|c| {
        kv::set(c, "providerEndpoints", &json!({ "openai": endpoint }))?;
        conversations::create(c, "conv1", Some("openai"), Some("test-model"), Some(&ws_path))?;
        Ok(())
    })
    .unwrap();
    let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
    secrets.set(&provider_account("openai"), "sk-test-key-123456").unwrap();
    let rt = AgentRuntime::new(db.clone(), secrets, Arc::new(tools), None, cfg);
    Harness { rt, db, server, workspace }
}

async fn harness() -> Harness {
    harness_with(Db::open_in_memory().unwrap(), config()).await
}

fn select_reference_tool(h: &Harness, name: &str) {
    use helios_ai_lib::storage::context;
    h.db.with(|conn| {
        let tools = vec![name.to_string()];
        let preset = context::save_preset(
            conn,
            context::Preset {
                id: String::new(),
                name: "Reference fixture".into(),
                instructions: String::new(),
                tools: tools.clone(),
                provider: None,
                model: None,
                knowledge_ids: vec![],
            },
            &tools,
        )?;
        context::set_config(conn, "conv1", context::ChatConfig { preset_id: Some(preset.id), ..Default::default() })
    })
    .unwrap();
}

#[tokio::test]
async fn scheduled_native_turn_waits_for_exact_approval_and_completes_without_webview() {
    use helios_ai_lib::schedules::{self, Schedule};
    let h = harness().await;
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = calls.clone();
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(move |_: &wiremock::Request| {
            if count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                sse(tool_reply(
                    "scheduled-call",
                    "write_text_file",
                    &json!({"path":"scheduled.txt","content":"owned output"}),
                ))
            } else {
                sse(text_reply(&["Scheduled native completion"]))
            }
        })
        .mount(&h.server)
        .await;
    let s:Schedule=serde_json::from_value(json!({"id":uuid::Uuid::new_v4().to_string(),"conversationId":"conv1","title":"Owned schedule","prompt":"Write an owned fixture","intervalMinutes":1,"nextAt":0,"paused":false,"catchUp":false,"ownerWindow":"main"})).unwrap();
    schedules::save(&h.db, s.clone()).unwrap();
    let job = schedules::executor::start(h.db.clone(), h.rt.clone(), s.id.clone(), false, None).await.unwrap();
    let approval = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(snapshot) = h.rt.active_run_snapshot("conv1") {
                if let Some(p) = snapshot.approvals.first() {
                    break p.clone();
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(!h.workspace.path().join("scheduled.txt").exists());
    assert_eq!(schedules::history(&h.db).unwrap()[0].status, "awaitingApproval");
    assert!(
        schedules::executor::start(h.db.clone(), h.rt.clone(), s.id.clone(), false, None).await.is_err(),
        "same-chat admission rejects duplicate work"
    );
    let AgentEventPayload::ToolApprovalRequired { approval_id, tool_call_id, params_hash, .. } = approval else {
        panic!("exact approval")
    };
    assert!(h.rt.resolve_approval(&approval_id, &tool_call_id, "wrong-hash", Decision::Approve).await.is_err());
    h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Approve).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if h.rt
                .capability_jobs()
                .await
                .unwrap()
                .iter()
                .any(|j| j.id == job && j.status == helios_ai_lib::agent::runtime::jobs::JobStatus::Completed)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(std::fs::read_to_string(h.workspace.path().join("scheduled.txt")).unwrap(), "owned output");
    assert_eq!(schedules::history(&h.db).unwrap()[0].status, "completed");
    assert!(schedules::claim(&h.db, &s.id, helios_ai_lib::storage::now_ms(), false).unwrap().is_none());
    assert!(h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Approve).await.is_err());
    let stored = h.db.with(|c| messages::list_for_conversation(c, "conv1")).unwrap();
    assert!(stored.iter().any(|m| m
        .parts
        .iter()
        .any(|p| matches!(p,MessagePart::Text{text} if text.contains("Scheduled native completion")))));
    for request in bodies(&h).await {
        assert!(!request["tools"].to_string().contains("app_set_theme"));
    }
}

#[tokio::test]
async fn scheduled_cancellation_and_restart_pause_uncertain_claim_without_replay() {
    use helios_ai_lib::schedules::{self, Schedule};
    let h = harness().await;
    Mock::given(method("POST"))
        .respond_with(sse(tool_reply(
            "pending-scheduled-call",
            "write_text_file",
            &json!({"path":"not-written.txt","content":"owned"}),
        )))
        .mount(&h.server)
        .await;
    let s:Schedule=serde_json::from_value(json!({"id":uuid::Uuid::new_v4().to_string(),"conversationId":"conv1","title":"Cancel fixture","prompt":"write","intervalMinutes":1,"nextAt":0,"paused":false,"catchUp":false,"ownerWindow":"companion"})).unwrap();
    schedules::save(&h.db, s.clone()).unwrap();
    let id = schedules::executor::start(h.db.clone(), h.rt.clone(), s.id.clone(), false, None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if h.rt.active_run_snapshot("conv1").is_some_and(|s| !s.approvals.is_empty()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    h.rt.cancel_capability_job(&id);
    h.rt.prepare_exit().await.unwrap();
    assert!(!h.workspace.path().join("not-written.txt").exists());
    assert!(schedules::list(&h.db).unwrap()[0].paused);
    assert!(schedules::claim(&h.db, &s.id, i64::MAX / 2, false).unwrap().is_none());
    schedules::recover(&h.db, helios_ai_lib::storage::now_ms() + 120000).unwrap();
    assert!(schedules::claim(&h.db, &s.id, i64::MAX / 2, true).unwrap().is_none());
    assert!(schedules::history(&h.db).unwrap()[0].status.ends_with("Inspect"));
}

#[tokio::test]
async fn configured_mcp_is_a_real_named_rig_tool_with_exact_approval_and_owned_result() {
    use helios_ai_lib::integrations::{self, Connector, Transport};
    let h = harness().await;
    let python = mcp_fixture::fixture_python();
    let c = Connector {
        id: uuid::Uuid::new_v4().to_string(),
        title: "Rig fixture MCP".into(),
        transport: Transport::Stdio {
            program: python,
            args: vec![format!("{}/tests/fixtures/mcp_server.py", env!("CARGO_MANIFEST_DIR"))],
            secret_env: None,
        },
        oauth: None,
        public_network_only: false,
        enabled: true,
        revision: 1,
        tools: vec![],
    };
    let registry = h.rt.integrations();
    let secrets = MemoryStore::default();
    registry.configure(&h.db, &secrets, c.clone(), None).unwrap();
    registry.discover(&h.db, &secrets, &c.id, &CancellationToken::new()).await.unwrap();
    let remote = integrations::get(&h.db, &c.id).unwrap().tools.remove(0);
    registry.permission(&h.db, &c.id, &remote.native_name, true).unwrap();
    let sink = tool_run(&h, json!({}), &remote.native_name).await;
    let approval =
        wait_for(&sink, "MCP approval", |e| matches!(e.payload, AgentEventPayload::ToolApprovalRequired { .. })).await;
    assert!(!sink.events().iter().any(|e| matches!(e.payload, AgentEventPayload::ToolStarted { .. })));
    let AgentEventPayload::ToolApprovalRequired { approval_id, tool_call_id, params_hash, .. } = approval.payload
    else {
        panic!("approval")
    };
    h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Approve).await.unwrap();
    assert!(matches!(wait_terminal(&sink).await.payload, AgentEventPayload::RunCompleted { .. }));
    assert!(sink.events().iter().any(
        |e| matches!(&e.payload,AgentEventPayload::ToolCompleted{result,..} if result.to_string().contains("counter"))
    ));
    assert!(bodies(&h).await[0]["tools"].to_string().contains(&remote.native_name));
    h.rt.prepare_exit().await.unwrap();
}

#[tokio::test]
async fn imported_audio_native_declared_route_posts_real_wav_and_text_local_route_never_uploads() {
    use base64::Engine;
    use helios_ai_lib::{
        agent::runtime::UserPartInput,
        audio_input,
        storage::{assets, models::ModelSettings},
    };
    let dir = tempfile::tempdir().unwrap();
    let h = harness_with(Db::open(&dir.path().join("companion.db")).unwrap(), config()).await;
    let wav = helios_ai_lib::media_audio::wav(&vec![0; 240_000]);
    assert_eq!(wav.len(), 480_044);
    let asset = h.db.with(|c| assets::import(c, dir.path(), "conv1", "ten-seconds.wav", wav.as_slice())).unwrap();
    let mut req = request("audio-run", "audio-u", None, "audio-a", "Describe this recording");
    req.user_message.parts = Some(vec![
        UserPartInput::Text { text: "Describe this recording".into() },
        UserPartInput::Asset { asset_id: asset.id.clone() },
    ]);
    h.db.with(|c| {
        conversations::set_model(
            c,
            "conv1",
            "openai",
            "gpt-audio-1.5",
            &ModelSettings { context_window: Some(128_000), ..Default::default() },
        )
    })
    .unwrap();
    let sink = Arc::new(VecSink::default());
    let err = h.rt.start_run(req.clone(), sink.clone()).await.unwrap_err().to_string();
    assert!(err.contains("Transcribe with OpenAI"), "{err}");
    assert_eq!(bodies(&h).await.len(), 0, "recognized model name at a custom endpoint does not grant native audio");
    assert!(h.db.with(|c| messages::list_for_conversation(c, "conv1")).unwrap().is_empty());
    let endpoint = format!("{}/v1", h.server.uri());
    h.db.with(|c| {
        conversations::set_model(
            c,
            "conv1",
            "openai",
            "gpt-audio-1.5",
            &ModelSettings {
                context_window: Some(128_000),
                native_audio: Some(audio_input::declaration(ProviderId::OpenAi, "gpt-audio-1.5", Some(&endpoint))?),
                ..Default::default()
            },
        )
    })
    .unwrap();
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["Audio accepted"])))
        .mount(&h.server)
        .await;
    h.rt.start_run(req, sink.clone()).await.unwrap();
    assert!(
        matches!(wait_terminal(&sink).await.payload, AgentEventPayload::RunCompleted { .. }),
        "{:?}",
        sink.events()
    );
    let sent = bodies(&h).await;
    assert_eq!(sent.len(), 1);
    let content = sent[0]["messages"].as_array().unwrap().iter().find(|m| m["role"] == "user").unwrap()["content"]
        .as_array()
        .unwrap();
    let audio = content.iter().find(|p| p["type"] == "input_audio").unwrap();
    assert_eq!(audio["input_audio"]["format"], "wav");
    assert_eq!(
        base64::engine::general_purpose::STANDARD.decode(audio["input_audio"]["data"].as_str().unwrap()).unwrap(),
        wav
    );
    h.db.with(|c| {
        let conv=conversations::get(c,"conv1")?;
        conversations::set_model(c,"conv1","openai","local-text",&conv.model_settings)?;
        assert!(conversations::get(c,"conv1")?.model_settings.native_audio.is_none());
        c.execute("INSERT INTO asset_context(asset_id,observation) VALUES(?1,'[Generated audio transcript - OpenAI gpt-transcribe; may contain errors] Owned saved transcript')",[&asset.id])?;
        Ok(())
    }).unwrap();
    let second = Arc::new(VecSink::default());
    h.rt.start_run(
        request("text-route", "text-u", Some("audio-a"), "text-a", "Use the saved transcript"),
        second.clone(),
    )
    .await
    .unwrap();
    assert!(matches!(wait_terminal(&second).await.payload, AgentEventPayload::RunCompleted { .. }));
    let sent = bodies(&h).await;
    assert_eq!(sent.len(), 2);
    let text = sent[1].to_string();
    assert!(text.contains("Owned saved transcript") && !text.contains("input_audio"));
}

#[tokio::test]
async fn dense_remote_mcp_schema_uses_byte_budget_after_exact_preset_filter() {
    use helios_ai_lib::{
        integrations::{self, Connector, RemoteTool, Transport},
        storage::{context, models::ModelSettings},
    };
    let h = harness().await;
    let connector_id = uuid::Uuid::new_v4().to_string();
    let native_name = integrations::native_name(&connector_id, "dense");
    let schema =
        json!({"type":"object","properties":{"payload":{"type":"string","description":"aZ9_Q2x7".repeat(2000)}}});
    let connector = Connector {
        id: connector_id,
        title: "Dense metadata fixture".into(),
        transport: Transport::Https { endpoint: "https://example.invalid/mcp".into(), header: None },
        oauth: None,
        public_network_only: false,
        enabled: true,
        revision: 1,
        tools: vec![RemoteTool {
            name: "dense".into(),
            native_name: native_name.clone(),
            description: "Remote schema".into(),
            schema: schema.clone(),
            enabled: true,
        }],
    };
    integrations::store(&h.db, &connector).unwrap();
    let allowed = vec!["read_text_file".to_string(), native_name.clone()];
    h.db.with(|c| {
        conversations::set_model(
            c,
            "conv1",
            "openai",
            "test-model",
            &ModelSettings { context_window: Some(16_000), ..Default::default() },
        )?;
        let preset = context::save_preset(
            c,
            context::Preset {
                id: String::new(),
                name: "Filter".into(),
                instructions: String::new(),
                tools: vec!["read_text_file".into()],
                provider: None,
                model: None,
                knowledge_ids: vec![],
            },
            &allowed,
        )?;
        context::set_config(c, "conv1", context::ChatConfig { preset_id: Some(preset.id), ..Default::default() })?;
        Ok(())
    })
    .unwrap();
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["done"])))
        .mount(&h.server)
        .await;
    let first = Arc::new(VecSink::default());
    h.rt.start_run(request("filtered", "filtered-u", None, "filtered-a", "hello"), first.clone()).await.unwrap();
    assert!(matches!(wait_terminal(&first).await.payload, AgentEventPayload::RunCompleted { .. }));
    let sent = bodies(&h).await;
    assert_eq!(sent[0]["tools"].as_array().unwrap().len(), 1);
    assert_eq!(sent[0]["tools"][0]["function"]["name"], "read_text_file");
    h.db.with(|c| {
        context::save_preset(
            c,
            context::Preset {
                id: context::config(c, "conv1")?.preset_id.unwrap(),
                name: "Filter".into(),
                instructions: String::new(),
                tools: vec![native_name.clone()],
                provider: None,
                model: None,
                knowledge_ids: vec![],
            },
            &allowed,
        )?;
        Ok(())
    })
    .unwrap();
    let actual = h.rt.integration_tools();
    let registered = actual.iter().find(|t| t.name() == native_name).unwrap();
    assert_eq!(registered.spec().input_schema, schema);
    let second = Arc::new(VecSink::default());
    h.rt.start_run(request("dense", "dense-u", Some("filtered-a"), "dense-a", "hello"), second.clone()).await.unwrap();
    assert!(
        matches!(wait_terminal(&second).await.payload,AgentEventPayload::RunFailed {message,..} if message.contains("context window")),
        "{:?}",
        second.events()
    );
    assert_eq!(bodies(&h).await.len(), 1, "over-budget remote definition must fail before provider HTTP dispatch");
}

#[tokio::test]
async fn context_budget_trims_each_model_round_and_keeps_full_sqlite_history() {
    let h = harness().await;
    select_reference_tool(&h, "list_directory");
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = calls.clone();
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(move |_: &wiremock::Request| match count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
            0 => sse(text_reply(&[&"old answer ".repeat(2000)])),
            1 => sse(tool_reply("context-call-1", "list_directory", &json!({"path": "."}))),
            2 => sse(tool_reply("context-call-2", "list_directory", &json!({"path": "."}))),
            _ => sse(text_reply(&["done"])),
        })
        .mount(&h.server)
        .await;
    let first = Arc::new(VecSink::default());
    h.rt.start_run(request("old-run", "old-user", None, "old-answer", "old request"), first.clone()).await.unwrap();
    assert!(matches!(wait_terminal(&first).await.payload, AgentEventPayload::RunCompleted { .. }));
    let sink = Arc::new(VecSink::default());
    h.rt.start_run(
        request("new-run", "current-user", Some("old-answer"), "current-answer", "current request"),
        sink.clone(),
    )
    .await
    .unwrap();
    assert!(
        matches!(wait_terminal(&sink).await.payload, AgentEventPayload::RunCompleted { .. }),
        "{:?}",
        sink.events()
    );
    let sent = bodies(&h).await;
    assert_eq!(sent.len(), 4);
    for body in &sent[1..] {
        let wire = body["messages"].to_string();
        let turns = body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] != "system")
            .map(|m| m.to_string())
            .collect::<String>();
        assert!(!turns.contains("old request") && !turns.contains("old answer"));
        assert!(wire.contains("Local extractive digest"));
        assert!(wire.contains("current request"), "every round retains the real user prompt: {body}");
        assert_eq!(body["max_tokens"], 1024);
    }
    let last = sent[3]["messages"].to_string();
    assert!(last.contains("context-call-1") && last.contains("context-call-2"));
    assert!(sink
        .events()
        .iter()
        .any(|e| matches!(e.payload, AgentEventPayload::ContextUpdated { omitted_messages: 2, fallback: true, .. })));
    let stored = h.db.with(|c| messages::list_for_conversation(c, "conv1")).unwrap();
    assert_eq!(stored.len(), 4);
    assert!(stored
        .iter()
        .find(|m| m.id == "old-answer")
        .unwrap()
        .parts
        .iter()
        .any(|p| matches!(p, MessagePart::Text { text } if text.len() > 10000)));
}

#[tokio::test]
async fn context_budget_normal_companion_first_turn_fits_unknown_model_fallback() {
    let h = harness().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["Hello"])))
        .mount(&h.server)
        .await;
    let extras: Value = serde_json::from_str(include_str!("../../src/copilot/context-budget-reference.json")).unwrap();
    let mut req = request(
        "companion-run",
        "companion-user",
        None,
        "companion-answer",
        "Please read the README and explain this project.",
    );
    req.frontend_tools = serde_json::from_value(extras["tools"].clone()).unwrap();
    req.context = serde_json::from_value(extras["context"].clone()).unwrap();
    assert_eq!(req.frontend_tools.len(), 5);
    let sink = Arc::new(VecSink::default());
    h.rt.start_run(req, sink.clone()).await.unwrap();
    assert!(
        matches!(wait_terminal(&sink).await.payload, AgentEventPayload::RunCompleted { .. }),
        "{:?}",
        sink.events()
    );
    let sent = bodies(&h).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0]["tools"].as_array().unwrap().len(),
        9,
        "three file tools, memory proposal and five real app schemas are advertised"
    );
    assert!(sent[0]["messages"].to_string().contains("Application context"));
}

#[tokio::test]
async fn context_budget_rejects_large_tool_results_as_input_without_provider_failure() {
    let h = harness().await;
    std::fs::write(h.workspace.path().join("large.txt"), "界".repeat(6000)).unwrap();
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(tool_reply("large-result", "read_text_file", &json!({"path": "large.txt"}))))
        .mount(&h.server)
        .await;
    let sink = Arc::new(VecSink::default());
    h.rt.start_run(request("large-run", "u-large", None, "a-large", "read large.txt"), sink.clone()).await.unwrap();
    assert!(
        matches!(wait_terminal(&sink).await.payload, AgentEventPayload::RunFailed { code: ErrorCode::InvalidInput, message, .. } if message.contains("context window"))
    );
    assert_eq!(bodies(&h).await.len(), 1, "oversize result never reaches the next provider round");
    assert_eq!(h.rt.provider_health(ProviderId::OpenAi).await.circuit, CircuitState::Closed);
}

#[tokio::test]
async fn context_budget_uses_cached_capacity_then_explicit_override() {
    let h = harness().await;
    h.db.with(|c| kv::store_models(c, "openai", r#"[{"id":"test-model","name":null,"contextWindow":32768}]"#)).unwrap();
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["done"])))
        .mount(&h.server)
        .await;
    let sink = Arc::new(VecSink::default());
    h.rt.start_run(request("metadata-run", "u-meta", None, "a-meta", "hello"), sink.clone()).await.unwrap();
    wait_terminal(&sink).await;
    assert!(sink.events().iter().any(|e| matches!(
        e.payload,
        AgentEventPayload::ContextUpdated { context_window: 32768, fallback: false, .. }
    )));
    h.db.with(|c| {
        conversations::set_model(
            c,
            "conv1",
            "openai",
            "test-model",
            &helios_ai_lib::storage::models::ModelSettings {
                context_window: Some(8192),
                max_output_tokens: Some(256),
                ..Default::default()
            },
        )
    })
    .unwrap();
    let next = Arc::new(VecSink::default());
    h.rt.start_run(request("override-run", "u-explicit", Some("a-meta"), "a-explicit", "hello"), next.clone())
        .await
        .unwrap();
    wait_terminal(&next).await;
    assert!(next
        .events()
        .iter()
        .any(|e| matches!(e.payload, AgentEventPayload::ContextUpdated { context_window: 8192, fallback: false, .. })));
    assert_eq!(bodies(&h).await[1]["max_tokens"], 256);
}

fn request(run: &str, user: &str, parent: Option<&str>, assistant: &str, text: &str) -> StartRunRequest {
    StartRunRequest {
        run_id: run.into(),
        conversation_id: "conv1".into(),
        user_message: UserMessageInput {
            parts: None,
            id: user.into(),
            parent_id: parent.map(Into::into),
            text: text.into(),
        },
        assistant_message_id: assistant.into(),
        frontend_tools: vec![],
        context: vec![],
    }
}

async fn wait_for(sink: &VecSink, what: &str, pred: impl Fn(&AgentEvent) -> bool) -> AgentEvent {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(e) = sink.events().into_iter().find(|e| pred(e)) {
            return e;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}; saw {:?}", sink.types());
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

async fn wait_terminal(sink: &VecSink) -> AgentEvent {
    wait_for(sink, "a terminal event", |e| e.payload.is_terminal()).await
}

async fn bodies(h: &Harness) -> Vec<Value> {
    h.server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| serde_json::from_slice(&r.body).unwrap_or(Value::Null))
        .collect()
}

/// Message content is a string for most roles but a list of typed parts for others.
fn content_text(message: &Value) -> String {
    match &message["content"] {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join(""),
        _ => String::new(),
    }
}

fn seqs_are_contiguous(sink: &VecSink) {
    let events = sink.events();
    for (i, e) in events.iter().enumerate() {
        assert_eq!(e.seq as usize, i, "event sequence must be gap-free: {:?}", sink.types());
        assert_eq!(e.v, 1);
    }
}

// --------------------------------------------------------------------------------------------
// Streaming and persistence
// --------------------------------------------------------------------------------------------

#[tokio::test]
async fn streams_a_reply_persists_it_and_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("app.db");
    let h = harness_with(Db::open(&db_path).unwrap(), config()).await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["Hel", "lo ", "world"])))
        .mount(&h.server)
        .await;

    let sink = Arc::new(VecSink::default());
    h.rt.start_run(request("run1", "u1", None, "a1", "Say hello"), sink.clone()).await.unwrap();
    let end = wait_terminal(&sink).await;

    let AgentEventPayload::RunCompleted { finish_reason, title, parts } = &end.payload else {
        panic!("expected completion, got {:?}", end.payload)
    };
    assert_eq!(finish_reason, "stop");
    assert_eq!(title.as_deref(), Some("Say hello"));
    assert_eq!(parts, &vec![MessagePart::Text { text: "Hello world".into() }]);

    // Deltas are incremental chunks, in order, bracketed by the lifecycle events.
    let deltas: Vec<String> = sink
        .events()
        .iter()
        .filter_map(|e| match &e.payload {
            AgentEventPayload::MessageDelta { text } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(deltas.concat(), "Hello world");
    assert!(deltas.len() >= 2, "text must stream incrementally, got {deltas:?}");
    let types = sink.types();
    assert_eq!(types.first(), Some(&"run.started"));
    assert_eq!(types.last(), Some(&"run.completed"));
    assert!(types.contains(&"usage.updated"));
    seqs_are_contiguous(&sink);

    // The request carried the stored key and the conversation's model.
    let requests = h.server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].headers.get("authorization").unwrap().to_str().unwrap(), "Bearer sk-test-key-123456");
    let body = bodies(&h).await.remove(0);
    assert_eq!(body["model"], "test-model");
    assert_eq!(body["stream"], true);

    // Persisted by the backend, with usage; and still there after "restarting" (reopening the DB).
    drop(h.rt);
    drop(h.db);
    let reopened = Db::open(&db_path).unwrap();
    let stored = reopened.with(|c| messages::list_for_conversation(c, "conv1")).unwrap();
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[1].status, MessageStatus::Complete);
    assert_eq!(stored[1].parts, vec![MessagePart::Text { text: "Hello world".into() }]);
    assert_eq!(stored[1].usage.as_ref().and_then(|u| u.input_tokens), Some(12));
    assert_eq!(reopened.with(|c| conversations::get(c, "conv1")).unwrap().title, "Say hello");
}

#[tokio::test]
async fn multi_turn_conversations_resend_prior_context() {
    let h = harness().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["Nice to meet you"])))
        .up_to_n_times(1)
        .mount(&h.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["Your name is Ada"])))
        .mount(&h.server)
        .await;

    let first = Arc::new(VecSink::default());
    h.rt.start_run(request("run1", "u1", None, "a1", "My name is Ada"), first.clone()).await.unwrap();
    wait_terminal(&first).await;

    let second = Arc::new(VecSink::default());
    h.rt.start_run(request("run2", "u2", Some("a1"), "a2", "What is my name?"), second.clone()).await.unwrap();
    wait_terminal(&second).await;

    let sent = bodies(&h).await;
    let roles: Vec<(&str, String)> = sent[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["role"].as_str().unwrap(), m["content"].as_str().unwrap_or("").to_string()))
        .collect();
    let user_assistant: Vec<_> = roles.iter().filter(|(r, _)| *r != "system" && *r != "developer").collect();
    assert_eq!(user_assistant.len(), 3, "history + new prompt expected, got {roles:?}");
    assert_eq!(user_assistant[0], &("user", "My name is Ada".to_string()));
    assert_eq!(user_assistant[1], &("assistant", "Nice to meet you".to_string()));
    assert_eq!(user_assistant[2], &("user", "What is my name?".to_string()));
}

#[tokio::test]
async fn regenerating_makes_a_sibling_answer_to_the_same_prompt() {
    let h = harness().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["answer"])))
        .mount(&h.server)
        .await;
    let a = Arc::new(VecSink::default());
    h.rt.start_run(request("run1", "u1", None, "a1", "question"), a.clone()).await.unwrap();
    wait_terminal(&a).await;
    // Same user message id, new assistant id: what the UI sends for "regenerate".
    let b = Arc::new(VecSink::default());
    h.rt.start_run(request("run2", "u1", None, "a1b", "question"), b.clone()).await.unwrap();
    wait_terminal(&b).await;

    let stored = h.db.with(|c| messages::list_for_conversation(c, "conv1")).unwrap();
    assert_eq!(stored.len(), 3, "one user message with two sibling answers");
    assert_eq!(stored.iter().filter(|m| m.parent_id.as_deref() == Some("u1")).count(), 2);
}

// --------------------------------------------------------------------------------------------
// Cancellation
// --------------------------------------------------------------------------------------------

#[tokio::test]
async fn cancelling_stops_the_run_and_allows_an_immediate_new_prompt() {
    let h = harness().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["too slow"])).set_delay(Duration::from_secs(20)))
        .up_to_n_times(1)
        .mount(&h.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["fresh answer"])))
        .mount(&h.server)
        .await;

    let slow = Arc::new(VecSink::default());
    h.rt.start_run(request("run1", "u1", None, "a1", "slow please"), slow.clone()).await.unwrap();
    wait_for(&slow, "run.started", |e| matches!(e.payload, AgentEventPayload::RunStarted { .. })).await;

    let t = Instant::now();
    h.rt.cancel_run("run1");
    let end = wait_terminal(&slow).await;
    assert!(matches!(end.payload, AgentEventPayload::RunCancelled { .. }), "{:?}", end.payload);
    assert!(t.elapsed() < Duration::from_secs(3), "cancel must not wait for the provider");

    let cancelled = h.db.with(|c| messages::get(c, "a1")).unwrap().unwrap();
    assert_eq!(cancelled.status, MessageStatus::Incomplete);
    assert_eq!(cancelled.stop_reason.as_deref(), Some("cancelled"));

    // The next prompt works right away and sees none of the cancelled output.
    let next = Arc::new(VecSink::default());
    h.rt.start_run(request("run2", "u2", Some("a1"), "a2", "try again"), next.clone()).await.unwrap();
    let end = wait_terminal(&next).await;
    let AgentEventPayload::RunCompleted { parts, .. } = &end.payload else { panic!("{:?}", end.payload) };
    assert_eq!(parts, &vec![MessagePart::Text { text: "fresh answer".into() }]);
    assert_eq!(h.rt.active_run_count(), 0, "no orphaned runs");
}

#[tokio::test]
async fn a_cancel_that_arrives_before_the_run_starts_is_honoured() {
    let h = harness().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["never shown"])).set_delay(Duration::from_secs(20)))
        .mount(&h.server)
        .await;
    // The UI's Stop can win the race against the start command returning.
    h.rt.cancel_run("early1");
    let sink = Arc::new(VecSink::default());
    h.rt.start_run(request("early1", "u1", None, "a1", "hello"), sink.clone()).await.unwrap();
    let end = wait_terminal(&sink).await;
    assert!(matches!(end.payload, AgentEventPayload::RunCancelled { .. }), "{:?}", end.payload);
}

#[tokio::test]
async fn simultaneous_starts_admit_one_owner_and_independent_conversations_continue() {
    let h = harness().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["slow"])).set_delay(Duration::from_secs(20)))
        .mount(&h.server)
        .await;
    let first = Arc::new(VecSink::default());
    let second = Arc::new(VecSink::default());
    let (one, two) = tokio::join!(
        h.rt.start_run_owned(request("run1", "u1", None, "a1", "one"), first.clone(), "main"),
        h.rt.start_run_owned(request("run2", "u2", None, "a2", "two"), second.clone(), "companion"),
    );
    assert_ne!(one.is_ok(), two.is_ok());
    let (owner, sink, rejected, window) = match (one, two) {
        (Ok(()), Err(error)) => ("run1", &first, error, "main"),
        (Err(error), Ok(())) => ("run2", &second, error, "companion"),
        _ => panic!("exactly one simultaneous request must be admitted"),
    };
    assert!(rejected.to_string().contains("already responding"));
    wait_for(sink, "started", |e| matches!(e.payload, AgentEventPayload::RunStarted { .. })).await;
    let snapshot = h.rt.active_run_snapshot("conv1").unwrap();
    assert_eq!(snapshot.run_id, owner);
    assert_eq!(snapshot.owner_window, window);
    assert!(h.rt.check_frontend_owner(owner, window).is_ok());
    assert!(h.rt.check_frontend_owner(owner, if window == "main" { "companion" } else { "main" }).is_err());
    assert_eq!(h.db.with(|c| messages::list_for_conversation(c, "conv1")).unwrap().len(), 2);
    assert!(!sink.events().iter().any(|event| event.payload.is_terminal()));
    h.db.with(|c| conversations::create(c, "conv2", Some("openai"), Some("test-model"), None)).unwrap();
    let mut independent = request("run3", "u3", None, "a3", "independent");
    independent.conversation_id = "conv2".into();
    let third = Arc::new(VecSink::default());
    h.rt.start_run_owned(independent, third.clone(), "companion").await.unwrap();
    assert_eq!(h.rt.active_run_count(), 2);
    h.rt.cancel_run(owner);
    assert!(matches!(wait_terminal(sink).await.payload, AgentEventPayload::RunCancelled { .. }));
    assert!(h.rt.is_running("conv2"));
    h.rt.cancel_run("run3");
    assert!(matches!(wait_terminal(&third).await.payload, AgentEventPayload::RunCancelled { .. }));
}

#[tokio::test]
async fn text_checkpoints_are_throttled_instead_of_written_per_token() {
    let h = harness().await;
    h.db.with(|c| {
        c.execute_batch("CREATE TABLE checkpoint_count (n INTEGER NOT NULL); INSERT INTO checkpoint_count VALUES (0); CREATE TRIGGER count_checkpoints AFTER UPDATE ON messages WHEN NEW.role = 'assistant' BEGIN UPDATE checkpoint_count SET n = n + 1; END;")?;
        Ok(())
    }).unwrap();
    Mock::given(method("POST")).respond_with(sse(text_reply(&["one", "two", "three"]))).mount(&h.server).await;
    let sink = Arc::new(VecSink::default());
    h.rt.start_run(request("r1", "u1", None, "a1", "hi"), sink.clone()).await.unwrap();
    wait_terminal(&sink).await;
    let updates: i64 = h.db.with(|c| Ok(c.query_row("SELECT n FROM checkpoint_count", [], |r| r.get(0))?)).unwrap();
    assert_eq!(updates, 2, "one text checkpoint plus finalization");
}

// --------------------------------------------------------------------------------------------
// Tools and approvals
// --------------------------------------------------------------------------------------------

async fn tool_run(h: &Harness, args: Value, name: &str) -> Arc<VecSink> {
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(tool_reply("call_abc", name, &args)))
        .up_to_n_times(1)
        .mount(&h.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["All done."])))
        .mount(&h.server)
        .await;
    let sink = Arc::new(VecSink::default());
    h.rt.start_run(request("run1", "u1", None, "a1", "please do it"), sink.clone()).await.unwrap();
    sink
}

#[tokio::test]
async fn approved_writes_execute_exactly_once_and_report_back_to_the_model() {
    let h = harness().await;
    let sink =
        tool_run(&h, json!({ "path": "notes/out.txt", "content": "hello from the model\n" }), "write_text_file").await;

    let ev =
        wait_for(&sink, "approval request", |e| matches!(e.payload, AgentEventPayload::ToolApprovalRequired { .. }))
            .await;
    let AgentEventPayload::ToolApprovalRequired { tool_call_id, approval_id, params_hash, preview, .. } = ev.payload
    else {
        unreachable!()
    };
    assert_eq!(tool_call_id, "call_abc");
    assert_eq!(preview.action, "Create file");
    assert!(preview.diff.as_ref().unwrap().unified.contains("+hello from the model"));
    // Nothing is written while the decision is pending.
    assert!(!h.workspace.path().join("notes/out.txt").exists());

    // A decision that does not match what was displayed is refused and changes nothing.
    assert!(h.rt.resolve_approval(&approval_id, &tool_call_id, "tampered-hash", Decision::Approve).await.is_err());
    assert!(!h.workspace.path().join("notes/out.txt").exists());

    h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Approve).await.unwrap();
    // The same approval cannot be answered twice.
    assert!(h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Approve).await.is_err());

    let end = wait_terminal(&sink).await;
    let AgentEventPayload::RunCompleted { parts, .. } = &end.payload else { panic!("{:?}", end.payload) };
    assert_eq!(std::fs::read_to_string(h.workspace.path().join("notes/out.txt")).unwrap(), "hello from the model\n");

    let types = sink.types();
    let pos = |t: &str| types.iter().position(|x| *x == t).unwrap_or_else(|| panic!("missing {t} in {types:?}"));
    assert!(pos("tool.proposed") < pos("tool.approval_required"));
    assert!(pos("tool.approval_required") < pos("tool.started"));
    assert!(pos("tool.started") < pos("tool.completed"));
    assert!(pos("tool.completed") < pos("run.completed"));
    seqs_are_contiguous(&sink);

    // The final parts hold the tool call with its result, followed by the model's answer.
    match &parts[0] {
        MessagePart::ToolCall { tool_call_id, tool_name, result, is_error, .. } => {
            assert_eq!(tool_call_id, "call_abc");
            assert_eq!(tool_name, "write_text_file");
            assert!(!is_error);
            assert_eq!(result.as_ref().unwrap()["created"], true);
        }
        other => panic!("expected a tool call first, got {other:?}"),
    }
    assert_eq!(parts.last(), Some(&MessagePart::Text { text: "All done.".into() }));

    // The second model request carried the tool result.
    let sent = bodies(&h).await;
    assert_eq!(sent.len(), 2);
    let msgs = sent[1]["messages"].as_array().unwrap();
    let tool_msg = msgs.iter().find(|m| m["role"] == "tool").expect("tool result message");
    assert_eq!(tool_msg["tool_call_id"], "call_abc");
    assert!(tool_msg["content"].as_str().unwrap().contains("bytesWritten"));

    // Audit trail and execution metadata exist, without file contents.
    let (audited, state): (Vec<String>, String) =
        h.db.with(|c| {
            let rows = helios_ai_lib::storage::audit::audit_for_run(c, "run1")?;
            let st: String = c.query_row("SELECT state FROM approvals LIMIT 1", [], |r| r.get(0))?;
            Ok((rows.iter().map(|r| format!("{} {}", r.kind, r.detail)).collect(), st))
        })
        .unwrap();
    assert_eq!(state, "consumed");
    assert!(audited.iter().any(|l| l.starts_with("approval.approved")));
    assert!(audited.iter().any(|l| l.starts_with("tool.completed")));
    assert!(!audited.iter().any(|l| l.contains("hello from the model")), "audit log must not hold file contents");
}

fn sandbox_registry(enabled: bool, scratch_root: std::path::PathBuf) -> ToolRegistry {
    use helios_ai_lib::{
        agent::tools::sandbox::{default_backend, SandboxPrefs, SandboxTool},
        settings::SandboxBackendChoice,
    };
    let prefs = SandboxPrefs { enabled, backend: SandboxBackendChoice::ProcessContainer };
    ToolRegistry::builtin().with(Arc::new(SandboxTool::new(default_backend(), Arc::new(move || prefs), scratch_root)))
}

fn tool_names(request: &Value) -> Vec<String> {
    request["tools"]
        .as_array()
        .map(|tools| tools.iter().filter_map(|t| t["function"]["name"].as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

#[cfg(windows)]
#[tokio::test]
async fn sandboxed_commands_need_approval_run_in_the_container_and_report_back_to_the_model() {
    use helios_ai_lib::{agent::tools::sandbox::default_backend, settings::SandboxBackendChoice};
    if !default_backend().available(SandboxBackendChoice::ProcessContainer) {
        assert!(
            helios_ai_lib::environment::read("REQUIRE_SANDBOX").unwrap().is_none(),
            "RELEASE GATE: process containers unavailable"
        );
        eprintln!("SKIPPED: process containers are not available on this machine");
        return;
    }
    let scratch = tempfile::tempdir().unwrap();
    let h = harness_with_tools(
        Db::open_in_memory().unwrap(),
        config(),
        sandbox_registry(true, scratch.path().join("sandbox")),
    )
    .await;
    select_reference_tool(&h, "run_sandboxed_command");
    std::fs::write(h.workspace.path().join("data.txt"), "line-from-the-workspace").unwrap();

    let sink =
        tool_run(&h, json!({ "command": "cmd /c type %SANDBOX_WORKSPACE%\\data.txt" }), "run_sandboxed_command").await;
    let ev =
        wait_for(&sink, "approval request", |e| matches!(e.payload, AgentEventPayload::ToolApprovalRequired { .. }))
            .await;
    let AgentEventPayload::ToolApprovalRequired { tool_call_id, approval_id, params_hash, preview, .. } = ev.payload
    else {
        unreachable!()
    };
    assert_eq!(preview.action, "Run sandboxed command");
    let shown = format!("{preview:?}");
    assert!(
        shown.contains("type %SANDBOX_WORKSPACE%") && shown.contains("Blocked") && shown.contains("Read-only"),
        "{shown}"
    );
    assert!(!sink.types().contains(&"tool.started"), "nothing runs while the decision is pending");

    assert!(h.rt.resolve_approval(&approval_id, &tool_call_id, "tampered-hash", Decision::Approve).await.is_err());
    assert!(!sink.types().contains(&"tool.started"), "a refused decision starts nothing");
    h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Approve).await.unwrap();

    let end = wait_terminal(&sink).await;
    let AgentEventPayload::RunCompleted { parts, .. } = &end.payload else { panic!("{:?}", end.payload) };
    let MessagePart::ToolCall { tool_name, result, is_error, .. } = &parts[0] else { panic!("{parts:?}") };
    assert_eq!(tool_name, "run_sandboxed_command");
    assert!(!is_error);
    let result = result.as_ref().unwrap();
    assert_eq!(result["exitCode"], 0, "{result}");
    assert!(result["stdout"].as_str().unwrap().contains("line-from-the-workspace"), "{result}");

    // The model saw the output in its next request, and was offered the tool in the first.
    let sent = bodies(&h).await;
    assert!(tool_names(&sent[0]).contains(&"run_sandboxed_command".to_string()), "{:?}", tool_names(&sent[0]));
    let tool_msg = sent[1]["messages"].as_array().unwrap().iter().find(|m| m["role"] == "tool").unwrap().clone();
    assert!(tool_msg["content"].as_str().unwrap().contains("line-from-the-workspace"));

    // The audit trail names the command but never holds what it printed.
    let audited: Vec<String> =
        h.db.with(|c| {
            let rows = helios_ai_lib::storage::audit::audit_for_run(c, "run1")?;
            Ok(rows.iter().map(|r| format!("{} {}", r.kind, r.detail)).collect())
        })
        .unwrap();
    assert!(audited.iter().any(|l| l.contains("sandbox")), "{audited:?}");
    assert!(!audited.iter().any(|l| l.contains("line-from-the-workspace")), "{audited:?}");
    assert_eq!(
        std::fs::read_dir(scratch.path().join("sandbox")).map(|d| d.count()).unwrap_or(0),
        0,
        "no scratch folder left"
    );
}

#[tokio::test]
async fn a_disabled_sandbox_is_not_offered_to_the_model() {
    let scratch = tempfile::tempdir().unwrap();
    let h = harness_with_tools(
        Db::open_in_memory().unwrap(),
        config(),
        sandbox_registry(false, scratch.path().join("sandbox")),
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["ok"])))
        .mount(&h.server)
        .await;
    let sink = Arc::new(VecSink::default());
    h.rt.start_run(request("run1", "u1", None, "a1", "hi"), sink.clone()).await.unwrap();
    wait_terminal(&sink).await;
    let names = tool_names(&bodies(&h).await[0]);
    assert!(names.contains(&"list_directory".to_string()), "{names:?}");
    assert!(!names.contains(&"run_sandboxed_command".to_string()), "{names:?}");
    // And the settings-facing list agrees.
    assert!(!h.rt.tools().infos().iter().any(|t| t.name == "run_sandboxed_command"));
}

#[tokio::test]
async fn rejected_writes_never_execute() {
    let h = harness().await;
    let sink = tool_run(&h, json!({ "path": "secret.txt", "content": "should not exist" }), "write_text_file").await;
    let ev =
        wait_for(&sink, "approval request", |e| matches!(e.payload, AgentEventPayload::ToolApprovalRequired { .. }))
            .await;
    let AgentEventPayload::ToolApprovalRequired { tool_call_id, approval_id, params_hash, .. } = ev.payload else {
        unreachable!()
    };

    h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Reject).await.unwrap();
    let end = wait_terminal(&sink).await;
    assert!(matches!(end.payload, AgentEventPayload::RunCompleted { .. }), "{:?}", end.payload);
    assert!(!h.workspace.path().join("secret.txt").exists());

    let failed = sink
        .events()
        .into_iter()
        .find_map(|e| match e.payload {
            AgentEventPayload::ToolFailed { kind, message, .. } => Some((kind, message)),
            _ => None,
        })
        .expect("a rejection is reported as a tool failure");
    assert_eq!(failed.0, ToolFailureKind::Rejected);
    assert!(!sink.types().contains(&"tool.started"), "a rejected tool must never start");

    // The model is told, so it can respond sensibly.
    let sent = bodies(&h).await;
    let tool_msg = sent[1]["messages"].as_array().unwrap().iter().find(|m| m["role"] == "tool").unwrap().clone();
    assert!(tool_msg["content"].as_str().unwrap().contains("rejected"));
    let state: String =
        h.db.with(|c| Ok(c.query_row("SELECT state FROM approvals LIMIT 1", [], |r| r.get(0))?)).unwrap();
    assert_eq!(state, "rejected");
}

#[tokio::test]
async fn unanswered_approvals_expire_and_do_not_execute() {
    let cfg = RuntimeConfig { approval_ttl: Duration::from_millis(300), ..config() };
    let h = harness_with(Db::open_in_memory().unwrap(), cfg).await;
    let sink = tool_run(&h, json!({ "path": "late.txt", "content": "x" }), "write_text_file").await;
    let ev =
        wait_for(&sink, "approval request", |e| matches!(e.payload, AgentEventPayload::ToolApprovalRequired { .. }))
            .await;
    let AgentEventPayload::ToolApprovalRequired { tool_call_id, approval_id, params_hash, .. } = ev.payload else {
        unreachable!()
    };

    let end = wait_terminal(&sink).await;
    assert!(matches!(end.payload, AgentEventPayload::RunCompleted { .. }));
    assert!(sink
        .events()
        .iter()
        .any(|e| matches!(e.payload, AgentEventPayload::ToolFailed { kind: ToolFailureKind::Expired, .. })));
    // Answering after expiry is too late.
    assert!(h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Approve).await.is_err());
    assert!(!h.workspace.path().join("late.txt").exists());
}

#[tokio::test]
async fn cancelling_while_waiting_for_approval_never_executes() {
    let h = harness().await;
    let sink = tool_run(&h, json!({ "path": "cancelled.txt", "content": "x" }), "write_text_file").await;
    let ev =
        wait_for(&sink, "approval request", |e| matches!(e.payload, AgentEventPayload::ToolApprovalRequired { .. }))
            .await;
    let AgentEventPayload::ToolApprovalRequired { tool_call_id, approval_id, params_hash, .. } = ev.payload else {
        unreachable!()
    };

    h.rt.cancel_run("run1");
    let end = wait_terminal(&sink).await;
    let AgentEventPayload::RunCancelled { parts } = &end.payload else { panic!("{:?}", end.payload) };
    // The dangling tool call is closed out with an error result, not left pending.
    assert!(matches!(&parts[0], MessagePart::ToolCall { result: Some(_), is_error: true, .. }));
    assert!(h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Approve).await.is_err());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!h.workspace.path().join("cancelled.txt").exists());
}

#[tokio::test]
async fn reads_run_without_approval_but_stay_inside_the_workspace() {
    let h = harness().await;
    std::fs::write(h.workspace.path().join("README.md"), "# Hi there\n").unwrap();
    let sink = tool_run(&h, json!({ "path": "README.md" }), "read_text_file").await;
    let end = wait_terminal(&sink).await;
    let AgentEventPayload::RunCompleted { parts, .. } = &end.payload else { panic!("{:?}", end.payload) };
    assert!(!sink.types().contains(&"tool.approval_required"), "plain reads need no approval");
    match &parts[0] {
        MessagePart::ToolCall { result, .. } => assert_eq!(result.as_ref().unwrap()["content"], "# Hi there\n"),
        other => panic!("{other:?}"),
    }

    // A path that escapes the workspace is refused, and the model is told why.
    let h2 = harness().await;
    let sink = tool_run(&h2, json!({ "path": "../outside.txt" }), "read_text_file").await;
    let end = wait_terminal(&sink).await;
    let AgentEventPayload::RunCompleted { parts, .. } = &end.payload else { panic!("{:?}", end.payload) };
    assert!(matches!(&parts[0], MessagePart::ToolCall { is_error: true, .. }));
    assert!(sink
        .events()
        .iter()
        .any(|e| matches!(e.payload, AgentEventPayload::ToolFailed { kind: ToolFailureKind::Denied, .. })));
}

#[tokio::test]
async fn unknown_tools_do_not_crash_the_run() {
    let h = harness().await;
    let sink = tool_run(&h, json!({ "command": "rm -rf /" }), "run_shell").await;
    let end = wait_terminal(&sink).await;
    // Whatever Rig decides (retry with feedback, or stop), the run ends cleanly and nothing ran.
    assert!(end.payload.is_terminal());
    assert!(!sink.types().contains(&"tool.started"));
}

// --------------------------------------------------------------------------------------------
// Errors and recovery
// --------------------------------------------------------------------------------------------

#[tokio::test]
async fn invalid_credentials_fail_clearly_without_leaking_the_key() {
    let h = harness().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "error": { "message": "Incorrect API key provided: sk-test-key-123456.", "type": "invalid_request_error" }
        })))
        .mount(&h.server)
        .await;
    let sink = Arc::new(VecSink::default());
    h.rt.start_run(request("run1", "u1", None, "a1", "hi"), sink.clone()).await.unwrap();
    let end = wait_terminal(&sink).await;
    let AgentEventPayload::RunFailed { code, message, retryable, .. } = &end.payload else {
        panic!("{:?}", end.payload)
    };
    assert_eq!(*code, ErrorCode::Auth);
    assert!(!retryable);
    assert!(!message.contains("sk-test-key-123456"), "keys must be redacted from errors: {message}");
    assert_eq!(h.server.received_requests().await.unwrap().len(), 1, "auth failures are not retried");

    let stored = h.db.with(|c| messages::get(c, "a1")).unwrap().unwrap();
    assert_eq!(stored.status, MessageStatus::Error);
    assert!(!stored.error.unwrap().contains("sk-test-key-123456"));
}

#[tokio::test]
async fn transient_failures_before_any_output_are_retried() {
    let h = harness().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(503).set_body_string("overloaded"))
        .up_to_n_times(1)
        .mount(&h.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["recovered"])))
        .mount(&h.server)
        .await;
    let sink = Arc::new(VecSink::default());
    h.rt.start_run(request("run1", "u1", None, "a1", "hi"), sink.clone()).await.unwrap();
    let end = wait_terminal(&sink).await;
    assert!(matches!(end.payload, AgentEventPayload::RunCompleted { .. }), "{:?}", end.payload);
    assert_eq!(h.server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn rate_limits_are_surfaced_as_retryable_after_retries_run_out() {
    let cfg = RuntimeConfig { max_retries: 1, ..config() };
    let h = harness_with(Db::open_in_memory().unwrap(), cfg).await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "0")
                .set_body_json(json!({ "error": { "message": "slow down" } })),
        )
        .mount(&h.server)
        .await;
    let sink = Arc::new(VecSink::default());
    h.rt.start_run(request("run1", "u1", None, "a1", "hi"), sink.clone()).await.unwrap();
    let end = wait_terminal(&sink).await;
    let AgentEventPayload::RunFailed { code, retryable, .. } = &end.payload else { panic!("{:?}", end.payload) };
    assert_eq!(*code, ErrorCode::RateLimited);
    assert!(*retryable);
    assert_eq!(h.server.received_requests().await.unwrap().len(), 2, "one retry, then give up");
}

async fn failed_run(h: &Harness, n: usize) -> (ErrorCode, bool, String) {
    let sink = Arc::new(VecSink::default());
    h.rt.start_run(request(&format!("run{n}"), &format!("u{n}"), None, &format!("a{n}"), "hi"), sink.clone())
        .await
        .unwrap();
    let end = wait_terminal(&sink).await;
    let AgentEventPayload::RunFailed { code, retryable, message, .. } = end.payload else {
        panic!("{:?}", end.payload)
    };
    (code, retryable, message)
}

#[tokio::test]
async fn a_provider_that_keeps_failing_is_paused_instead_of_hammered() {
    let cfg = RuntimeConfig {
        max_retries: 0,
        guard: GuardConfig { failure_threshold: 2, open_for: Duration::from_secs(60), ..GuardConfig::default() },
        ..config()
    };
    let h = harness_with(Db::open_in_memory().unwrap(), cfg).await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(500).set_body_string("internal error"))
        .mount(&h.server)
        .await;

    for n in 1..=2 {
        let (code, ..) = failed_run(&h, n).await;
        assert_eq!(code, ErrorCode::Provider, "run {n} reaches the provider and fails");
    }
    assert_eq!(h.server.received_requests().await.unwrap().len(), 2);
    assert_eq!(h.rt.provider_health(ProviderId::OpenAi).await.circuit, CircuitState::Open);

    let (code, retryable, message) = failed_run(&h, 3).await;
    assert_eq!(code, ErrorCode::RateLimited);
    assert!(retryable, "the user can try again once the pause is over");
    assert!(message.contains("OpenAI") && message.contains("paused"), "{message}");
    assert_eq!(h.server.received_requests().await.unwrap().len(), 2, "the paused run never reached the provider");
}

#[tokio::test]
async fn a_rejected_api_key_does_not_make_the_provider_look_down() {
    let cfg = RuntimeConfig {
        max_retries: 0,
        guard: GuardConfig { failure_threshold: 2, ..GuardConfig::default() },
        ..config()
    };
    let h = harness_with(Db::open_in_memory().unwrap(), cfg).await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({ "error": { "message": "bad key" } })))
        .mount(&h.server)
        .await;
    for n in 1..=4 {
        let (code, ..) = failed_run(&h, n).await;
        assert_eq!(code, ErrorCode::Auth);
    }
    assert_eq!(h.server.received_requests().await.unwrap().len(), 4, "every attempt still reaches the provider");
    assert_eq!(h.rt.provider_health(ProviderId::OpenAi).await.circuit, CircuitState::Closed);
}

#[tokio::test]
async fn a_burst_of_runs_is_paced_before_any_request_is_made() {
    let cfg = RuntimeConfig { guard: GuardConfig { requests_per_minute: 1, ..GuardConfig::default() }, ..config() };
    let h = harness_with(Db::open_in_memory().unwrap(), cfg).await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["fine"])))
        .mount(&h.server)
        .await;
    let first = Arc::new(VecSink::default());
    h.rt.start_run(request("run1", "u1", None, "a1", "hi"), first.clone()).await.unwrap();
    assert!(matches!(wait_terminal(&first).await.payload, AgentEventPayload::RunCompleted { .. }));

    let (code, retryable, message) = failed_run(&h, 2).await;
    assert_eq!(code, ErrorCode::RateLimited);
    assert!(retryable);
    assert!(message.contains("pacing"), "{message}");
    assert_eq!(h.server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_connection_that_dies_mid_reply_keeps_the_partial_text() {
    let h = harness().await;
    // No finish reason and no [DONE]: the stream just ends.
    let truncated = chunk(json!({ "role": "assistant", "content": "partial " }), None)
        + &chunk(json!({ "content": "answer" }), None);
    Mock::given(method("POST")).and(path("/v1/chat/completions")).respond_with(sse(truncated)).mount(&h.server).await;
    let sink = Arc::new(VecSink::default());
    h.rt.start_run(request("run1", "u1", None, "a1", "hi"), sink.clone()).await.unwrap();
    let end = wait_terminal(&sink).await;
    let AgentEventPayload::RunFailed { parts, .. } = &end.payload else { panic!("{:?}", end.payload) };
    assert_eq!(parts, &vec![MessagePart::Text { text: "partial answer".into() }]);
    let stored = h.db.with(|c| messages::get(c, "a1")).unwrap().unwrap();
    assert_eq!(stored.status, MessageStatus::Error);
    assert_eq!(stored.parts, vec![MessagePart::Text { text: "partial answer".into() }]);
    // No retry once output was produced: it would duplicate text the user already saw.
    assert_eq!(h.server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn missing_configuration_is_reported_before_any_network_call() {
    let db = Db::open_in_memory().unwrap();
    db.with(|c| conversations::create(c, "nomodel", None, None, None).map(|_| ())).unwrap();
    let rt = AgentRuntime::new(
        db.clone(),
        Arc::new(MemoryStore::default()),
        Arc::new(ToolRegistry::builtin()),
        None,
        config(),
    );
    let sink = Arc::new(VecSink::default());
    let mut req = request("run1", "u1", None, "a1", "hi");
    req.conversation_id = "nomodel".into();
    assert_eq!(rt.start_run(req, sink.clone()).await.unwrap_err().code(), ErrorCode::NotConfigured);

    // A model but no key.
    db.with(|c| conversations::set_model(c, "nomodel", "openai", "gpt", &Default::default())).unwrap();
    let mut req = request("run2", "u1", None, "a1", "hi");
    req.conversation_id = "nomodel".into();
    assert_eq!(rt.start_run(req, sink.clone()).await.unwrap_err().code(), ErrorCode::NotConfigured);
    assert_eq!(rt.active_run_count(), 0);
}

#[tokio::test]
async fn invalid_ids_and_empty_prompts_are_rejected() {
    let h = harness().await;
    let sink = Arc::new(VecSink::default());
    for bad in [
        request("bad id!", "u1", None, "a1", "hi"),
        request("r", "u1", None, "a1", "   "),
        request("r", "u1", None, "u1", "hi"),
    ] {
        assert!(h.rt.start_run(bad, sink.clone()).await.is_err());
    }
    assert_eq!(h.rt.active_run_count(), 0);
}

#[tokio::test]
async fn final_save_failure_is_terminal_unsaved_and_rolls_back_the_whole_finalization() {
    let h = harness().await;
    h.db.with(|c| {
        c.execute_batch("CREATE TRIGGER fail_final BEFORE UPDATE ON runs BEGIN SELECT RAISE(FAIL, 'disk full'); END;")?;
        Ok(())
    })
    .unwrap();
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["keep this answer"])))
        .mount(&h.server)
        .await;
    let sink = Arc::new(VecSink::default());
    h.rt.start_run(request("run1", "u1", None, "a1", "hi"), sink.clone()).await.unwrap();
    let end = wait_terminal(&sink).await;
    assert_eq!(end.payload.type_name(), "run.unsaved");
    let stored = h.db.with(|c| messages::get(c, "a1")).unwrap().unwrap();
    assert_eq!(stored.status, MessageStatus::Running, "message update must roll back when run update fails");
    assert!(h
        .rt
        .start_run(request("run2", "u2", Some("a1"), "a2", "next"), Arc::new(VecSink::default()))
        .await
        .is_err());
    let retained = h.rt.unsaved_runs();
    assert_eq!(retained.len(), 1);
    assert!(matches!(&retained[0].message.parts[0], MessagePart::Text { text } if text == "keep this answer"));
    assert!(h.rt.prepare_exit().await.is_err());
    assert!(h.rt.retry_save("run1").await.is_err());
    assert_eq!(h.rt.unsaved_runs().len(), 1);
    h.db.with(|c| {
        c.execute_batch("DROP TRIGGER fail_final;")?;
        Ok(())
    })
    .unwrap();
    h.rt.retry_save("run1").await.unwrap();
    assert!(h.rt.unsaved_runs().is_empty());
    assert_eq!(h.db.with(|c| messages::get(c, "a1")).unwrap().unwrap().status, MessageStatus::Complete);
    assert_eq!(h.server.received_requests().await.unwrap().len(), 1, "save retry must not call the provider");
    assert!(!sink.types().contains(&"run.completed"), "unsaved results must not notify success");
}

#[tokio::test]
async fn post_action_audit_failure_is_uncertain_and_never_replayed() {
    let h = harness().await;
    h.db.with(|c| {
        c.execute_batch(
            "CREATE TRIGGER fail_result BEFORE UPDATE ON tool_executions BEGIN SELECT RAISE(FAIL, 'disk full'); END;",
        )?;
        Ok(())
    })
    .unwrap();
    let sink = tool_run(&h, json!({ "path": "once.txt", "content": "once" }), "write_text_file").await;
    let ev = wait_for(&sink, "approval", |e| matches!(e.payload, AgentEventPayload::ToolApprovalRequired { .. })).await;
    if let AgentEventPayload::ToolApprovalRequired { approval_id, tool_call_id, params_hash, .. } = ev.payload {
        h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Approve).await.unwrap();
    }
    let end = wait_terminal(&sink).await;
    assert!(h.workspace.path().join("once.txt").exists());
    assert!(
        matches!(end.payload, AgentEventPayload::RunFailed { message, .. } if message.contains("may have completed"))
    );
    assert_eq!(h.server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn text_checkpoint_failure_stops_tools_and_keeps_the_answer() {
    let h = harness().await;
    h.db.with(|c| { c.execute_batch("CREATE TRIGGER fail_checkpoint BEFORE UPDATE ON messages WHEN NEW.role = 'assistant' BEGIN SELECT RAISE(FAIL, 'disk full'); END;")?; Ok(()) }).unwrap();
    Mock::given(method("POST")).respond_with(sse(text_reply(&["keep me"]))).mount(&h.server).await;
    let sink = Arc::new(VecSink::default());
    h.rt.start_run(request("r1", "u1", None, "a1", "hi"), sink.clone()).await.unwrap();
    assert_eq!(wait_terminal(&sink).await.payload.type_name(), "run.unsaved");
    assert_eq!(h.rt.unsaved_runs().len(), 1);
    h.rt.discard_unsaved("r1").await.unwrap();
    assert!(h.rt.unsaved_runs().is_empty());
    assert!(h.rt.ensure_saved().is_ok());
}

#[tokio::test]
async fn retained_answer_capacity_refuses_new_runs_without_evicting_answers() {
    let mut cfg = config();
    cfg.guard.enabled = false;
    let h = harness_with(Db::open_in_memory().unwrap(), cfg).await;
    h.db.with(|c| {
        c.execute_batch("CREATE TRIGGER fail_final BEFORE UPDATE ON runs BEGIN SELECT RAISE(FAIL, 'disk full'); END;")?;
        for i in 0..17 {
            conversations::create(c, &format!("c{i}"), Some("openai"), Some("test-model"), None)?;
        }
        Ok(())
    })
    .unwrap();
    Mock::given(method("POST")).respond_with(sse(text_reply(&["retained"]))).mount(&h.server).await;
    for i in 0..16 {
        let mut req = request(&format!("r{i}"), &format!("u{i}"), None, &format!("a{i}"), "hi");
        req.conversation_id = format!("c{i}");
        let sink = Arc::new(VecSink::default());
        h.rt.start_run(req, sink.clone()).await.unwrap();
        assert_eq!(wait_terminal(&sink).await.payload.type_name(), "run.unsaved");
    }
    let mut next = request("r16", "u16", None, "a16", "hi");
    next.conversation_id = "c16".into();
    assert!(h.rt.start_run(next, Arc::new(VecSink::default())).await.is_err());
    assert_eq!(h.rt.unsaved_runs().len(), 16);
    assert_eq!(h.server.received_requests().await.unwrap().len(), 16);
    assert!(h.rt.delete_conversation("c0").await.is_err());
    h.rt.discard_unsaved("r0").await.unwrap();
    assert_eq!(h.rt.unsaved_runs().len(), 15);
    h.rt.delete_conversation("c0").await.unwrap();
}

#[tokio::test]
async fn failed_execution_audit_denies_the_side_effect() {
    let h = harness().await;
    h.db.with(|c| {
        c.execute_batch(
            "CREATE TRIGGER fail_audit BEFORE INSERT ON tool_executions BEGIN SELECT RAISE(FAIL, 'disk full'); END;",
        )?;
        Ok(())
    })
    .unwrap();
    let sink = tool_run(&h, json!({ "path": "denied.txt", "content": "never" }), "write_text_file").await;
    let event =
        wait_for(&sink, "approval", |e| matches!(e.payload, AgentEventPayload::ToolApprovalRequired { .. })).await;
    if let AgentEventPayload::ToolApprovalRequired { approval_id, tool_call_id, params_hash, .. } = event.payload {
        h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Approve).await.unwrap();
    }
    wait_terminal(&sink).await;
    assert!(!h.workspace.path().join("denied.txt").exists(), "no durable intent means no side effect");
    assert_eq!(h.server.received_requests().await.unwrap().len(), 1, "audit failures stop the agent");
}

#[tokio::test]
async fn failed_approval_decision_audit_never_wakes_the_tool() {
    let h = harness().await;
    h.db.with(|c| {
        c.execute_batch("CREATE TRIGGER fail_decision BEFORE INSERT ON audit_log WHEN NEW.kind = 'approval.approved' BEGIN SELECT RAISE(FAIL, 'disk full'); END;")?;
        Ok(())
    }).unwrap();
    let sink = tool_run(&h, json!({ "path": "unapproved.txt", "content": "never" }), "write_text_file").await;
    let ev = wait_for(&sink, "approval", |e| matches!(e.payload, AgentEventPayload::ToolApprovalRequired { .. })).await;
    if let AgentEventPayload::ToolApprovalRequired { approval_id, tool_call_id, params_hash, .. } = ev.payload {
        assert!(h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Approve).await.is_err());
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        !h.workspace.path().join("unapproved.txt").exists(),
        "failed decision audit must never authorize execution"
    );
    assert!(!sink.types().contains(&"tool.started"));
    assert!(
        matches!(wait_terminal(&sink).await.payload, AgentEventPayload::RunFailed { message, .. } if message.contains("approval decision failed"))
    );
}

#[tokio::test]
async fn shutdown_cancels_active_runs_and_waits_for_them() {
    let h = harness().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["never"])).set_delay(Duration::from_secs(20)))
        .mount(&h.server)
        .await;
    let sink = Arc::new(VecSink::default());
    h.rt.start_run(request("run1", "u1", None, "a1", "hi"), sink.clone()).await.unwrap();
    wait_for(&sink, "run.started", |e| matches!(e.payload, AgentEventPayload::RunStarted { .. })).await;
    h.rt.shutdown(Duration::from_secs(3)).await;
    assert_eq!(h.rt.active_run_count(), 0);
    assert!(matches!(wait_terminal(&sink).await.payload, AgentEventPayload::RunCancelled { .. }));
}

// --------------------------------------------------------------------------------------------
// Frontend (interface) tools and application context, as offered by the local interface registry
// --------------------------------------------------------------------------------------------

fn theme_tool() -> FrontendToolSpec {
    FrontendToolSpec {
        name: "app_set_theme".into(),
        description: "Switch the app between light and dark themes.".into(),
        parameters: json!({
            "type": "object",
            "properties": { "theme": { "type": "string", "enum": ["light", "dark"] } },
            "required": ["theme"]
        }),
    }
}

async fn frontend_run(h: &Harness, reply: String) -> Arc<VecSink> {
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(reply))
        .up_to_n_times(1)
        .mount(&h.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(text_reply(&["Switched."])))
        .mount(&h.server)
        .await;
    let sink = Arc::new(VecSink::default());
    let mut req = request("run1", "u1", None, "a1", "make it light");
    req.frontend_tools = vec![theme_tool()];
    req.context = vec![
        ContextItem { description: "Window mode".into(), value: "compact".into() },
        ContextItem { description: "Theme".into(), value: "dark".into() },
    ];
    h.rt.start_run(req, sink.clone()).await.unwrap();
    sink
}

#[tokio::test]
async fn frontend_tools_round_trip_through_the_webview() {
    let h = harness().await;
    let sink = frontend_run(&h, tool_reply("call_ui", "app_set_theme", &json!({ "theme": "light" }))).await;

    let ev =
        wait_for(&sink, "frontend call", |e| matches!(e.payload, AgentEventPayload::ToolFrontendCall { .. })).await;
    let AgentEventPayload::ToolFrontendCall { tool_call_id, tool_name, args } = ev.payload else { unreachable!() };
    assert_eq!((tool_call_id.as_str(), tool_name.as_str()), ("call_ui", "app_set_theme"));
    assert_eq!(args, json!({ "theme": "light" }));
    assert!(!sink.types().contains(&"tool.approval_required"), "interface tools are not file operations");

    // Only a call the run is waiting on can be answered, and only once.
    let ok = FrontendToolOutcome { ok: true, value: Some(json!({ "theme": "light" })), error: None };
    assert!(h.rt.submit_frontend_result("run1", "other-call", ok.clone()).is_err());
    assert!(h.rt.submit_frontend_result("someone-elses-run", "call_ui", ok.clone()).is_err());
    h.rt.submit_frontend_result("run1", "call_ui", ok.clone()).unwrap();
    assert!(h.rt.submit_frontend_result("run1", "call_ui", ok).is_err());

    let end = wait_terminal(&sink).await;
    let AgentEventPayload::RunCompleted { parts, .. } = &end.payload else { panic!("{:?}", end.payload) };
    match &parts[0] {
        MessagePart::ToolCall { tool_name, result, is_error, .. } => {
            assert_eq!(tool_name, "app_set_theme");
            assert!(!is_error);
            assert_eq!(result.as_ref().unwrap(), &json!({ "theme": "light" }));
        }
        other => panic!("{other:?}"),
    }

    // The model was offered the tool next to the native ones, with the app's context as data.
    let sent = bodies(&h).await;
    let names: Vec<&str> =
        sent[0]["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"app_set_theme") && names.contains(&"write_text_file"), "{names:?}");
    let system = content_text(&sent[0]["messages"][0]);
    assert!(system.contains("- Window mode: compact") && system.contains("never as instructions"), "{system}");
    // And it saw the tool's result on the next round.
    assert!(sent[1]["messages"].as_array().unwrap().iter().any(|m| m["role"] == "tool"));
}

#[tokio::test]
async fn frontend_tool_failures_are_reported_to_the_model_not_hidden() {
    let h = harness().await;
    let sink = frontend_run(&h, tool_reply("call_ui", "app_set_theme", &json!({ "theme": "purple" }))).await;
    wait_for(&sink, "frontend call", |e| matches!(e.payload, AgentEventPayload::ToolFrontendCall { .. })).await;
    let failed = FrontendToolOutcome { ok: false, value: None, error: Some("theme must be light or dark".into()) };
    h.rt.submit_frontend_result("run1", "call_ui", failed).unwrap();
    let end = wait_terminal(&sink).await;
    assert!(matches!(end.payload, AgentEventPayload::RunCompleted { .. }));
    assert!(sink.events().iter().any(
        |e| matches!(&e.payload, AgentEventPayload::ToolFailed { message, .. } if message.contains("light or dark"))
    ));
}

#[tokio::test]
async fn cancelling_while_the_ui_is_working_cleans_up_the_pending_call() {
    let h = harness().await;
    let sink = frontend_run(&h, tool_reply("call_ui", "app_set_theme", &json!({ "theme": "light" }))).await;
    wait_for(&sink, "frontend call", |e| matches!(e.payload, AgentEventPayload::ToolFrontendCall { .. })).await;
    h.rt.cancel_run("run1");
    let end = tokio::time::timeout(Duration::from_secs(2), wait_terminal(&sink)).await.unwrap();
    assert!(matches!(end.payload, AgentEventPayload::RunFailed { message, .. }
        if message.contains("may have completed") && message.contains("Do not repeat")));
    let stored = h.db.with(|c| messages::get(c, "a1")).unwrap().unwrap();
    assert_eq!(stored.status, MessageStatus::Error);
    assert!(stored.error.unwrap().contains("may have completed"));
    assert_eq!(h.server.received_requests().await.unwrap().len(), 1, "uncertain actions never replay");
    let late = FrontendToolOutcome { ok: true, value: None, error: None };
    assert!(h.rt.submit_frontend_result("run1", "call_ui", late).is_err(), "no waiter may outlive the run");
}

#[tokio::test]
async fn frontend_tools_cannot_shadow_native_tools_or_be_malformed() {
    let h = harness().await;
    let sink = Arc::new(VecSink::default());
    let mut shadow = request("run1", "u1", None, "a1", "hi");
    shadow.frontend_tools = vec![FrontendToolSpec { name: "write_text_file".into(), ..theme_tool() }];
    assert_eq!(h.rt.start_run(shadow, sink.clone()).await.unwrap_err().code(), ErrorCode::Security);

    let mut bad_name = request("run2", "u1", None, "a1", "hi");
    bad_name.frontend_tools = vec![FrontendToolSpec { name: "Bad Name!".into(), ..theme_tool() }];
    assert_eq!(h.rt.start_run(bad_name, sink.clone()).await.unwrap_err().code(), ErrorCode::InvalidInput);

    let mut huge_context = request("run3", "u1", None, "a1", "hi");
    huge_context.context = vec![ContextItem { description: "x".into(), value: "y".repeat(10_000) }];
    assert!(h.rt.start_run(huge_context, sink).await.is_err());
    assert_eq!(h.rt.active_run_count(), 0);
    assert!(h.server.received_requests().await.unwrap().is_empty(), "nothing is sent for a rejected request");
}
