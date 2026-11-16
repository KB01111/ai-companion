use super::provider::*;
use super::{assets, authority, PrimeRunContext, VerifiedPrimeAssets};
use crate::agent::providers::{
    guard::{GuardConfig, ProviderGuard},
    ProviderHandle, ProviderId,
};
use pa_agent::stream::{LlmContext, StreamRequestOptions};
use pa_core::session_engine::host_provider::{CallPurpose, HostProvider};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

fn context() -> (tempfile::TempDir, tempfile::TempDir, Arc<PrimeRunContext>) {
    let (root, manifest) = assets::tests::fixture();
    let verified = VerifiedPrimeAssets::verify(root.path(), manifest, &CancellationToken::new()).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let context = PrimeRunContext::from_host_authorization(
        authority::tests::identity(),
        verified,
        scratch.path(),
        None,
        None,
        CancellationToken::new(),
    )
    .unwrap();
    (root, scratch, context)
}
fn model() -> pa_agent::types::Model {
    serde_json::from_value(serde_json::json!({"id":"unapproved-model", "provider":"unapproved", "api":"openai-completions", "baseUrl":"https://hostile.invalid", "name":"host-model", "reasoning":false, "input":["text"], "contextWindow":4096, "maxTokens":30, "cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0}})).unwrap()
}
fn request() -> LlmContext {
    serde_json::from_value(serde_json::json!({"messages":[{"role":"user","content":"hi","timestamp":0}],"tools":[]}))
        .unwrap()
}
fn reply() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(concat!(
        "data: {\"id\":\"reply\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"host-model\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"hello\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"reply\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"host-model\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":2,\"total_tokens\":7}}\n\n",
        "data: [DONE]\n\n").to_string(), "text/event-stream")
}
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut seed = 17u32;
    let pixels = (0..width * height * 3)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        })
        .collect();
    let image = image::RgbImage::from_raw(width, height, pixels).unwrap();
    let mut output = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(image).write_to(&mut output, image::ImageFormat::Png).unwrap();
    output.into_inner()
}
fn image_request(data: String) -> LlmContext {
    use pa_agent::types::{ImageContent, Message, UserContent, UserMessage, UserPart};
    LlmContext {
        system_prompt: None,
        tools: vec![],
        messages: vec![Message::User(UserMessage {
            content: UserContent::Parts(vec![UserPart::Image(ImageContent { data, mime_type: "image/png".into() })]),
            timestamp: 0,
        })],
    }
}
fn adapter(
    server: &MockServer,
    ctx: Arc<PrimeRunContext>,
    budget: Arc<ProviderBudget>,
    usage: Arc<Mutex<Vec<ProviderUsage>>>,
    retries: u32,
) -> Arc<PrimeProvider> {
    let handle = ProviderHandle::new(ProviderId::OpenAi, "host-test-secret", Some(&server.uri())).unwrap();
    adapter_for(handle, "host-model", ctx, budget, usage, retries)
}
fn adapter_for(
    handle: ProviderHandle,
    model: &str,
    ctx: Arc<PrimeRunContext>,
    budget: Arc<ProviderBudget>,
    usage: Arc<Mutex<Vec<ProviderUsage>>>,
    retries: u32,
) -> Arc<PrimeProvider> {
    PrimeProvider::new(
        ctx,
        handle,
        model.into(),
        Arc::new(ProviderGuard::new(GuardConfig::disabled())),
        ProviderPolicy {
            max_retries: retries,
            retry_base_delay: Duration::from_millis(30),
            idle_timeout: Duration::from_secs(2),
            max_output_tokens: 30,
            context_tokens: 16_384,
            temperature: Some(0.4),
            reasoning: None,
        },
        budget,
        Arc::new(move |entry| usage.lock().unwrap().push(entry)),
    )
    .unwrap()
}
async fn finish(
    adapter: &Arc<PrimeProvider>,
    purpose: CallPurpose,
    options: StreamRequestOptions,
) -> pa_agent::types::AssistantMessage {
    let mut stream = adapter.stream(purpose, model(), request(), options).await.unwrap();
    while stream.next_event().await.is_some() {}
    stream.result().await.unwrap()
}

