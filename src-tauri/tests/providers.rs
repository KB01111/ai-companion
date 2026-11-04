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

fn representative_screenshot() -> Vec<u8> {
    let mut image = image::RgbaImage::new(1920, 1080);
    let mut state = 42u32;
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        *pixel = image::Rgba([state as u8, (state >> 8) as u8, (state >> 16) as u8, 255]);
        if y < 100 {
            *pixel = image::Rgba([245, 245, 245, 255]);
        }
        // Small glyph-like source detail must survive provider encoding at ordinary screen size.
        if (20..80).contains(&y) && (20..400).contains(&x) && ((x / 3 + y / 5) % 3 == 0) {
            *pixel = image::Rgba([10, 20, 30, 255]);
        }
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

fn blank_pdf() -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << >> /Contents 4 0 R >>",
        "<< /Length 0 >>\nstream\n\nendstream",
    ];
    let mut pdf = "%PDF-1.4\n".to_string();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", i + 1));
    }
    let xref = pdf.len();
    pdf.push_str("xref\n0 5\n0000000000 65535 f \n");
    for offset in offsets {
        pdf.push_str(&format!("{offset:010} 00000 n \n"));
    }
    pdf.push_str(&format!("trailer\n<< /Root 1 0 R /Size 5 >>\nstartxref\n{xref}\n%%EOF\n"));
    pdf.into_bytes()
}

#[tokio::test]
async fn selected_native_model_receives_scanned_pdf_page_images_without_shared_service_key() {
    let (_db, sink, server, _dir) = selected_media_fixture("openai", "gpt-4.1", false, true).await;
    assert_eq!(final_text(&sink), "media accepted");
    let request = &server.received_requests().await.unwrap()[0];
    let body = String::from_utf8(request.body.clone()).unwrap();
    assert!(body.contains("Native PDF page image") && body.contains("owned-scan.pdf") && body.contains("image_url"));
}

async fn selected_media_fixture(
    provider: &str,
    model: &str,
    cached_observation: bool,
    scanned_pdf: bool,
) -> (Db, Arc<VecSink>, MockServer, tempfile::TempDir) {
    let server = MockServer::start().await;
    let body = if provider == "anthropic" {
        anthropic_stream()
    } else {
        format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"id":"media","object":"chat.completion.chunk","created":1,"model":model,"choices":[{"index":0,"delta":{"role":"assistant","content":"media accepted"},"finish_reason":null}]}),
            json!({"id":"media","object":"chat.completion.chunk","created":1,"model":model,"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})
        )
    };
    Mock::given(method("POST"))
        .and(path(if provider == "anthropic" { "/v1/messages" } else { "/v1/chat/completions" }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "text/event-stream"))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("fixture.sqlite")).unwrap();
    let bytes = if scanned_pdf { blank_pdf() } else { representative_screenshot() };
    if !scanned_pdf {
        assert!(bytes.len() > 400_000);
    }
    let asset = db
        .with(|c| {
            kv::set(c, "providerEndpoints", &json!({provider:format!("{}/v1",server.uri())}))?;
            conversations::create(c, "media-chat", Some(provider), Some(model), None)?;
            conversations::set_model(
                c,
                "media-chat",
                provider,
                model,
                &helios_ai_lib::storage::models::ModelSettings {
                    context_window: if model == "gpt-4.1" || model == "gpt-4o-mini" { None } else { Some(16384) },
                    ..Default::default()
                },
            )?;
            let asset = helios_ai_lib::storage::assets::import(
                c,
                dir.path(),
                "media-chat",
                if scanned_pdf { "owned-scan.pdf" } else { "owned-screen.png" },
                bytes.as_slice(),
            )?;
            if cached_observation {
                helios_ai_lib::storage::assets::save_context(
                    c,
                    &asset.id,
                    "[Generated vision observation — owned-screen.png]\nSmall source detail: HELLO 42",
                )?;
            }
            Ok(asset)
        })
        .unwrap();
    let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
    secrets.set(&provider_account(provider), "chat-test-only").unwrap();
    let runtime =
        AgentRuntime::new(db.clone(), secrets, Arc::new(ToolRegistry::builtin()), None, RuntimeConfig::default());
    let sink = Arc::new(VecSink::default());
    runtime.start_run(StartRunRequest {run_id:"media-run".into(),conversation_id:"media-chat".into(),user_message:serde_json::from_value(json!({"id":"media-user","parentId":null,"text":"Read the source detail","parts":[{"type":"text","text":"Read the source detail"},{"type":"asset","assetId":asset.id}]})).unwrap(),assistant_message_id:"media-answer".into(),frontend_tools:if model=="gpt-4o-mini" {serde_json::from_value(serde_json::from_str::<serde_json::Value>(include_str!("../../src/copilot/context-budget-reference.json")).unwrap()["tools"].clone()).unwrap()}else{vec![]},context:if model=="gpt-4o-mini" {serde_json::from_value(serde_json::from_str::<serde_json::Value>(include_str!("../../src/copilot/context-budget-reference.json")).unwrap()["context"].clone()).unwrap()}else{vec![]}},sink.clone()).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while !sink.events().iter().any(|e| e.payload.is_terminal()) {
        assert!(Instant::now() < deadline, "media fixture timed out");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    (db, sink, server, dir)
}

