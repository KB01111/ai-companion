use super::*;
use crate::{
    agent::{
        events::VecSink,
        runtime::{frontend::FrontendToolOutcome, jobs::JobStatus, RuntimeConfig},
        tools::ToolRegistry,
    },
    security::secrets::{provider_account, MemoryStore, SecretStore},
    storage::{
        context::{self, ChatConfig, Preset},
        kv,
    },
};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};
#[cfg(all(windows, feature = "prime-runtime-mxc-tests"))]
#[path = "voice_tests/prime.rs"]
mod prime;
fn reply(delta: Value, finish: &str) -> String {
    format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"id":"voice-fixture","object":"chat.completion.chunk","created":1,"model":"openai/gpt-4o-mini","choices":[{"index":0,"delta":delta,"finish_reason":null}]}),
        json!({"id":"voice-fixture","object":"chat.completion.chunk","created":1,"model":"openai/gpt-4o-mini","choices":[{"index":0,"delta":{},"finish_reason":finish}]})
    )
}
fn options() -> VoiceOptions {
    VoiceOptions {
        mode: VoiceMode::Conversation,
        device: None,
        save_recording: false,
        stop_on_hide: true,
        message_id: None,
        frontend_tools: vec![FrontendToolSpec {
            name: "app_rename_conversation".into(),
            description: "Rename this chat".into(),
            parameters: json!({"type":"object","properties":{"title":{"type":"string"}},"required":["title"],"additionalProperties":false}),
        }],
        context: vec![ContextItem { description: "current UI".into(), value: "companion".into() }],
    }
}
#[tokio::test]
async fn stop_during_parent_proof_gap_cannot_register_or_dispatch_child_while_device_drains() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_secs(30))
                .set_body_raw(reply(json!({"role":"assistant","content":"late"}), "stop"), "text/event-stream"),
        )
        .mount(&server)
        .await;
    let db = Db::open_in_memory().unwrap();
    db.with(|c| {
        conversations::create(c, "gap", Some("openrouter"), Some("openai/gpt-4o-mini"), None)?;
        Ok(())
    })
    .unwrap();
    let rt = runtime(db, &server.uri());
    let (proof_tx, proof_rx) = tokio::sync::oneshot::channel();
    let (device_release, device_wait) = std::sync::mpsc::channel();
    let (device_entered, device_ready) = tokio::sync::oneshot::channel();
    let id = rt
        .start_capability_job("voice", Some("gap".into()), None, move |ctx| async move {
            ctx.track_device(move || {
                let _ = device_entered.send(());
                let _ = device_wait.recv();
            });
            let _ = proof_tx.send(ctx);
            std::future::pending::<AppResult<CapabilityResult>>().await
        })
        .await
        .unwrap();
    let proof = proof_rx.await.unwrap();
    device_ready.await.unwrap();
    let (entered, resume) = rt.pause_parent_admission();
    let admission = tokio::spawn(async move {
        proof
            .agent_turn(
                StartRunRequest {
                    run_id: "gap-child".into(),
                    conversation_id: "gap".into(),
                    user_message: UserMessageInput {
                        id: "gap-user".into(),
                        parent_id: None,
                        text: "Do not dispatch after Stop".into(),
                        parts: None,
                    },
                    assistant_message_id: "gap-answer".into(),
                    frontend_tools: vec![],
                    context: vec![],
                },
                Arc::new(VecSink::default()),
                "main",
            )
            .await
    });
    entered.await.unwrap();
    rt.cancel_capability_job(&id);
    resume.send(()).unwrap();
    let result = admission.await.unwrap();
    tokio::task::yield_now().await;
    let active = rt.active_run_count();
    let requests = server.received_requests().await.unwrap().len();
    let still_owned = rt.is_running("gap");
    device_release.send(()).unwrap();
    let job = finished(&rt, &id).await;
    assert!(result.is_err(), "cancelled parent must reject its delayed child admission");
    assert_eq!(active, 0);
    assert_eq!(requests, 0);
    assert!(still_owned, "device drain retains parent admission");
    assert_eq!(job.status, JobStatus::Cancelled);
}
fn runtime(db: Db, endpoint: &str) -> AgentRuntime {
    db.with(|c| kv::set(c, "providerEndpoints", &json!({"openrouter":format!("{endpoint}/v1")}))).unwrap();
    let secrets = Arc::new(MemoryStore::default());
    secrets.set(&provider_account("openrouter"), "fixture-selected-chat").unwrap();
    secrets.set(crate::capabilities::CapabilityService::Openai.account(), "fixture-media-only").unwrap();
    AgentRuntime::new(db, secrets, Arc::new(ToolRegistry::builtin()), None, RuntimeConfig::default())
}
async fn finished(rt: &AgentRuntime, id: &str) -> crate::agent::runtime::jobs::CapabilityJob {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let job = rt.capability_jobs().await.unwrap().into_iter().find(|j| j.id == id).unwrap();
        if job.status != JobStatus::Running {
            return job;
        }
        assert!(Instant::now() < until, "voice job did not drain");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
#[tokio::test]
async fn voice_job_selected_openrouter_rig_turn_preserves_frontend_owner_preset_and_canonical_messages() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_raw(reply(json!({"role":"assistant","tool_calls":[{"index":0,"id":"rename-call","type":"function","function":{"name":"app_rename_conversation","arguments":"{\"title\":\"Lake\"}"}}]}),"tool_calls"),"text/event-stream")).up_to_n_times(1).mount(&server).await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(
                reply(json!({"role":"assistant","content":"Selected answer"}), "stop"),
                "text/event-stream",
            ),
        )
        .mount(&server)
        .await;
    let db = Db::open_in_memory().unwrap();
    db.with(|c| {
        conversations::create(c, "voice-chat", Some("openrouter"), Some("openai/gpt-4o-mini"), None)?;
        conversations::create(c, "other", None, None, None)?;
        let preset = context::save_preset(
            c,
            Preset {
                id: String::new(),
                name: "Interface only".into(),
                instructions: "Speak succinctly".into(),
                tools: vec!["app_rename_conversation".into()],
                provider: None,
                model: None,
                knowledge_ids: vec![],
            },
            &["app_rename_conversation".into()],
        )?;
        context::set_config(c, "voice-chat", ChatConfig { preset_id: Some(preset.id), ..Default::default() })?;
        Ok(())
    })
    .unwrap();
    let rt = runtime(db.clone(), &server.uri());
    let sink = Arc::new(VecSink::default());
    let task_rt = rt.clone();
    let task_db = db.clone();
    let task_sink = sink.clone();
    let (proof_tx, proof_rx) = tokio::sync::oneshot::channel();
    let id = rt
        .start_capability_job("voice", Some("voice-chat".into()), None, move |ctx| async move {
            let _ = proof_tx.send(ctx.clone());
            let text = run_agent(
                &ctx,
                &AgentTurn {
                    runtime: &task_rt,
                    db: &task_db,
                    owner: "voice-chat",
                    window: "companion",
                    options: &options(),
                    sink: task_sink,
                },
                "Dictated question".into(),
                None,
                &CancellationToken::new(),
            )
            .await?;
            Ok(CapabilityResult::Voice { transcript: text })
        })
        .await
        .unwrap();
    let proof = proof_rx.await.unwrap();
    let public = StartRunRequest {
        run_id: "forged".into(),
        conversation_id: "voice-chat".into(),
        user_message: UserMessageInput {
            id: "forged-user".into(),
            parent_id: None,
            text: "bypass".into(),
            parts: None,
        },
        assistant_message_id: "forged-answer".into(),
        frontend_tools: vec![],
        context: vec![],
    };
    assert!(rt
        .start_run_owned(public.clone(), Arc::new(VecSink::default()), "companion")
        .await
        .unwrap_err()
        .to_string()
        .contains("already responding"));
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(e) =
            sink.events().into_iter().find(|e| matches!(e.payload, AgentEventPayload::ToolFrontendCall { .. }))
        {
            assert!(rt.check_frontend_owner(&e.run_id, "main").is_err());
            rt.check_frontend_owner(&e.run_id, "companion").unwrap();
            rt.submit_frontend_result(
                &e.run_id,
                "rename-call",
                FrontendToolOutcome { ok: true, value: Some(json!({"title":"Lake"})), error: None },
            )
            .unwrap();
            break;
        }
        assert!(Instant::now() < until, "{:?}", sink.events());
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let job = finished(&rt, &id).await;
    assert_eq!(job.status, JobStatus::Completed);
    assert_eq!(job.result, Some(CapabilityResult::Voice { transcript: "Selected answer".into() }));
    let calls = server.received_requests().await.unwrap();
    assert_eq!(calls.len(), 2);
    for call in calls {
        assert_eq!(call.headers["authorization"], "Bearer fixture-selected-chat");
        let body: Value = serde_json::from_slice(&call.body).unwrap();
        assert_eq!(body["model"], "openai/gpt-4o-mini");
        assert_eq!(body["tools"].as_array().unwrap().len(), 1);
        assert_eq!(body["tools"][0]["function"]["name"], "app_rename_conversation");
        assert!(!String::from_utf8_lossy(&call.body).contains("fixture-media-only"));
    }
    db.with(|c| {
        let messages = messages::list_for_conversation(c, "voice-chat")?;
        assert_eq!(messages.len(), 2);
        assert!(messages[0].parts.iter().any(|p| matches!(p,MessagePart::Text{text}if text=="Dictated question")));
        assert_eq!(conversations::head(c, "voice-chat")?, Some(messages[1].id.clone()));
        Ok(())
    })
    .unwrap();
    assert!(proof
        .agent_turn(public, Arc::new(VecSink::default()), "companion")
        .await
        .unwrap_err()
        .to_string()
        .contains("no longer owns"));
}