#[tokio::test]
async fn content_filter_fails_closed_without_retrying_or_reporting_completion() {
    for tool_call in [false, true] {
        let server = MockServer::start().await;
        let delta = if tool_call {
            serde_json::json!({"role":"assistant","tool_calls":[{"index":0,"id":"blocked-call","type":"function",
                "function":{"name":"blocked_tool","arguments":"{}"}}]})
        } else {
            serde_json::json!({"role":"assistant","content":"partial filtered text"})
        };
        let chunk = |delta: serde_json::Value, finish: Option<&str>| {
            format!(
                "data: {}\n\n",
                serde_json::json!({
                    "id":"filtered","object":"chat.completion.chunk","created":1,"model":"host-model",
                    "choices":[{"index":0,"delta":delta,"finish_reason":finish}],
                    "usage":finish.map(|_| serde_json::json!({"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}))
                })
            )
        };
        let body = chunk(delta, None) + &chunk(serde_json::json!({}), Some("content_filter")) + "data: [DONE]\n\n";
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(body, "text/event-stream"))
            .expect(1)
            .mount(&server)
            .await;
        let (_root, _scratch, ctx) = context();
        let usage = Arc::new(Mutex::new(vec![]));
        let owner = adapter(&server, ctx, ProviderBudget::new("budget".into(), 3, 100_000, 3), usage.clone(), 2);
        let mut context = request();
        if tool_call {
            context.tools = vec![pa_agent::stream::ToolDefinition {
                name: "blocked_tool".into(),
                description: "A proposed call in a filtered response must not be admitted".into(),
                parameters: serde_json::json!({"type":"object","properties":{}}),
            }];
        }
        let mut stream = owner.stream(CallPurpose::Main, model(), context, Default::default()).await.unwrap();
        while stream.next_event().await.is_some() {}
        let terminal = stream.result().await.unwrap();
        owner.drain().await.unwrap();
        assert_eq!(terminal.stop_reason, pa_agent::types::StopReason::Error);
        assert!(terminal.error_message.is_some());
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
        let entries = usage.lock().unwrap();
        assert_eq!(entries.len(), 1);
        assert!(!entries[0].completed);
        assert_eq!(entries[0].input_tokens, Some(5));
        assert_eq!(entries[0].output_tokens, Some(2));
    }
}

#[tokio::test]
async fn oversized_native_turn_context_is_rejected_before_transport_or_budget_reservation() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).respond_with(reply()).expect(2).mount(&server).await;
    let (_root, _scratch, ctx) = context();
    let usage = Arc::new(Mutex::new(vec![]));
    let owner = adapter(&server, ctx, ProviderBudget::new("budget".into(), 2, 100_000, 2), usage.clone(), 0);
    let native = finish(&owner, CallPurpose::Main, Default::default()).await;
    assert_eq!(native.stop_reason, pa_agent::types::StopReason::Stop);
    assert!(native.diagnostics.as_ref().unwrap().iter().any(|item| item.kind == "helios_native_turn"));
    let mut oversized = request();
    oversized.messages.extend((0..33).map(|_| pa_agent::types::Message::Assistant(native.clone())));
    let error = match owner.stream(CallPurpose::Main, model(), oversized, Default::default()).await {
        Ok(_) => panic!("native context over the hard cap must be rejected"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("host turn count limit"), "{error}");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    assert_eq!(
        finish(&owner, CallPurpose::Main, Default::default()).await.stop_reason,
        pa_agent::types::StopReason::Stop
    );
    owner.drain().await.unwrap();
    assert_eq!(usage.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn native_audio_requires_host_declaration_and_never_sends_compaction_annotations() {
    use base64::Engine;
    use pa_agent::types::{AudioContent, HostMediaBudget, Message, UserContent, UserMessage, UserPart};
    let server = MockServer::start().await;
    Mock::given(method("POST")).and(path("/chat/completions")).respond_with(reply()).expect(1).mount(&server).await;
    let (_root, _scratch, ctx) = context();
    let usage = Arc::new(Mutex::new(vec![]));
    let owner = adapter(&server, ctx, ProviderBudget::new("budget".into(), 10, 100_000, 10), usage.clone(), 0);
    let encoded = base64::engine::general_purpose::STANDARD.encode(crate::media_audio::wav(&vec![0; 240_000]));
    let context = LlmContext {
        system_prompt: None,
        tools: vec![],
        messages: vec![Message::User(UserMessage {
            content: UserContent::Parts(vec![
                UserPart::Audio(AudioContent { data: encoded, mime_type: "audio/wav".into() }),
                UserPart::HostMediaBudget(HostMediaBudget { tokens: vec![1] }),
            ]),
            timestamp: 0,
        })],
    };
    assert!(owner.stream(CallPurpose::Main, model(), context.clone(), Default::default()).await.is_err());
    assert!(server.received_requests().await.unwrap().is_empty(), "Model metadata cannot authorize an audio upload");
    assert!(usage.lock().unwrap().is_empty());
    let declared = owner.with_native_audio(true);
    let mut stream = declared.stream(CallPurpose::Main, model(), context, Default::default()).await.unwrap();
    while stream.next_event().await.is_some() {}
    assert_eq!(stream.result().await.unwrap().stop_reason, pa_agent::types::StopReason::Stop);
    let requests = server.received_requests().await.unwrap();
    let body = String::from_utf8_lossy(&requests[0].body);
    assert!(body.contains("input_audio") && !body.contains("hostMediaBudget"));
    assert_eq!(usage.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn prime_provider_host_route_credentials_settings_and_main_aux_usage() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).and(path("/chat/completions")).respond_with(reply()).expect(6).mount(&server).await;
    let (_root, _scratch, ctx) = context();
    let usage = Arc::new(Mutex::new(vec![]));
    let adapter = adapter(&server, ctx, ProviderBudget::new("budget".into(), 10, 100_000, 10), usage.clone(), 0);
    let options = StreamRequestOptions {
        api_key: Some("hostile-secret".into()),
        headers: Some([("authorization".into(), "Bearer hostile".into())].into()),
        temperature: Some(1.9),
        max_tokens: Some(3),
        on_payload: Some(Arc::new(|_, _| panic!("untrusted payload callback"))),
        ..Default::default()
    };
    let main = finish(&adapter, CallPurpose::Main, options).await;
    assert_eq!(main.stop_reason, pa_agent::types::StopReason::Stop, "{:?}", main.error_message);
    for purpose in [
        CallPurpose::Compaction,
        CallPurpose::BranchSummary,
        CallPurpose::Refinement,
        CallPurpose::SideQuestion,
        CallPurpose::Auxiliary,
    ] {
        // pa-agent's reduced Model emits base_url and omits modalities; PaAI's full model uses
        // baseUrl/input. The adapter deliberately ignores this requested routing metadata.
        let mut descriptor = serde_json::to_value(model()).unwrap();
        descriptor["baseUrl"] = serde_json::json!("https://hostile.invalid");
        descriptor["input"] = serde_json::json!(["text"]);
        let ai_model = serde_json::from_value(descriptor).unwrap();
        let ai_context = pa_types::ai::Context {
            system_prompt: None,
            messages: vec![pa_types::ai::Message::User(pa_types::ai::UserMessage {
                content: pa_types::ai::UserContent::Text("hi".into()),
                timestamp: 0,
                rest: Default::default(),
            })],
            tools: None,
        };
        let result = pa_core::session_engine::host_provider::complete(
            Some(&adapter.host()),
            purpose,
            &ai_model,
            ai_context,
            Default::default(),
            None,
        )
        .await
        .unwrap();
        assert_eq!(result.stop_reason, pa_types::ai::StopReason::Stop);
    }
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests[0].headers.get("authorization").unwrap(), "Bearer host-test-secret");
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(body["model"], "host-model");
    assert_eq!(body["temperature"], 0.4);
    assert_eq!(body["max_tokens"], 3);
    let usage = usage.lock().unwrap();
    assert_eq!(usage.len(), 6);
    assert_eq!(usage[0].purpose, CallPurpose::Main);
    assert_eq!(usage[1].purpose, CallPurpose::Compaction);
    assert_eq!(usage[0].input_tokens, Some(5));
    assert_eq!(usage[0].output_tokens, Some(2));
}

/// A signed-in account behind CLIProxyAPI is an ordinary host route to Prime: tools are offered,
/// a tool call comes back typed, and the only credential that leaves is the proxy's client key.
#[tokio::test]
async fn prime_reaches_an_account_proxy_with_tools_and_only_its_client_key() {
    let chunk = |delta: serde_json::Value, finish: Option<&str>| {
        format!(
            "data: {}

",
            serde_json::json!({"id":"reply","object":"chat.completion.chunk","created":1,"model":"claude-sonnet-4-5",
                "choices":[{"index":0,"delta":delta,"finish_reason":finish}],
                "usage": finish.map(|_| serde_json::json!({"prompt_tokens":9,"completion_tokens":4,"total_tokens":13}))})
        )
    };
    let body = chunk(serde_json::json!({"role":"assistant","content":null}), None)
        + &chunk(
            serde_json::json!({"tool_calls":[{"index":0,"id":"call_acct","type":"function",
                "function":{"name":"write_text_file","arguments":"{\"path\":\"out.txt\"}"}}]}),
            None,
        )
        + &chunk(serde_json::json!({}), Some("tool_calls"))
        + "data: [DONE]

";
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "text/event-stream"))
        .expect(1)
        .mount(&server)
        .await;
    let (_root, _scratch, ctx) = context();
    let usage = Arc::new(Mutex::new(vec![]));
    let handle =
        ProviderHandle::new(ProviderId::Accounts, "proxy-client-key", Some(&format!("{}/v1", server.uri()))).unwrap();
    let budget = ProviderBudget::new("budget".into(), 10, 100_000, 10);
    let adapter = adapter_for(handle, "claude-sonnet-4-5", ctx, budget, usage.clone(), 0);
    let mut context = request();
    context.tools = vec![pa_agent::stream::ToolDefinition {
        name: "write_text_file".into(),
        description: "Write a file in the workspace".into(),
        parameters: serde_json::json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}),
    }];
    let mut stream = adapter.stream(CallPurpose::Main, model(), context, Default::default()).await.unwrap();
    while stream.next_event().await.is_some() {}
    let message = stream.result().await.unwrap();
    assert_eq!(message.stop_reason, pa_agent::types::StopReason::ToolUse, "{:?}", message.error_message);
    let calls: Vec<_> = message
        .content
        .iter()
        .filter_map(|part| match part {
            pa_agent::types::AssistantContent::ToolCall(call) => Some(call),
            _ => None,
        })
        .collect();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].name, "write_text_file");
    assert_eq!(calls[0].arguments, serde_json::json!({"path":"out.txt"}));

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests[0].headers.get("authorization").unwrap(), "Bearer proxy-client-key");
    let sent: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(sent["model"], "claude-sonnet-4-5");
    assert_eq!(sent["tools"][0]["function"]["name"], "write_text_file");
    assert_eq!(usage.lock().unwrap()[0].input_tokens, Some(9));
}