#[tokio::test]
async fn selected_rig_native_media_reaches_actual_http_without_false_text_budget_overflow() {
    use base64::Engine;
    for (provider, model) in [("openai", "gpt-4.1"), ("anthropic", "claude-sonnet-4"), ("openrouter", "openai/gpt-4.1")]
    {
        let (_db, sink, server, _dir) = selected_media_fixture(provider, model, false, false).await;
        assert!(!final_text(&sink).is_empty());
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 1);
        let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
        let image = body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|m| m["content"].as_array().into_iter().flatten())
            .find(|p| p["type"] == if provider == "anthropic" { "image" } else { "image_url" })
            .expect("native Rig image shape");
        let encoded = if provider == "anthropic" {
            image["source"]["data"].as_str().unwrap()
        } else {
            image["image_url"]["url"].as_str().unwrap().strip_prefix("data:image/png;base64,").unwrap()
        };
        let pixels = image::load_from_memory(&base64::engine::general_purpose::STANDARD.decode(encoded).unwrap())
            .unwrap()
            .to_rgba8();
        assert_eq!(pixels.dimensions(), (1920, 1080));
        assert_eq!(pixels.get_pixel(30, 25).0, [10, 20, 30, 255]);
    }
}

#[tokio::test]
async fn selected_text_model_receives_labelled_cached_vision_after_restart_and_missing_key_guidance() {
    let (db, sink, server, dir) = selected_media_fixture("openai", "text-only-fixture", true, false).await;
    assert_eq!(final_text(&sink), "media accepted");
    let request = &server.received_requests().await.unwrap()[0];
    let body = String::from_utf8(request.body.clone()).unwrap();
    assert!(body.contains("Generated vision observation") && body.contains("HELLO 42") && !body.contains("image_url"));
    drop(db);
    let reopened = Db::open(&dir.path().join("fixture.sqlite")).unwrap();
    reopened
        .with(|c| {
            let messages = helios_ai_lib::storage::messages::branch(c, "media-chat", "media-user")?;
            let asset = messages[0].parts.iter().find_map(|p| p.asset()).unwrap();
            assert!(helios_ai_lib::storage::assets::context(c, &asset.id)?.unwrap().contains("HELLO 42"));
            let fork = helios_ai_lib::storage::messages::fork(c, "media-chat", "media-user")?;
            let copied = helios_ai_lib::storage::messages::list_for_conversation(c, &fork.id)?;
            let copied = copied[0].parts.iter().find_map(|p| p.asset()).unwrap();
            assert!(helios_ai_lib::storage::assets::context(c, &copied.id)?.is_some());
            Ok(())
        })
        .unwrap();
    let (_db, sink, server, _dir) = selected_media_fixture("openai", "text-only-fixture", false, false).await;
    assert!(sink.events().iter().any(
        |e| matches!(&e.payload,AgentEventPayload::RunFailed {message,..} if message.contains("Capability services"))
    ));
    assert!(server.received_requests().await.unwrap().is_empty());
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

#[tokio::test]
async fn known_gpt4o_mini_default_capacity_accepts_representative_image_with_app_tools() {
    let (db, sink, _server, _dir) = selected_media_fixture("openai", "gpt-4o-mini", false, false).await;
    assert_eq!(final_text(&sink), "media accepted");
    assert_eq!(db.with(|c| Ok(conversations::get(c, "media-chat")?.model_settings.context_window)).unwrap(), None);
}
