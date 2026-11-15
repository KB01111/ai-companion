//! Harness-driven runs: an external agent loop (Pi Durable) asks Rust for ONE model turn and ONE
//! tool call at a time. Rust must keep owning keys, the provider guard, tools, approvals, the
//! sandbox, audit and persisted history, exactly as it does for the Rig loop.

use std::{sync::Arc, time::Duration};

use helios_ai_lib::{
    agent::{
        events::{AgentEvent, AgentEventPayload, VecSink},
        permissions::Decision,
        providers::guard::GuardConfig,
        runtime::{
            frontend::{FrontendToolOutcome, FrontendToolSpec},
            AgentRuntime, HarnessOutcome, HarnessOutcomeKind, RuntimeConfig, StartRunRequest, UserMessageInput,
        },
        tools::ToolRegistry,
    },
    security::secrets::{provider_account, MemoryStore, SecretStore},
    settings::AgentHarness,
    storage::{
        audit, conversations, kv, messages,
        models::{MessagePart, MessageStatus},
        Db,
    },
};
use serde_json::{json, Value};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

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

fn text_reply(parts: &[&str]) -> ResponseTemplate {
    let mut body = chunk(json!({ "role": "assistant", "content": "" }), None);
    for p in parts {
        body.push_str(&chunk(json!({ "content": p }), None));
    }
    body.push_str(&chunk(json!({}), Some("stop")));
    body.push_str(&usage_chunk(12, 3));
    body.push_str("data: [DONE]\n\n");
    ResponseTemplate::new(200).set_body_raw(body, "text/event-stream")
}

fn tool_reply(call_id: &str, name: &str, args: &Value) -> ResponseTemplate {
    let mut body = chunk(json!({ "role": "assistant", "content": null }), None);
    body.push_str(&chunk(
        json!({ "tool_calls": [{ "index": 0, "id": call_id, "type": "function",
            "function": { "name": name, "arguments": args.to_string() } }] }),
        None,
    ));
    body.push_str(&chunk(json!({}), Some("tool_calls")));
    body.push_str(&usage_chunk(20, 8));
    body.push_str("data: [DONE]\n\n");
    ResponseTemplate::new(200).set_body_raw(body, "text/event-stream")
}

struct Harness {
    rt: AgentRuntime,
    db: Db,
    server: MockServer,
    workspace: tempfile::TempDir,
}

async fn harness() -> Harness {
    let db = Db::open_in_memory().unwrap();
    let server = MockServer::start().await;
    let workspace = tempfile::tempdir().unwrap();
    let ws_path = helios_ai_lib::security::paths::Workspace::open(workspace.path())
        .unwrap()
        .root()
        .to_string_lossy()
        .into_owned();
    db.with(|c| {
        kv::set(c, "providerEndpoints", &json!({ "openai": format!("{}/v1", server.uri()) }))?;
        conversations::create(c, "conv1", Some("openai"), Some("test-model"), Some(&ws_path))?;
        Ok(())
    })
    .unwrap();
    let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
    secrets.set(&provider_account("openai"), "sk-test-key-123456").unwrap();
    let cfg = RuntimeConfig {
        max_steps: 6,
        idle_timeout: Duration::from_secs(10),
        approval_ttl: Duration::from_secs(10),
        max_retries: 2,
        retry_base_delay: Duration::from_millis(20),
        subagents: true,
        guard: GuardConfig::default(),
        model_images: false,
        computer_use_steps: 40,
        disabled_tools: Vec::new(),
        drivers: Default::default(),
    };
    let rt = AgentRuntime::new(db.clone(), secrets, Arc::new(ToolRegistry::builtin()), None, cfg);
    Harness { rt, db, server, workspace }
}

fn request(run: &str) -> StartRunRequest {
    StartRunRequest {
        run_id: run.into(),
        conversation_id: "conv1".into(),
        user_message: UserMessageInput { parts: None, id: "u1".into(), parent_id: None, text: "please do it".into() },
        assistant_message_id: "a1".into(),
        frontend_tools: vec![],
        context: vec![],
    }
}

async fn start(h: &Harness, run: &str, seed: Vec<MessagePart>) -> Arc<VecSink> {
    let sink = Arc::new(VecSink::default());
    h.rt.start_harness_run(request(run), sink.clone(), "main", AgentHarness::PiDurable, seed).await.unwrap();
    sink
}