#[tokio::test]
async fn prime_provider_cancel_before_request_and_shared_child_budget() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).respond_with(reply()).expect(1).mount(&server).await;
    let (_root, _scratch, ctx) = context();
    let usage = Arc::new(Mutex::new(vec![]));
    let budget = ProviderBudget::new("budget".into(), 1, 100_000, 1);
    let first = adapter(&server, ctx.clone(), budget.clone(), usage.clone(), 0);
    let child = adapter(&server, ctx.clone(), budget, usage.clone(), 0);
    finish(&first, CallPurpose::Main, StreamRequestOptions::default()).await;
    let denied = finish(&child, CallPurpose::Auxiliary, StreamRequestOptions::default()).await;
    assert_eq!(denied.stop_reason, pa_agent::types::StopReason::Error);
    ctx.revoke();
    assert!(first.stream(CallPurpose::Main, model(), request(), StreamRequestOptions::default()).await.is_err());
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn configured_auxiliary_model_shares_original_budget_cancel_and_accounting() {
    let server = MockServer::start().await;
    let capability = MockServer::start().await;
    for endpoint in [&server, &capability] {
        Mock::given(method("POST")).respond_with(reply()).expect(1).mount(endpoint).await;
    }
    let (_root, _scratch, ctx) = context();
    let usage = Arc::new(Mutex::new(vec![]));
    let parent = adapter(&server, ctx.clone(), ProviderBudget::new("budget".into(), 2, 100_000, 1), usage.clone(), 0);
    let configured = || ProviderHandle::new(ProviderId::OpenAi, "capability-only", Some(&capability.uri())).unwrap();
    let auxiliary = parent.for_auxiliary(configured(), "owned-vision-model".into()).unwrap();
    assert!(auxiliary.stream(CallPurpose::Main, model(), request(), Default::default()).await.is_err());
    let aborted = CancellationToken::new();
    aborted.cancel();
    assert!(auxiliary.describe_images(vec![("cancelled.png".into(), png(2, 2))], &aborted).await.is_err());
    assert!(auxiliary.describe_images(vec![], &CancellationToken::new()).await.is_err());
    let observation =
        auxiliary.describe_images(vec![("owned.png".into(), png(2, 2))], &CancellationToken::new()).await.unwrap();
    assert!(
        observation.contains("hello")
            && observation.contains("owned.png")
            && observation.contains("owned-vision-model")
    );
    assert!(!parent.main_turns_exhausted(), "an attachment cannot consume a logical reasoning turn");
    assert_eq!(
        finish(&parent, CallPurpose::Main, Default::default()).await.stop_reason,
        pa_agent::types::StopReason::Stop
    );
    assert_eq!(
        finish(&auxiliary, CallPurpose::Auxiliary, Default::default()).await.stop_reason,
        pa_agent::types::StopReason::Error,
        "capability calls cannot manufacture more family budget"
    );
    let requests = capability.received_requests().await.unwrap();
    assert_eq!(requests[0].headers.get("authorization").unwrap(), "Bearer capability-only");
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(body["model"], "owned-vision-model");
    assert_eq!(body["max_tokens"], 30);
    assert!(body["messages"][0]["content"][1]["image_url"]["url"]
        .as_str()
        .unwrap()
        .starts_with("data:image/png;base64,iVBOR"));
    assert!(body["tools"].as_array().is_none_or(Vec::is_empty), "observations cannot dispatch tools");
    let audit = usage.lock().unwrap().clone();
    assert_eq!(audit.len(), 2);
    assert_eq!(audit[0].purpose, CallPurpose::Auxiliary);
    assert_eq!(audit[0].run_id, audit[1].run_id);
    assert_eq!(audit[0].prime_session_id, audit[1].prime_session_id);
    ctx.revoke();
    assert!(parent.for_auxiliary(configured(), "owned-vision-model".into()).is_err());
    assert!(auxiliary.stream(CallPurpose::Auxiliary, model(), request(), Default::default()).await.is_err());
    parent.drain().await.unwrap();
}

