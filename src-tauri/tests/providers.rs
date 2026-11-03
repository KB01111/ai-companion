//! Each provider, through Rig, against a mock server: streaming a reply, listing models and
//! verifying credentials, including failures.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use helios_ai_lib::{
    agent::{
        events::{AgentEventPayload, VecSink},
        providers::{ProviderErrorKind, ProviderHandle, ProviderId},
        runtime::{AgentRuntime, RuntimeConfig, StartRunRequest, UserMessageInput},
        tools::ToolRegistry,
    },
    security::secrets::{provider_account, MemoryStore, SecretStore},
    storage::{conversations, kv, models::MessagePart, Db},
};
use serde_json::json;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

async fn run_once(provider: &str, model: &str, server: &MockServer, base_path: &str) -> Arc<VecSink> {
    let db = Db::open_in_memory().unwrap();
    let endpoint = format!("{}{}", server.uri(), base_path);
    db.with(|c| {
        kv::set(c, "providerEndpoints", &json!({ provider: endpoint }))?;
        conversations::create(c, "c1", Some(provider), Some(model), None)?;
        Ok(())
    })
    .unwrap();
    let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
    secrets.set(&provider_account(provider), "key-for-tests-123").unwrap();
    let rt = AgentRuntime::new(db, secrets, Arc::new(ToolRegistry::builtin()), None, RuntimeConfig::default());
    let sink = Arc::new(VecSink::default());
    rt.start_run(
        StartRunRequest {
            run_id: "r1".into(),
            conversation_id: "c1".into(),
            user_message: UserMessageInput { parts: None, id: "u1".into(), parent_id: None, text: "hello".into() },
            assistant_message_id: "a1".into(),
            frontend_tools: vec![],
            context: vec![],
        },
        sink.clone(),
    )
    .await
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while !sink.events().iter().any(|e| e.payload.is_terminal()) {
        assert!(Instant::now() < deadline, "timed out; saw {:?}", sink.types());
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    sink
}

fn final_text(sink: &VecSink) -> String {
    sink.events()
        .into_iter()
        .find_map(|e| match e.payload {
            AgentEventPayload::RunCompleted { parts, .. } => Some(
                parts
                    .iter()
                    .filter_map(|p| match p {
                        MessagePart::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<String>(),
            ),
            AgentEventPayload::RunFailed { message, .. } => panic!("run failed: {message}"),
            _ => None,
        })
        .expect("completed")
}

// --------------------------------------------------------------------------------------------
// Anthropic: the Messages API and its event stream
// --------------------------------------------------------------------------------------------

fn anthropic_stream() -> String {
    let events = [
        (
            "message_start",
            json!({"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","model":"claude-test","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":1}}}),
        ),
        (
            "content_block_start",
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
        ),
        ("ping", json!({"type":"ping"})),
        (
            "content_block_delta",
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello "}}),
        ),
        (
            "content_block_delta",
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"from Claude"}}),
        ),
        ("content_block_stop", json!({"type":"content_block_stop","index":0})),
        (
            "message_delta",
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":6}}),
        ),
        ("message_stop", json!({"type":"message_stop"})),
    ];
    events.iter().map(|(name, data)| format!("event: {name}\ndata: {data}\n\n")).collect()
}

#[tokio::test]
async fn anthropic_streams_a_reply_with_its_own_headers() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(anthropic_stream(), "text/event-stream"))
        .mount(&server)
        .await;
    let sink = run_once("anthropic", "claude-test", &server, "/v1").await;
    assert_eq!(final_text(&sink), "Hello from Claude");

    let req = &server.received_requests().await.unwrap()[0];
    assert_eq!(req.headers.get("x-api-key").unwrap().to_str().unwrap(), "key-for-tests-123");
    assert!(req.headers.get("anthropic-version").is_some());
    let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
    assert_eq!(body["model"], "claude-test");
    assert_eq!(body["stream"], true);
    assert!(body["max_tokens"].as_u64().unwrap() > 0, "Anthropic requires max_tokens");
    assert!(body["tools"].as_array().unwrap().iter().any(|t| t["name"] == "write_text_file"));
}

#[tokio::test]
async fn anthropic_errors_surface_with_the_right_class() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(401).set_body_json(
            json!({"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}),
        ))
        .mount(&server)
        .await;
    let sink = run_once("anthropic", "claude-test", &server, "/v1").await;
    let failed = sink.events().into_iter().find_map(|e| match e.payload {
        AgentEventPayload::RunFailed { code, .. } => Some(code),
        _ => None,
    });
    assert_eq!(failed, Some(helios_ai_lib::error::ErrorCode::Auth));
}