#[tokio::test]
async fn temporary_voice_close_cancels_child_rig_and_waits_for_owned_device_before_purge() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_secs(30))
                .set_body_raw(reply(json!({"role":"assistant","content":"late"}), "stop"), "text/event-stream"),
        )
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("companion.db")).unwrap();
    let rt = runtime(db.clone(), &server.uri());
    let temp = rt
        .create_temporary_conversation("companion".into(), Some("openrouter".into()), Some("openai/gpt-4o-mini".into()))
        .await
        .unwrap();
    let owner = temp.id;
    let work_db = db.for_conversation(&owner).unwrap();
    let root = db.profile_for(&owner, dir.path()).unwrap();
    let (release, wait) = std::sync::mpsc::channel();
    let task_rt = rt.clone();
    let task_owner = owner.clone();
    let sink = Arc::new(VecSink::default());
    let id = rt
        .start_capability_job("voice", Some(owner.clone()), None, move |ctx| async move {
            ctx.track_device(move || {
                wait.recv().unwrap();
            });
            let text = run_agent(
                &ctx,
                &AgentTurn {
                    runtime: &task_rt,
                    db: &work_db,
                    owner: &task_owner,
                    window: "companion",
                    options: &options(),
                    sink,
                },
                "Temporary speech".into(),
                None,
                &CancellationToken::new(),
            )
            .await?;
            Ok(CapabilityResult::Voice { transcript: text })
        })
        .await
        .unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while server.received_requests().await.unwrap().is_empty() {
        assert!(Instant::now() < until);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let close_rt = rt.clone();
    let close = tokio::spawn(async move { close_rt.close_temporary_chats(Some("companion")).await });
    tokio::time::sleep(Duration::from_millis(150)).await;
    let remaining_children = rt.active_run_count();
    assert!(!close.is_finished());
    assert!(root.exists());
    assert!(rt.is_running(&owner));
    // Always release the synthetic device, including on the unfixed RED path.
    rt.cancel_capability_job(&id);
    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), close).await.unwrap().unwrap().unwrap();
    assert_eq!(remaining_children, 0, "Close itself must cancel child Rig work before device drain");
    assert!(!root.exists());
    assert_eq!(rt.active_run_count(), 0);
    assert!(!rt.is_running(&owner));
    assert!(db.for_conversation(&owner).is_err());
    assert!(!rt.capability_jobs().await.unwrap().iter().any(|j| j.id == id));
    db.with(|c| {
        assert_eq!(c.query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0))?, 0);
        assert_eq!(c.query_row("SELECT count(*) FROM capability_jobs", [], |r| r.get::<_, i64>(0))?, 0);
        Ok(())
    })
    .unwrap();
}
#[tokio::test]
async fn configured_image_capability_is_exposed_as_dedicated_selected_rig_tools() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(reply(json!({"role":"assistant","content":"Ready"}), "stop"), "text/event-stream"),
        )
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("companion.db")).unwrap();
    db.with(|c| {
        conversations::create(c, "images", Some("openrouter"), Some("openai/gpt-4o-mini"), None)?;
        Ok(())
    })
    .unwrap();
    let rt = runtime(db.clone(), &server.uri());
    let task_rt = rt.clone();
    let id = rt
        .start_capability_job("voice", Some("images".into()), None, move |ctx| async move {
            let text = run_agent(
                &ctx,
                &AgentTurn {
                    runtime: &task_rt,
                    db: &db,
                    owner: "images",
                    window: "companion",
                    options: &options(),
                    sink: Arc::new(VecSink::default()),
                },
                "List image capabilities".into(),
                None,
                &CancellationToken::new(),
            )
            .await?;
            Ok(CapabilityResult::Voice { transcript: text })
        })
        .await
        .unwrap();
    assert_eq!(finished(&rt, &id).await.status, JobStatus::Completed);
    let calls = server.received_requests().await.unwrap();
    let body: Value = serde_json::from_slice(&calls[0].body).unwrap();
    let names: Vec<_> =
        body["tools"].as_array().unwrap().iter().filter_map(|v| v["function"]["name"].as_str()).collect();
    assert!(names.contains(&"generate_image") && names.contains(&"edit_image"), "{names:?}");
}
#[tokio::test]
async fn selected_rig_image_tools_require_approval_use_service_http_and_preserve_immutable_versions() {
    use crate::agent::permissions::Decision;
    use base64::Engine;
    let server = MockServer::start().await;
    let images = MockServer::start().await;
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let png = bytes.into_inner();
    Mock::given(method("POST"))
        .and(wiremock::matchers::header("authorization", "Bearer fixture-media-only"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"data":[{"b64_json":base64::engine::general_purpose::STANDARD.encode(&png)}]})),
        )
        .expect(2)
        .mount(&images)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("companion.db")).unwrap();
    db.with(|c| {
        conversations::create(c, "images", Some("openrouter"), Some("openai/gpt-4o-mini"), None)?;
        Ok(())
    })
    .unwrap();
    let rt = runtime(db.clone(), &server.uri());
    rt.media_fixture(images.uri());
    for version in 1..=2 {
        server.reset().await;
        let previous = crate::media_images::gallery(&db, "images").unwrap();
        let (name, args) = if version == 1 {
            ("generate_image", json!({"prompt":"A blue lake","quality":"high","size":"1024x1024"}))
        } else {
            (
                "edit_image",
                json!({"prompt":"Add a boat","referenceIds":[previous[0].asset.id],"previousArtifactId":previous[0].id,"quality":"xhigh","size":"1536x1024"}),
            )
        };
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_raw(reply(json!({"role":"assistant","tool_calls":[{"index":0,"id":format!("image-call-{version}"),"type":"function","function":{"name":name,"arguments":args.to_string()}}]}),"tool_calls"),"text/event-stream")).up_to_n_times(1).mount(&server).await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(200).set_body_raw(
                    reply(json!({"role":"assistant","content":"Image saved"}), "stop"),
                    "text/event-stream",
                ),
            )
            .mount(&server)
            .await;
        let sink = Arc::new(VecSink::default());
        let run_id = format!("image-run-{version}");
        rt.start_run_owned(
            StartRunRequest {
                run_id: run_id.clone(),
                conversation_id: "images".into(),
                user_message: UserMessageInput {
                    id: format!("image-user-{version}"),
                    parent_id: db.with(|c| conversations::head(c, "images")).unwrap(),
                    text: if version == 1 { "Generate a lake" } else { "Edit the lake" }.into(),
                    parts: None,
                },
                assistant_message_id: format!("image-answer-{version}"),
                frontend_tools: vec![],
                context: vec![],
            },
            sink.clone(),
            "companion",
        )
        .await
        .unwrap();
        let until = Instant::now() + Duration::from_secs(8);
        loop {
            if let Some(event) =
                sink.events().into_iter().find(|e| matches!(e.payload, AgentEventPayload::ToolApprovalRequired { .. }))
            {
                if let AgentEventPayload::ToolApprovalRequired {
                    approval_id, tool_call_id, params_hash, preview, ..
                } = event.payload
                {
                    assert!(preview.effect.contains("API charges"));
                    assert_eq!(images.received_requests().await.unwrap().len(), version as usize - 1);
                    rt.resolve_approval(&approval_id, &tool_call_id, &params_hash, Decision::Approve).await.unwrap();
                    break;
                }
            }
            assert!(Instant::now() < until, "{:?}", sink.events());
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        rt.wait_run_finished(&run_id).await;
        assert!(
            sink.events().iter().any(|e| matches!(e.payload, AgentEventPayload::RunCompleted { .. })),
            "{:?}",
            sink.events()
        );
        let gallery = crate::media_images::gallery(&db, "images").unwrap();
        assert_eq!(gallery.len(), 1);
        assert_eq!(gallery[0].version, version);
        assert_eq!(db.with(|c| assets::read(c, dir.path(), "images", &gallery[0].asset.id)).unwrap(), png);
        let history = db.with(|c| crate::storage::artifacts::versions(c, "images", &gallery[0].id, None)).unwrap();
        assert_eq!(history.len(), version as usize);
        if version == 2 {
            assert_eq!(history[0].id, history[1].id);
            assert_ne!(history[0].asset.id, history[1].asset.id);
            assert_eq!(db.with(|c| assets::read(c, dir.path(), "images", &history[1].asset.id)).unwrap(), png);
        }
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests.iter().all(|r| r.headers["authorization"] == "Bearer fixture-selected-chat"));
    }
    let calls = images.received_requests().await.unwrap();
    assert_eq!(calls[0].url.path(), "/generations");
    assert_eq!(calls[1].url.path(), "/edits");
    assert!(String::from_utf8_lossy(&calls[1].body).contains("image[]"));
    assert!(
        rt.capability_jobs().await.unwrap().is_empty(),
        "model tools must use the admitted native run, never nested jobs"
    );
    let source = crate::media_images::gallery(&db, "images").unwrap();
    let fork = db.with(|c| messages::fork(c, "images", &conversations::head(c, "images")?.unwrap())).unwrap();
    let forked = crate::media_images::gallery(&db, &fork.id).unwrap();
    assert_eq!(forked.len(), 1);
    let source_versions = db.with(|c| crate::storage::artifacts::versions(c, "images", &source[0].id, None)).unwrap();
    let fork_versions = db.with(|c| crate::storage::artifacts::versions(c, &fork.id, &forked[0].id, None)).unwrap();
    assert_eq!(fork_versions.len(), 2);
    for (original, copy) in source_versions.iter().zip(&fork_versions) {
        assert_ne!(original.asset.id, copy.asset.id);
        assert_eq!(db.with(|c| assets::read(c, dir.path(), &fork.id, &copy.asset.id)).unwrap(), png);
    }
    for (original, copy) in source.iter().zip(&forked) {
        assert_eq!(copy.asset.conversation_id, fork.id);
        assert_ne!(original.asset.id, copy.asset.id);
        assert!(db.with(|c| assets::get(c, &fork.id, &original.asset.id)).is_err());
        assert_eq!(db.with(|c| assets::read(c, dir.path(), &fork.id, &copy.asset.id)).unwrap(), png);
    }
    let reopened = Db::open(&dir.path().join("companion.db")).unwrap();
    assert_eq!(crate::media_images::gallery(&reopened, &fork.id).unwrap(), forked);
    let forbidden = crate::media_http::ImageRequest {
        prompt: "Foreign version".into(),
        size: "1024x1024".into(),
        quality: "auto".into(),
        reference_ids: vec![source[0].asset.id.clone()],
        previous_artifact_id: Some(source[0].id.clone()),
    };
    assert!(
        crate::media_images::prepare(&reopened, dir.path(), &fork.id, &forbidden, &CancellationToken::new()).is_err()
    );
}
#[test]
fn voice_controls_reject_finish_outside_recording_and_duplicate_finish() {
    let registry = Registry::default();
    let (tx, _rx) = tokio::sync::mpsc::channel(8);
    let snapshot = VoiceSnapshot {
        id: "voice".into(),
        conversation_id: "chat".into(),
        owner_window: "main".into(),
        mode: VoiceMode::Conversation,
        phase: "transcribing".into(),
        muted: false,
        revision: 0,
        transcript: None,
        stop_on_hide: true,
    };
    registry.sessions.lock().unwrap().insert(
        "voice".into(),
        Control {
            snapshot,
            tx,
            turn: CancellationToken::new(),
            pcm: Arc::new(Mutex::new(PcmBuffer::default())),
            observer: Arc::new(|_| {}),
        },
    );
    assert!(registry.control("voice", VoiceControl::Finish).is_err());
    registry.update("voice", "recording", None);
    registry.control("voice", VoiceControl::Finish).unwrap();
    assert!(registry.control("voice", VoiceControl::Finish).is_err());
}