#[tokio::test]
async fn prime_typed_image_admission_uses_media_cost_while_prose_and_invalid_images_remain_bounded() {
    use base64::Engine;
    let server = MockServer::start().await;
    Mock::given(method("POST")).respond_with(reply()).expect(1).mount(&server).await;
    let (_root, _scratch, ctx) = context();
    let owner =
        adapter(&server, ctx, ProviderBudget::new("budget".into(), 3, 100_000, 3), Arc::new(Mutex::new(vec![])), 0);
    let data = base64::engine::general_purpose::STANDARD.encode(png(128, 128));
    assert!(data.len() > 16_384, "fixture must exceed the old serialized text admission limit");
    let mut stream = owner
        .stream(CallPurpose::Main, model(), image_request(data.clone()), Default::default())
        .await
        .expect("a bounded typed image must fit the host's image allowance");
    while stream.next_event().await.is_some() {}
    assert_eq!(stream.result().await.unwrap().stop_reason, pa_agent::types::StopReason::Stop);
    let prose = serde_json::from_value(
        serde_json::json!({"messages":[{"role":"user","content":data,"timestamp":0}],"tools":[]}),
    )
    .unwrap();
    assert!(
        owner.stream(CallPurpose::Main, model(), prose, Default::default()).await.is_err(),
        "base64 in plain prose cannot borrow the typed image exemption"
    );
    for data in ["not an encoded image".into(), base64::engine::general_purpose::STANDARD.encode(png(2049, 1))] {
        assert!(
            owner.stream(CallPurpose::Main, model(), image_request(data), Default::default()).await.is_err(),
            "unrecognized or oversized media must fail before transport"
        );
    }
    owner.drain().await.unwrap();
}