// --------------------------------------------------------------------------------------------
// OpenRouter: OpenAI-shaped dialect with its own base URL
// --------------------------------------------------------------------------------------------

#[tokio::test]
async fn openrouter_streams_through_the_chat_route() {
    let server = MockServer::start().await;
    let body = [
        json!({"id":"gen-1","object":"chat.completion.chunk","created":1,"model":"vendor/model","choices":[{"index":0,"delta":{"role":"assistant","content":"routed "},"finish_reason":null}]}),
        json!({"id":"gen-1","object":"chat.completion.chunk","created":1,"model":"vendor/model","choices":[{"index":0,"delta":{"content":"reply"},"finish_reason":null}]}),
        json!({"id":"gen-1","object":"chat.completion.chunk","created":1,"model":"vendor/model","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
        json!({"id":"gen-1","object":"chat.completion.chunk","created":1,"model":"vendor/model","choices":[],"usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}}),
    ]
    .iter()
    .map(|c| format!("data: {c}\n\n"))
    .collect::<String>()
        + ": OPENROUTER PROCESSING\n\ndata: [DONE]\n\n";
    Mock::given(method("POST"))
        .and(path("/api/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "text/event-stream"))
        .mount(&server)
        .await;
    let sink = run_once("openrouter", "vendor/model", &server, "/api/v1").await;
    assert_eq!(final_text(&sink), "routed reply");
    let req = &server.received_requests().await.unwrap()[0];
    assert_eq!(req.headers.get("authorization").unwrap().to_str().unwrap(), "Bearer key-for-tests-123");
}

// --------------------------------------------------------------------------------------------
// Model discovery and credential checks
// --------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_custom_openai_endpoint_lists_every_model_it_serves() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "object": "list",
            "data": [
                {"id":"gpt-4o","object":"model","created":1,"owned_by":"openai"},
                {"id":"llama-3.1-8b-instruct","object":"model","created":1,"owned_by":"local"},
                {"id":"mock-model","object":"model","created":1,"owned_by":"local"},
                {"id":"text-embedding-3-small","object":"model","created":1,"owned_by":"openai"}
            ]
        })))
        .mount(&server)
        .await;
    // Not api.openai.com, so the server's list is shown as served, sorted: a local model server
    // names its models however it likes and everything it lists is usable.
    let handle = ProviderHandle::new(ProviderId::OpenAi, "k", Some(&format!("{}/v1", server.uri()))).unwrap();
    let ids: Vec<String> = handle.list_models().await.unwrap().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["gpt-4o", "llama-3.1-8b-instruct", "mock-model", "text-embedding-3-small"]);
}

#[tokio::test]
async fn anthropic_model_discovery_reads_display_names() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{"type":"model","id":"claude-test-1","display_name":"Claude Test","created_at":"2026-01-01T00:00:00Z"}],
            "has_more": false, "first_id": "claude-test-1", "last_id": "claude-test-1"
        })))
        .mount(&server)
        .await;
    let handle = ProviderHandle::new(ProviderId::Anthropic, "k", Some(&server.uri())).unwrap();
    let models = handle.list_models().await.unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "claude-test-1");
    assert_eq!(models[0].name.as_deref(), Some("Claude Test"));
}

#[tokio::test]
async fn verifying_a_bad_key_reports_an_auth_error_and_a_good_key_succeeds() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"error":{"message":"Incorrect API key provided: key-for-tests-123"}})),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"object":"list","data":[]})))
        .mount(&server)
        .await;
    let handle =
        ProviderHandle::new(ProviderId::OpenAi, "key-for-tests-123", Some(&format!("{}/v1", server.uri()))).unwrap();
    let err = handle.verify().await.unwrap_err();
    assert_eq!(err.kind, ProviderErrorKind::Auth);
    assert!(handle.verify().await.unwrap().contains("accepted"));
}

#[tokio::test]
async fn connection_failures_are_reported_as_network_errors() {
    // Nothing listens on this port.
    let handle = ProviderHandle::new(ProviderId::OpenAi, "k", Some("http://127.0.0.1:9/v1")).unwrap();
    let err = handle.verify().await.unwrap_err();
    assert!(matches!(err.kind, ProviderErrorKind::Network | ProviderErrorKind::Timeout), "{err:?}");
    assert!(err.retryable());
}