struct SyntheticVoiceIo {
    transcription: String,
    deny: bool,
}
struct ReadAloudIo;
#[async_trait::async_trait]
impl VoiceIo for ReadAloudIo {
    fn device(
        &self,
        pcm: SharedPcm,
        input: bool,
        output: bool,
        name: Option<String>,
        cancel: CancellationToken,
        ready: tokio::sync::oneshot::Sender<AppResult<()>>,
    ) {
        SyntheticVoiceIo { transcription: String::new(), deny: false }.device(pcm, input, output, name, cancel, ready);
    }
    async fn transcribe(&self, _key: &str, _wav: Vec<u8>, _cancel: &CancellationToken) -> AppResult<String> {
        panic!("read aloud cannot transcribe")
    }
    async fn speak(&self, _key: &str, text: &str, _pcm: SharedPcm, _cancel: &CancellationToken) -> AppResult<String> {
        Ok(text.into())
    }
}
#[tokio::test]
async fn read_aloud_uses_selected_ancestry_and_rejects_foreign_explicit_message() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("companion.db")).unwrap();
    db.with(|c| {
        conversations::create(c, "selected", None, None, None)?;
        conversations::create(c, "other", None, None, None)?;
        for (id, parent, owner, text, at) in [
            ("root", None, "selected", "Question", 1),
            ("a", Some("root"), "selected", "Selected branch A", 2),
            ("b", Some("root"), "selected", "Newest sibling B", 3),
            ("foreign", None, "other", "Foreign text", 4),
            ("damaged", Some("root"), "selected", "Damaged off-branch", 5),
        ] {
            messages::upsert(
                c,
                &crate::storage::models::StoredMessage {
                    id: id.into(),
                    conversation_id: owner.into(),
                    parent_id: parent.map(str::to_string),
                    role: if id == "root" { MessageRole::User } else { MessageRole::Assistant },
                    parts: vec![MessagePart::Text { text: text.into() }],
                    status: crate::storage::models::MessageStatus::Complete,
                    stop_reason: None,
                    provider: None,
                    model: None,
                    usage: None,
                    error: None,
                    created_at: at,
                },
            )?;
        }
        conversations::set_head(c, "selected", "a")?;
        // An unrelated damaged body must not be materialized by default narration.
        c.execute("UPDATE messages SET content_json='damaged sibling' WHERE id='damaged'", [])?;
        Ok(())
    })
    .unwrap();
    let rt = runtime(db.clone(), "http://127.0.0.1:1");
    for explicit in [None, Some("foreign")] {
        let registry = rt.voice_registry();
        let mut options = options();
        options.mode = VoiceMode::ReadAloud;
        options.message_id = explicit.map(str::to_string);
        let input = SessionInput {
            runtime: rt.clone(),
            registry: registry.clone(),
            db: db.clone(),
            profile: dir.path().into(),
            owner: "selected".into(),
            window: "main".into(),
            key: "fixture-only".into(),
            options,
            observer: Arc::new(|_| {}),
            sink: Arc::new(VecSink::default()),
            permit: registry.device_gate.clone().try_acquire_owned().unwrap(),
            start: registry.reserve("main", true, true).unwrap(),
        };
        let id = rt
            .start_capability_job("voice", Some("selected".into()), None, move |ctx| {
                session_with(ctx, input, Arc::new(ReadAloudIo))
            })
            .await
            .unwrap();
        let job = finished(&rt, &id).await;
        if explicit.is_none() {
            assert_eq!(
                job.result,
                Some(CapabilityResult::Voice { transcript: "Selected branch A".into() }),
                "{:?}",
                job
            );
        } else {
            assert_eq!(job.status, JobStatus::Failed);
            assert!(job.result.is_none());
        }
    }
}
struct CountedVoiceIo {
    inner: SyntheticVoiceIo,
    calls: Arc<std::sync::atomic::AtomicUsize>,
}
#[async_trait::async_trait]
impl VoiceIo for CountedVoiceIo {
    fn device(
        &self,
        pcm: SharedPcm,
        input: bool,
        output: bool,
        name: Option<String>,
        cancel: CancellationToken,
        ready: tokio::sync::oneshot::Sender<AppResult<()>>,
    ) {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.device(pcm, input, output, name, cancel, ready);
    }
    async fn transcribe(&self, key: &str, wav: Vec<u8>, cancel: &CancellationToken) -> AppResult<String> {
        self.inner.transcribe(key, wav, cancel).await
    }
    async fn speak(&self, key: &str, text: &str, pcm: SharedPcm, cancel: &CancellationToken) -> AppResult<String> {
        self.inner.speak(key, text, pcm, cancel).await
    }
}
#[tokio::test]
async fn pending_voice_start_respects_owner_hide_before_admission_and_explicit_background_mode() {
    for stop_on_hide in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("companion.db")).unwrap();
        db.with(|c| {
            conversations::create(c, "pending", None, None, None)?;
            Ok(())
        })
        .unwrap();
        let rt = runtime(db.clone(), "http://127.0.0.1:1");
        let registry = rt.voice_registry();
        let mut options = options();
        options.mode = VoiceMode::Dictation;
        options.stop_on_hide = stop_on_hide;
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let observed = Arc::new(Mutex::new(Vec::new()));
        let events = observed.clone();
        let input = SessionInput {
            runtime: rt.clone(),
            registry: registry.clone(),
            db,
            profile: dir.path().into(),
            owner: "pending".into(),
            window: "main".into(),
            key: "fixture-media-only".into(),
            options,
            observer: Arc::new(move |s| events.lock().unwrap().push(s)),
            sink: Arc::new(VecSink::default()),
            permit: registry.device_gate.clone().try_acquire_owned().unwrap(),
            start: registry.reserve("main", stop_on_hide, true).unwrap(),
        };
        let admission = rt.hold_voice_admission().await;
        let start_rt = rt.clone();
        let (queued, queued_rx) = tokio::sync::oneshot::channel();
        let io = Arc::new(CountedVoiceIo {
            inner: SyntheticVoiceIo { transcription: "http://127.0.0.1:1/never".into(), deny: false },
            calls: calls.clone(),
        });
        let start = tokio::spawn(async move {
            let _ = queued.send(());
            start_rt
                .start_capability_job("voice", Some("pending".into()), None, move |ctx| session_with(ctx, input, io))
                .await
        });
        queued_rx.await.unwrap();
        rt.voice_window_hidden("main");
        drop(admission);
        let id = start.await.unwrap().unwrap();
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            if observed.lock().unwrap().iter().any(|s| s.phase == "recording") {
                break;
            }
            if rt.capability_jobs().await.unwrap().iter().any(|j| j.id == id && j.status != JobStatus::Running) {
                break;
            }
            assert!(Instant::now() < until);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let recorded = observed.lock().unwrap().iter().any(|s| s.phase == "recording");
        rt.cancel_capability_job(&id);
        finished(&rt, &id).await;
        assert_eq!(recorded, !stop_on_hide, "pending stop-on-hide start recorded after its owner hid");
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), usize::from(!stop_on_hide));
        assert!(registry.device_gate.clone().try_acquire_owned().is_ok());
    }
}
#[async_trait::async_trait]
impl VoiceIo for SyntheticVoiceIo {
    fn device(
        &self,
        pcm: SharedPcm,
        input: bool,
        output: bool,
        _name: Option<String>,
        cancel: CancellationToken,
        ready: tokio::sync::oneshot::Sender<AppResult<()>>,
    ) {
        if self.deny {
            let _ = ready.send(Err(AppError::InvalidInput(
                "Microphone permission denied. Enable access in Windows Privacy settings.".into(),
            )));
            return;
        }
        let _ = ready.send(Ok(()));
        while !cancel.is_cancelled() {
            let mut b = pcm.lock().unwrap();
            if input {
                b.capture(&[0.2; 240], 1, 24_000);
            }
            if output {
                for _ in 0..240 {
                    b.output();
                }
            }
            drop(b);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    async fn transcribe(&self, key: &str, wav: Vec<u8>, cancel: &CancellationToken) -> AppResult<String> {
        crate::media_http::transcribe_at(key, wav, cancel, &self.transcription).await
    }
    async fn speak(&self, _key: &str, _text: &str, _pcm: SharedPcm, _cancel: &CancellationToken) -> AppResult<String> {
        panic!("Dictation must not invoke speech generation")
    }
}
#[tokio::test]
async fn temporary_direct_close_stops_muted_idle_voice_without_stop_on_hide() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("companion.db")).unwrap();
    let rt = runtime(db.clone(), "http://127.0.0.1:1");
    let owner = rt.create_temporary_conversation("main".into(), None, None).await.unwrap().id;
    let root = db.profile_for(&owner, dir.path()).unwrap();
    let registry = rt.voice_registry();
    let mut options = options();
    options.mode = VoiceMode::Dictation;
    options.stop_on_hide = false;
    let input = SessionInput {
        runtime: rt.clone(),
        registry: registry.clone(),
        db: db.for_conversation(&owner).unwrap(),
        profile: root.clone(),
        owner: owner.clone(),
        window: "main".into(),
        key: "fixture-only".into(),
        options,
        observer: Arc::new(|_| {}),
        sink: Arc::new(VecSink::default()),
        permit: registry.device_gate.clone().try_acquire_owned().unwrap(),
        start: registry.reserve("main", false, true).unwrap(),
    };
    let io = Arc::new(SyntheticVoiceIo { transcription: "http://127.0.0.1:1/never".into(), deny: false });
    let id = rt
        .start_capability_job("voice", Some(owner.clone()), None, move |ctx| session_with(ctx, input, io))
        .await
        .unwrap();
    let until = Instant::now() + Duration::from_secs(3);
    while !registry.list().iter().any(|s| s.phase == "recording") {
        assert!(Instant::now() < until);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    registry.control(&id, VoiceControl::Mute).unwrap();
    let close_rt = rt.clone();
    let mut close = tokio::spawn(async move { close_rt.close_temporary_chats(Some("main")).await });
    let direct = tokio::time::timeout(Duration::from_secs(2), &mut close).await.is_ok();
    if !direct {
        rt.cancel_capability_job(&id);
        close.await.unwrap().unwrap();
    }
    assert!(direct, "explicit close must cancel idle/muted capability work without a prior Stop");
    assert!(registry.list().is_empty());
    assert!(registry.device_gate.clone().try_acquire_owned().is_ok());
    assert!(!root.exists());
    assert!(db.for_conversation(&owner).is_err());
    assert!(!rt.capability_jobs().await.unwrap().iter().any(|j| j.conversation_id.as_deref() == Some(&owner)));
}

#[tokio::test]
async fn synthetic_dictation_session_actual_http_persists_text_and_raw_audio_only_when_explicitly_saved() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(wiremock::matchers::header("authorization", "Bearer fixture-media-only"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"text":"Dictated source text"})))
        .expect(2)
        .mount(&server)
        .await;
    for save in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("companion.db")).unwrap();
        db.with(|c| {
            conversations::create(c, "dictation", None, None, None)?;
            Ok(())
        })
        .unwrap();
        let rt = runtime(db.clone(), &server.uri());
        let registry = rt.voice_registry();
        let observed = Arc::new(Mutex::new(Vec::new()));
        let events = observed.clone();
        let permit = registry.device_gate.clone().try_acquire_owned().unwrap();
        let mut options = options();
        options.mode = VoiceMode::Dictation;
        options.save_recording = save;
        let input = SessionInput {
            runtime: rt.clone(),
            registry: registry.clone(),
            db: db.clone(),
            profile: dir.path().into(),
            owner: "dictation".into(),
            window: "main".into(),
            key: "fixture-media-only".into(),
            options,
            observer: Arc::new(move |s| events.lock().unwrap().push(s)),
            sink: Arc::new(VecSink::default()),
            permit,
            start: registry.reserve("main", true, true).unwrap(),
        };
        let io = Arc::new(SyntheticVoiceIo { transcription: server.uri(), deny: false });
        let id = rt
            .start_capability_job("voice", Some("dictation".into()), None, move |ctx| session_with(ctx, input, io))
            .await
            .unwrap();
        let until = Instant::now() + Duration::from_secs(3);
        while !registry.list().iter().any(|s| s.phase == "recording") {
            assert!(Instant::now() < until);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(
            registry.device_gate.clone().try_acquire_owned().is_err(),
            "second window cannot grab a duplicate device"
        );
        tokio::time::sleep(Duration::from_millis(150)).await;
        registry.control(&id, VoiceControl::Finish).unwrap();
        let job = finished(&rt, &id).await;
        assert_eq!(job.status, JobStatus::Completed);
        let Some(CapabilityResult::Dictation { text, recording }) = job.result else { panic!("missing dictation") };
        assert_eq!(text, "Dictated source text");
        assert_eq!(recording.is_some(), save);
        assert!(registry.list().is_empty());
        let _permit = registry.device_gate.clone().try_acquire_owned().unwrap();
        db.with(|c| {
            assert_eq!(c.query_row("SELECT count(*) FROM assets", [], |r| r.get::<_, i64>(0))?, i64::from(save));
            assert_eq!(messages::list_for_conversation(c, "dictation")?.len(), 0);
            if let Some(a) = recording {
                assert_eq!(assets::context(c, &a.id)?.as_deref(), Some("Dictated source text"));
                assert!(assets::read(c, dir.path(), "dictation", &a.id)?.starts_with(b"RIFF"));
            }
            Ok(())
        })
        .unwrap();
        assert!(observed
            .lock()
            .unwrap()
            .iter()
            .any(|s| s.phase == "completed" && s.transcript.as_deref() == Some("Dictated source text")));
        let reopened = runtime(Db::open(&dir.path().join("companion.db")).unwrap(), &server.uri());
        assert!(reopened.capability_jobs().await.unwrap().iter().any(|j| j.id == id
            && j.result
                .as_ref()
                .is_some_and(|r| matches!(r,CapabilityResult::Dictation{text,..}if text=="Dictated source text"))));
    }
}
#[tokio::test]
async fn synthetic_device_permission_denial_and_stop_discard_unfinished_recordings() {
    for deny in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("companion.db")).unwrap();
        db.with(|c| {
            conversations::create(c, "dictation", None, None, None)?;
            Ok(())
        })
        .unwrap();
        let rt = runtime(db.clone(), "http://127.0.0.1:1");
        let registry = rt.voice_registry();
        let mut options = options();
        options.mode = VoiceMode::Dictation;
        options.save_recording = true;
        let input = SessionInput {
            runtime: rt.clone(),
            registry: registry.clone(),
            db: db.clone(),
            profile: dir.path().into(),
            owner: "dictation".into(),
            window: "main".into(),
            key: "fixture-media-only".into(),
            options,
            observer: Arc::new(|_| {}),
            sink: Arc::new(VecSink::default()),
            permit: registry.device_gate.clone().try_acquire_owned().unwrap(),
            start: registry.reserve("main", true, true).unwrap(),
        };
        let io = Arc::new(SyntheticVoiceIo { transcription: "http://127.0.0.1:1/never".into(), deny });
        let id = rt
            .start_capability_job("voice", Some("dictation".into()), None, move |ctx| session_with(ctx, input, io))
            .await
            .unwrap();
        if !deny {
            let until = Instant::now() + Duration::from_secs(3);
            while !registry.list().iter().any(|s| s.phase == "recording") {
                assert!(Instant::now() < until);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            rt.cancel_capability_job(&id);
        }
        let job = finished(&rt, &id).await;
        assert_eq!(job.status, if deny { JobStatus::Failed } else { JobStatus::Cancelled });
        if deny {
            assert!(job.error.unwrap().contains("permission denied"));
        }
        assert!(job.result.is_none());
        assert!(registry.list().is_empty());
        assert!(registry.device_gate.clone().try_acquire_owned().is_ok());
        db.with(|c| {
            assert_eq!(c.query_row("SELECT count(*) FROM assets", [], |r| r.get::<_, i64>(0))?, 0);
            Ok(())
        })
        .unwrap();
    }
}
#[tokio::test]
async fn unknown_model_with_configured_image_tools_keeps_4096_fallback_and_real_request_budget() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(reply(json!({"role":"assistant","content":"Ready"}), "stop"), "text/event-stream"),
        )
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("companion.db")).unwrap();
    db.with(|c| {
        conversations::create(c, "unknown", Some("openrouter"), Some("fixture-unknown"), None)?;
        // Keep this near-capacity fixture focused on the tool-schema/fallback calculation.
        // Profile instruction composition and its charged bytes have separate coverage.
        c.execute("UPDATE agent_profiles SET instructions='' WHERE id='personal'", [])?;
        Ok(())
    })
    .unwrap();
    let rt = runtime(db.clone(), &server.uri());
    let sink = Arc::new(VecSink::default());
    let frontend = [
        "app_set_theme",
        "app_set_window_mode",
        "app_open_settings",
        "app_new_conversation",
        "app_rename_conversation",
    ]
    .into_iter()
    .map(|name| FrontendToolSpec {
        name: name.into(),
        description: "A user requested app control".into(),
        parameters: json!({"type":"object","properties":{"value":{"type":"string"}},"additionalProperties":false}),
    })
    .collect();
    rt.start_run_owned(
        StartRunRequest {
            run_id: "unknown-run".into(),
            conversation_id: "unknown".into(),
            user_message: UserMessageInput {
                id: "unknown-user".into(),
                parent_id: None,
                text: "Hello".into(),
                parts: None,
            },
            assistant_message_id: "unknown-answer".into(),
            frontend_tools: frontend,
            context: vec![],
        },
        sink.clone(),
        "main",
    )
    .await
    .unwrap();
    rt.wait_run_finished("unknown-run").await;
    assert!(
        sink.events().iter().any(|e| matches!(e.payload, AgentEventPayload::RunCompleted { .. })),
        "{:?}",
        sink.events()
    );
    assert!(sink
        .events()
        .iter()
        .any(|e| matches!(e.payload, AgentEventPayload::ContextUpdated { context_window: 4096, fallback: true, .. })));
    let calls = server.received_requests().await.unwrap();
    let body: Value = serde_json::from_slice(&calls[0].body).unwrap();
    assert_eq!(body["tools"].as_array().unwrap().len(), 11);
    assert!(body["max_tokens"].as_u64().unwrap() >= 256);
}