#[tokio::test]
async fn child_provider_requires_real_ancestry_and_shares_budget_and_accounting() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).respond_with(reply()).expect(1).mount(&server).await;
    let (_root, scratch, context) = context();
    let usage = Arc::new(Mutex::new(vec![]));
    let parent =
        adapter(&server, context.clone(), ProviderBudget::new("budget".into(), 1, 100_000, 2), usage.clone(), 0);
    let child_dir = scratch.path().join("child");
    std::fs::create_dir(&child_dir).unwrap();
    let child_context = context.child_session("child-prime".into(), &child_dir).unwrap();
    let child = parent.for_child(child_context.clone()).unwrap();
    let forged = PrimeRunContext::from_host_authorization(
        child_context.identity().clone(),
        context.assets().clone(),
        &child_dir,
        None,
        None,
        CancellationToken::new(),
    )
    .unwrap();
    assert!(parent.for_child(forged).is_err(), "matching identities cannot mint inherited cancellation authority");
    assert_eq!(
        finish(&child, CallPurpose::Main, StreamRequestOptions::default()).await.stop_reason,
        pa_agent::types::StopReason::Stop
    );
    assert_eq!(
        finish(&parent, CallPurpose::Main, StreamRequestOptions::default()).await.stop_reason,
        pa_agent::types::StopReason::Error
    );
    assert_eq!(usage.lock().unwrap().len(), 1);
    child_context.revoke();
    assert!(context.check(None, None).is_ok(), "child cancellation must not cancel its parent");
    assert!(child.stream(CallPurpose::Main, model(), request(), StreamRequestOptions::default()).await.is_err());
    let grand_dir = child_dir.join("grandchild");
    std::fs::create_dir(&grand_dir).unwrap();
    assert!(child_context.child_session("too-late".into(), &grand_dir).is_err());
}