async fn wait_for(sink: &VecSink, what: &str, pred: impl Fn(&AgentEvent) -> bool) -> AgentEvent {
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(e) = sink.events().into_iter().find(|e| pred(e)) {
            return e;
        }
        assert!(std::time::Instant::now() < deadline, "timed out waiting for {what}; saw {:?}", sink.types());
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

fn completed() -> HarnessOutcome {
    HarnessOutcome { kind: HarnessOutcomeKind::Completed, finish_reason: Some("stop".into()), message: None }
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

#[tokio::test]
async fn a_harness_drives_turns_and_gated_tools_while_rust_keeps_history_audit_and_keys() {
    let h = harness().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(tool_reply("call_abc", "write_text_file", &json!({ "path": "out.txt", "content": "hi\n" })))
        .up_to_n_times(1)
        .mount(&h.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(text_reply(&["All ", "done."]))
        .mount(&h.server)
        .await;

    let sink = start(&h, "run1", vec![]).await;
    wait_for(&sink, "run.started", |e| matches!(e.payload, AgentEventPayload::RunStarted { .. })).await;

    let info = h.rt.harness_run_info("run1").await.unwrap();
    assert_eq!(info.model, "test-model");
    assert!(info.tools.iter().any(|t| t.name == "write_text_file" && !t.interface));
    let info_json = serde_json::to_string(&info).unwrap();
    assert!(!info_json.contains("sk-test-key"), "keys never reach the harness");

    let turn = h.rt.harness_turn("run1").await.unwrap();
    assert_eq!(turn.finish_reason, "tool_use");
    assert_eq!(turn.tool_calls.len(), 1);
    assert_eq!(turn.tool_calls[0].id, "call_abc");

    // The tool is gated: it blocks on an approval bound to the displayed parameters.
    let rt = h.rt.clone();
    let call = turn.tool_calls[0].clone();
    let tool = tokio::spawn(async move { rt.harness_tool("run1", &call.id, &call.name, call.arguments).await });
    let approval =
        wait_for(&sink, "approval", |e| matches!(e.payload, AgentEventPayload::ToolApprovalRequired { .. })).await;
    assert!(!h.workspace.path().join("out.txt").exists(), "nothing runs before approval");
    let AgentEventPayload::ToolApprovalRequired { approval_id, tool_call_id, params_hash, .. } = approval.payload
    else {
        unreachable!()
    };
    assert!(h.rt.resolve_approval(&approval_id, &tool_call_id, "wrong-hash", Decision::Approve).await.is_err());
    h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Approve).await.unwrap();
    let result = tool.await.unwrap().unwrap();
    assert!(!result.is_error);
    assert_eq!(std::fs::read_to_string(h.workspace.path().join("out.txt")).unwrap(), "hi\n");

    let last = h.rt.harness_turn("run1").await.unwrap();
    assert_eq!(last.text, "All done.");
    assert!(last.tool_calls.is_empty());
    h.rt.harness_finish("run1", completed()).await.unwrap();

    let end = wait_for(&sink, "terminal", |e| e.payload.is_terminal()).await;
    assert!(matches!(end.payload, AgentEventPayload::RunCompleted { .. }));
    // Every event came from the one Rust-side sequence.
    let seqs: Vec<u32> = sink.events().iter().map(|e| e.seq).collect();
    assert_eq!(seqs, (0..seqs.len() as u32).collect::<Vec<_>>());

    // The second provider request carried the tool result, rebuilt from Rust's own record.
    let sent = bodies(&h).await;
    assert!(sent[1].to_string().contains("call_abc"));
    // And the key only ever went to the provider.
    let requests = h.server.received_requests().await.unwrap();
    assert!(requests
        .iter()
        .all(|r| r.headers.get("authorization").is_some_and(|v| v.to_str().unwrap().contains("sk-test-key"))));

    // History: the finished turn is persisted by Rust, and the audit trail names the harness.
    let stored = h.db.with(|c| messages::get(c, "a1")).unwrap().unwrap();
    assert_eq!(stored.status, MessageStatus::Complete);
    assert!(stored.parts.iter().any(|p| matches!(p, MessagePart::Text { text } if text == "All done.")));
    assert!(stored.parts.iter().any(
        |p| matches!(p, MessagePart::ToolCall { tool_call_id, result: Some(_), .. } if tool_call_id == "call_abc")
    ));
    let audit_rows = h.db.with(|c| audit::audit_for_run(c, "run1")).unwrap();
    assert!(audit_rows.iter().any(|r| r.kind == "run.harness" && r.detail["harness"] == "piDurable"));
    assert!(!h.rt.is_running("conv1"));
}

#[tokio::test]
async fn a_denied_tool_never_runs_and_the_model_sees_the_refusal() {
    let h = harness().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(tool_reply("call_no", "write_text_file", &json!({ "path": "no.txt", "content": "x" })))
        .up_to_n_times(1)
        .mount(&h.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(text_reply(&["Understood."]))
        .mount(&h.server)
        .await;
    let sink = start(&h, "run2", vec![]).await;
    let turn = h.rt.harness_turn("run2").await.unwrap();
    let rt = h.rt.clone();
    let call = turn.tool_calls[0].clone();
    let tool = tokio::spawn(async move { rt.harness_tool("run2", &call.id, &call.name, call.arguments).await });
    let approval =
        wait_for(&sink, "approval", |e| matches!(e.payload, AgentEventPayload::ToolApprovalRequired { .. })).await;
    let AgentEventPayload::ToolApprovalRequired { approval_id, tool_call_id, params_hash, .. } = approval.payload
    else {
        unreachable!()
    };
    h.rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Reject).await.unwrap();
    let result = tool.await.unwrap().unwrap();
    assert!(result.is_error);
    assert!(!h.workspace.path().join("no.txt").exists());
    // The refusal is part of the context of the next model turn.
    assert_eq!(h.rt.harness_turn("run2").await.unwrap().text, "Understood.");
    let second = &bodies(&h).await[1];
    assert!(
        second["messages"].as_array().unwrap().iter().any(|m| m["role"] == "tool"
            && m["content"].to_string().contains(&serde_json::to_string(&result.content).unwrap()[1..8])),
        "{second}"
    );
    h.rt.harness_finish("run2", completed()).await.unwrap();
}

#[tokio::test]
async fn cancelling_stops_the_turn_and_the_run_ends_cancelled_with_its_parts() {
    let h = harness().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(text_reply(&["partial"]).set_delay(Duration::from_secs(5)))
        .mount(&h.server)
        .await;
    let sink = start(&h, "run3", vec![]).await;
    wait_for(&sink, "run.started", |e| matches!(e.payload, AgentEventPayload::RunStarted { .. })).await;
    let rt = h.rt.clone();
    let turn = tokio::spawn(async move { rt.harness_turn("run3").await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    h.rt.cancel_run("run3");
    let tr = turn.await.unwrap();
    assert!(tr.is_err());
    h.rt.harness_finish(
        "run3",
        HarnessOutcome { kind: HarnessOutcomeKind::Cancelled, finish_reason: None, message: None },
    )
    .await
    .unwrap();
    let end = wait_for(&sink, "terminal", |e| e.payload.is_terminal()).await;
    assert!(matches!(end.payload, AgentEventPayload::RunCancelled { .. }));
    assert!(h.rt.harness_turn("run3").await.is_err(), "a finished run accepts no more turns");
}

#[tokio::test]
async fn a_cancelled_run_whose_harness_never_reports_back_is_still_ended() {
    let h = harness().await;
    let sink = start(&h, "run4", vec![]).await;
    wait_for(&sink, "run.started", |e| matches!(e.payload, AgentEventPayload::RunStarted { .. })).await;
    h.rt.cancel_run("run4");
    tokio::time::timeout(Duration::from_secs(20), async {
        wait_for(&sink, "terminal", |e| e.payload.is_terminal()).await
    })
    .await
    .expect("the backstop ends the run");
    assert!(!h.rt.is_running("conv1"));
}

#[tokio::test]
async fn a_recovered_run_continues_with_the_context_it_already_produced() {
    let h = harness().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(text_reply(&["Recovered."]))
        .mount(&h.server)
        .await;
    let seed = vec![MessagePart::ToolCall {
        tool_call_id: "call_seed".into(),
        tool_name: "list_directory".into(),
        args: json!({}),
        args_text: "{}".into(),
        result: Some(json!("seeded-result-marker")),
        is_error: false,
    }];
    let sink = start(&h, "run5", seed).await;
    let turn = h.rt.harness_turn("run5").await.unwrap();
    assert_eq!(turn.text, "Recovered.");
    h.rt.harness_finish("run5", completed()).await.unwrap();
    wait_for(&sink, "terminal", |e| e.payload.is_terminal()).await;
    assert!(bodies(&h).await[0].to_string().contains("seeded-result-marker"));
    let stored = h.db.with(|c| messages::get(c, "a1")).unwrap().unwrap();
    assert!(stored
        .parts
        .iter()
        .any(|p| matches!(p, MessagePart::ToolCall { tool_call_id, .. } if tool_call_id == "call_seed")));
}

#[tokio::test]
async fn unknown_runs_and_unavailable_tools_are_refused() {
    let h = harness().await;
    assert!(h.rt.harness_turn("nope").await.is_err());
    let _sink = start(&h, "run6", vec![]).await;
    assert!(h.rt.harness_tool("run6", "c1", "not_a_tool", json!({})).await.is_err());
    h.rt.harness_finish("run6", completed()).await.unwrap();
}

#[tokio::test]
async fn interface_tools_run_in_the_webview_through_the_same_command() {
    let h = harness().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(tool_reply("call_ui", "app_set_theme", &json!({ "theme": "light" })))
        .up_to_n_times(1)
        .mount(&h.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(text_reply(&["Switched."]))
        .mount(&h.server)
        .await;
    let mut req = request("run7");
    req.frontend_tools = vec![FrontendToolSpec {
        name: "app_set_theme".into(),
        description: "Switch the app between light and dark themes.".into(),
        parameters: json!({
            "type": "object",
            "properties": { "theme": { "type": "string", "enum": ["light", "dark"] } },
            "required": ["theme"]
        }),
    }];
    let sink = Arc::new(VecSink::default());
    h.rt.start_harness_run(req, sink.clone(), "main", AgentHarness::PiDurable, vec![]).await.unwrap();
    let info = h.rt.harness_run_info("run7").await.unwrap();
    assert!(info.tools.iter().any(|t| t.name == "app_set_theme" && t.interface));

    let turn = h.rt.harness_turn("run7").await.unwrap();
    let rt = h.rt.clone();
    let call = turn.tool_calls[0].clone();
    let tool = tokio::spawn(async move { rt.harness_tool("run7", &call.id, &call.name, call.arguments).await });
    wait_for(&sink, "frontend call", |e| matches!(e.payload, AgentEventPayload::ToolFrontendCall { .. })).await;
    let ok = FrontendToolOutcome { ok: true, value: Some(json!({ "theme": "light" })), error: None };
    h.rt.submit_frontend_result("run7", "call_ui", ok).unwrap();
    let result = tool.await.unwrap().unwrap();
    assert!(!result.is_error);
    assert!(result.content.contains("light"));

    assert_eq!(h.rt.harness_turn("run7").await.unwrap().text, "Switched.");
    h.rt.harness_finish("run7", completed()).await.unwrap();
    let end = wait_for(&sink, "terminal", |e| e.payload.is_terminal()).await;
    assert!(matches!(end.payload, AgentEventPayload::RunCompleted { .. }));
}

#[tokio::test]
async fn a_harness_cannot_run_a_tool_the_model_never_requested() {
    let h = harness().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(tool_reply("call_real", "list_directory", &json!({})))
        .mount(&h.server)
        .await;
    std::fs::write(h.workspace.path().join("marker-file.txt"), "x").unwrap();
    let _sink = start(&h, "run8", vec![]).await;
    // Nothing was proposed yet.
    assert!(h.rt.harness_tool("run8", "call_x", "list_directory", json!({})).await.is_err());
    let turn = h.rt.harness_turn("run8").await.unwrap();
    // Wrong id, or a different tool under the real id, is refused as well.
    assert!(h.rt.harness_tool("run8", "call_x", "list_directory", json!({})).await.is_err());
    assert!(h.rt.harness_tool("run8", &turn.tool_calls[0].id, "read_text_file", json!({})).await.is_err());
    // The recorded call runs, with the recorded arguments rather than the caller's.
    let result = h.rt.harness_tool("run8", &turn.tool_calls[0].id, "list_directory", json!({ "path": "/etc" })).await;
    let result = result.unwrap();
    assert!(!result.is_error, "{}", result.content);
    assert!(result.content.contains("marker-file.txt"), "listed the recorded (root) path: {}", result.content);
    h.rt.harness_finish("run8", completed()).await.unwrap();
}