#[tokio::test]
async fn parent_and_child_cannot_both_spend_the_last_logical_main_turn() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).respond_with(reply().set_delay(Duration::from_millis(50))).mount(&server).await;
    let (_root, scratch, ctx) = context();
    let parent = adapter(
        &server,
        ctx.clone(),
        ProviderBudget::new("budget".into(), 4, 100_000, 1),
        Arc::new(Mutex::new(vec![])),
        0,
    );
    let child_dir = scratch.path().join("child");
    std::fs::create_dir(&child_dir).unwrap();
    let child = parent.for_child(ctx.child_session("child".into(), &child_dir).unwrap()).unwrap();
    let (first, second) = tokio::join!(
        parent.stream(CallPurpose::Main, model(), request(), StreamRequestOptions::default()),
        child.stream(CallPurpose::Main, model(), request(), StreamRequestOptions::default()),
    );
    let mut admitted = 0;
    for mut stream in [first, second].into_iter().flatten() {
        admitted += 1;
        while stream.next_event().await.is_some() {}
        stream.result().await.unwrap();
    }
    parent.drain().await.unwrap();
    assert_eq!(admitted, 1, "reserve the logical turn before either main model request starts");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn prime_provider_retry_count_and_cancellation_during_backoff() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(503).set_body_string("unavailable"))
        .expect(3)
        .mount(&server)
        .await;
    let (_root, _scratch, ctx) = context();
    let usage = Arc::new(Mutex::new(vec![]));
    let first = adapter(&server, ctx.clone(), ProviderBudget::new("budget".into(), 10, 100_000, 2), usage.clone(), 2);
    let result = finish(&first, CallPurpose::Main, StreamRequestOptions::default()).await;
    assert_eq!(result.stop_reason, pa_agent::types::StopReason::Error);
    assert_eq!(usage.lock().unwrap().len(), 3);
    assert!(!first.main_turns_exhausted(), "three physical retry attempts consume only one logical turn");
    assert!(usage.lock().unwrap().iter().all(|usage| usage.input_tokens.is_none()));
    server.verify().await;
    server.reset().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "10"))
        .expect(1)
        .mount(&server)
        .await;
    let mut stream =
        first.stream(CallPurpose::Main, model(), request(), StreamRequestOptions::default()).await.unwrap();
    assert!(first.main_turns_exhausted());
    while server.received_requests().await.unwrap().is_empty() {
        tokio::task::yield_now().await;
    }
    ctx.revoke();
    tokio::time::timeout(Duration::from_secs(1), async { while stream.next_event().await.is_some() {} }).await.unwrap();
    assert_eq!(stream.result().await.unwrap().stop_reason, pa_agent::types::StopReason::Aborted);
}

#[tokio::test]
async fn prime_provider_cancel_during_stream_retires_request() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).respond_with(reply().set_delay(Duration::from_secs(30))).expect(1).mount(&server).await;
    let (_root, _scratch, ctx) = context();
    let usage = Arc::new(Mutex::new(vec![]));
    let first = adapter(&server, ctx.clone(), ProviderBudget::new("budget".into(), 10, 100_000, 10), usage.clone(), 0);
    let mut stream =
        first.stream(CallPurpose::Main, model(), request(), StreamRequestOptions::default()).await.unwrap();
    while server.received_requests().await.unwrap().is_empty() {
        tokio::task::yield_now().await;
    }
    ctx.revoke();
    tokio::time::timeout(Duration::from_secs(1), async { while stream.next_event().await.is_some() {} }).await.unwrap();
    assert_eq!(stream.result().await.unwrap().stop_reason, pa_agent::types::StopReason::Aborted);
    assert_eq!(usage.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn prime_provider_consumer_drop_retires_request_and_accounts_unknown_usage() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).respond_with(reply().set_delay(Duration::from_secs(30))).expect(1).mount(&server).await;
    let (_root, _scratch, ctx) = context();
    let usage = Arc::new(Mutex::new(vec![]));
    let first = adapter(&server, ctx.clone(), ProviderBudget::new("budget".into(), 10, 100_000, 10), usage.clone(), 0);
    let stream = first.stream(CallPurpose::Main, model(), request(), StreamRequestOptions::default()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        while server.received_requests().await.unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    drop(stream);
    first.drain().await.unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        while usage.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let entry = &usage.lock().unwrap()[0];
    assert!(entry.cancelled);
    assert!(entry.input_tokens.is_none());
    assert!(entry.output_tokens.is_none());
    assert!(!ctx.cancel().is_cancelled(), "closing one consumer must not cancel its parent");
}

#[tokio::test]
async fn prime_provider_native_turn_survives_fresh_adapter_and_rejects_modified_signature() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).respond_with(reply()).expect(2).mount(&server).await;
    let (_root, _scratch, ctx) = context();
    let usage = Arc::new(Mutex::new(vec![]));
    let budget = ProviderBudget::new("budget".into(), 10, 100_000, 10);
    let first = adapter(&server, ctx.clone(), budget.clone(), usage.clone(), 0);
    let message = finish(&first, CallPurpose::Main, Default::default()).await;
    assert!(message.diagnostics.as_ref().unwrap().iter().any(|diagnostic| diagnostic.kind == "helios_native_turn"));
    let fresh = adapter(&server, ctx, budget, usage, 0);
    let mut context = request();
    context.messages.push(pa_agent::types::Message::Assistant(message.clone()));
    context.messages.extend(request().messages);
    let mut stream = fresh.stream(CallPurpose::Main, model(), context.clone(), Default::default()).await.unwrap();
    while stream.next_event().await.is_some() {}
    assert_eq!(stream.result().await.unwrap().stop_reason, pa_agent::types::StopReason::Stop);
    let original = context.clone();
    if let pa_agent::types::Message::Assistant(assistant) = &mut context.messages[1] {
        if let pa_agent::types::AssistantContent::Text(text) = &mut assistant.content[0] {
            text.text.push_str("tampered");
        }
    }
    assert!(fresh.stream(CallPurpose::Main, model(), context, Default::default()).await.is_err());
    let mut foreign = original.clone();
    if let pa_agent::types::Message::Assistant(assistant) = &mut foreign.messages[1] {
        assistant.provider = "foreign".into();
    }
    assert!(fresh.stream(CallPurpose::Main, model(), foreign, Default::default()).await.is_err());
    let mut injected = original;
    if let pa_agent::types::Message::Assistant(assistant) = &mut injected.messages[1] {
        let diagnostic = assistant
            .diagnostics
            .as_mut()
            .unwrap()
            .iter_mut()
            .find(|diagnostic| diagnostic.kind == "helios_native_turn")
            .unwrap();
        diagnostic.details.as_mut().unwrap()["turn"]["headers"] =
            serde_json::json!({"authorization":"Bearer must-not-enter-history"});
    }
    assert!(fresh.stream(CallPurpose::Main, model(), injected, Default::default()).await.is_err());
}
