use super::*;
#[cfg(feature = "prime-runtime-mxc-tests")]
struct LastUserContains(&'static str);
#[cfg(feature = "prime-runtime-mxc-tests")]
impl wiremock::Match for LastUserContains {
    fn matches(&self, request: &wiremock::Request) -> bool {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|message| message["role"] == "user")
            .is_some_and(|message| message["content"].to_string().contains(self.0))
    }
}
struct ChatFixture {
    server: wiremock::MockServer,
    runtime: AgentRuntime,
    db: Db,
    sink: Arc<crate::agent::events::VecSink>,
    config: PrimePreviewConfig,
    frontend_tools: Vec<FrontendToolSpec>,
    parts: Option<Vec<UserPartInput>>,
    _assets: tempfile::TempDir,
    _scratch: tempfile::TempDir,
    _profile: tempfile::TempDir,
}

#[tokio::test]
async fn prime_never_offers_legacy_execution_backends_even_when_globally_available() {
    struct LegacyTool(ToolSpec);
    #[async_trait::async_trait]
    impl Tool for LegacyTool {
        fn spec(&self) -> &ToolSpec {
            &self.0
        }
        async fn prepare(&self, _: &Value, _: &ToolContext) -> Result<Prepared, ToolError> {
            panic!("Prime cannot prepare a legacy executable backend")
        }
        async fn execute(&self, _: &Value, _: &ToolContext, _: &CancellationToken) -> Result<Value, ToolError> {
            panic!("Prime cannot execute a legacy backend")
        }
    }
    let mut fixture = ChatFixture::new().await;
    let mut registry = ToolRegistry::builtin();
    for name in ["run_sandboxed_command", "run_python_analysis"] {
        registry = registry.with(Arc::new(LegacyTool(ToolSpec {
            name,
            description: "Globally available legacy execution fixture",
            input_schema: json!({"type":"object","properties":{},"additionalProperties":false}),
            output_schema: json!({"type":"object"}),
            permission: PermissionLevel::Write,
        })));
    }
    Arc::get_mut(&mut fixture.runtime.inner).unwrap().tools = Arc::new(registry);
    fixture.run().await;
    let requests = fixture.server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let body: Value = serde_json::from_slice(&requests[0].body).unwrap();
    let names = body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect::<Vec<_>>();
    assert!(names.contains(&pa_types::ai::PYTHON_TOOL_NAME));
    assert!(!names.contains(&"run_sandboxed_command") && !names.contains(&"run_python_analysis"));
}

#[tokio::test]
async fn prime_prompt_and_schema_match_python_and_child_authority() {
    for python_allowed in [false, true] {
        for subagents in [false, true] {
            let fixture = ChatFixture::with_config(RuntimeConfig {
                subagents,
                guard: GuardConfig::disabled(),
                ..Default::default()
            })
            .await;
            if !python_allowed {
                fixture
                    .db
                    .with(|conn| {
                        conn.execute("UPDATE agent_profiles SET tools_json='[]' WHERE id='personal'", [])?;
                        Ok(())
                    })
                    .unwrap();
            }
            fixture.run().await;
            let answer = fixture.db.with(|conn| messages::get(conn, "prime-answer")).unwrap().unwrap();
            assert_eq!(answer.status, MessageStatus::Complete, "{:?}", answer.error);
            let requests = fixture.server.received_requests().await.unwrap();
            assert_eq!(requests.len(), 1);
            let body: Value = serde_json::from_slice(&requests[0].body).unwrap();
            let offered_python = body["tools"].as_array().is_some_and(|tools| {
                tools.iter().any(|tool| tool["function"]["name"] == pa_types::ai::PYTHON_TOOL_NAME)
            });
            assert_eq!(offered_python, python_allowed);
            let prompt = body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|message| message["role"] == "system")
                .map(|message| message["content"].to_string())
                .collect::<Vec<_>>()
                .join("\n");
            assert_eq!(prompt.contains("Subagent spawning is available"), python_allowed && subagents);
            assert!(!prompt.contains("waits at most 1 second"));
            assert!(!prompt.contains("completions wake you"));
            assert!(!prompt.contains("completion notices collect the results"));
            if python_allowed {
                assert!(prompt.contains("No background shell completion notices are wired"));
                assert!(prompt.contains("waits for completion, subject to the cell timeout"));
            } else {
                assert!(prompt.contains("This session has no Python REPL"));
                assert!(!prompt.contains("The prime-agent harness has one tool"));
                assert!(!prompt.contains("Pre-installed Python packages"));
                assert!(!prompt.contains("empty Python namespace"));
                assert!(!prompt.contains("Install additional packages"));
                assert!(body["tools"].as_array().is_none_or(Vec::is_empty));
            }
        }
    }
}

#[tokio::test]
async fn prime_uses_owned_semantic_memory_and_records_only_canonical_profile_revisions() {
    use crate::vector::{
        types::{Distance, EmbeddingConfig, UpsertRequest, VectorConfig},
        VectorStore,
    };
    use wiremock::{
        matchers::{header, method, path},
        Mock, ResponseTemplate,
    };
    for steps in [20, 1] {
        let expected_embeddings = if steps == 1 { 1 } else { 2 };
        let fixture = ChatFixture::with_config(RuntimeConfig {
            max_steps: steps,
            guard: GuardConfig::disabled(),
            ..Default::default()
        })
        .await;
        fixture.db.with(|conn| {
        conn.execute("INSERT INTO memories(id,scope,body,status,profile_id,updated_at) VALUES ('owned-preference','profile','OWNED_PERSONAL_HERB','approved','personal',1),('foreign-preference','profile','FOREIGN_CODING_SECRET','approved','coding',1),('unapproved-preference','profile','UNAPPROVED_PERSONAL_SECRET','proposed','personal',1)",[])?;
        Ok(())
    }).unwrap();
        Mock::given(method("POST")).and(path("/v1/embeddings")).and(header("authorization","Bearer owned-chat-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"object":"list","data":[{"object":"embedding","index":0,"embedding":[1.0,0.0]}],"model":"owned-memory-embedding","usage":{"prompt_tokens":2,"total_tokens":2}}))).expect(expected_embeddings).mount(&fixture.server).await;
        let vectors = Arc::new(VectorStore::new(
            fixture.db.clone(),
            fixture._profile.path().join("vectors"),
            fixture.runtime.inner.secrets.clone(),
        ));
        vectors
            .upsert(UpsertRequest {
                id: uuid::Uuid::new_v4().to_string(),
                text: "Unscoped vector must stay outside prompt".into(),
                source: "legacy".into(),
                vector: Some(vec![1., 0.]),
                updated_at_ms: None,
                config: Some(VectorConfig {
                    dimension: 2,
                    distance: Distance::Cosine,
                    embedding: Some(EmbeddingConfig {
                        provider: ProviderId::OpenAi,
                        model: "owned-memory-embedding".into(),
                    }),
                    remote: None,
                }),
                remote_api_key: None,
            })
            .await
            .unwrap();
        fixture.runtime.set_vector_store(vectors).unwrap();
        fixture.run().await;
        let requests = fixture.server.received_requests().await.unwrap();
        assert_eq!(
            requests.len(),
            expected_embeddings as usize + 1,
            "auxiliary work must preserve the final main call"
        );
        for request in &requests {
            let body = String::from_utf8_lossy(&request.body);
            assert!(
                !body.contains("FOREIGN_CODING_SECRET")
                    && !body.contains("UNAPPROVED_PERSONAL_SECRET")
                    && !body.contains("Unscoped vector must stay outside prompt")
            );
        }
        let chat = requests.iter().find(|request| request.url.path() == "/v1/chat/completions").unwrap();
        assert!(String::from_utf8_lossy(&chat.body).contains("OWNED_PERSONAL_HERB"));
        let state = fixture.db.with(|conn| crate::storage::context::state(conn, "conv")).unwrap();
        assert_eq!(state.used_memories.len(), 1);
        assert_eq!(state.used_memories[0].id, "owned-preference");
        assert_eq!(state.used_memories[0].revision, 1);
        assert_eq!(state.used_memories[0].profile_id, Some(crate::storage::agent_profiles::AgentProfileId::Personal));
        let audit = fixture.db.with(|conn| audit::audit_for_run(conn, "prime-run")).unwrap();
        let embeddings = audit
            .iter()
            .filter(|row| row.kind == "prime.provider_attempt" && row.detail["operation"] == "embedding")
            .collect::<Vec<_>>();
        assert_eq!(embeddings.len(), expected_embeddings as usize);
        for attempt in embeddings {
            assert_eq!(attempt.detail["purpose"], "Auxiliary");
            assert_eq!(attempt.detail["provider"], "openai");
            assert_eq!(attempt.detail["model"], "owned-memory-embedding");
            assert!(attempt.detail["inputTokens"].is_null(), "missing embedding billing must remain unknown");
        }
    }
}
impl ChatFixture {
    async fn new() -> Self {
        Self::with_config(RuntimeConfig { guard: GuardConfig::disabled(), ..Default::default() }).await
    }
    async fn with_config(runtime_config: RuntimeConfig) -> Self {
        use wiremock::{
            matchers::{method, path},
            Mock, MockServer, ResponseTemplate,
        };
        let server = MockServer::start().await;
        let response = format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"id":"prime","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{"role":"assistant","content":"Prime answer"},"finish_reason":null}]}),
            json!({"id":"prime","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}})
        );
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(response, "text/event-stream"))
            .mount(&server)
            .await;
        let (_assets, _scratch, context, _) = crate::agent::prime::host_tests::owner(
            crate::agent::prime::host::ExecutionBudget::new("budget".into(), 8),
            false,
        );
        let config = PrimePreviewConfig {
            assets: context.assets().clone(),
            scratch: _scratch.path().into(),
            private_checkout: None,
            profile_id: "personal".into(),
            branch_id: "root".into(),
            workspace_id: "private".into(),
            grants_revision: 1,
            original_repository: None,
            project_instructions: None,
            owned_scratch: None,
        };
        let _profile = tempfile::tempdir().unwrap();
        let db = Db::open(&_profile.path().join("helios.sqlite")).unwrap();
        db.with(|c| {
            conversations::create(c, "conv", Some("openai"), Some("host-model"), None)?;
            conversations::set_model(
                c,
                "conv",
                "openai",
                "host-model",
                &ModelSettings { context_window: Some(65_536), ..Default::default() },
            )?;
            kv::set(c, "providerEndpoints", &json!({"openai":format!("{}/v1",server.uri())}))?;
            // These tests budget the exact request; the interface-block instructions are covered separately.
            kv::set(c, "appSettings", &json!({"generativeUi": false}))?;
            Ok(())
        })
        .unwrap();
        let secrets = Arc::new(crate::security::secrets::MemoryStore::default());
        secrets.set(&provider_account("openai"), "owned-chat-key").unwrap();
        let runtime = AgentRuntime::new(db.clone(), secrets, Arc::new(ToolRegistry::builtin()), None, runtime_config);
        Self {
            _assets,
            _scratch,
            _profile,
            server,
            runtime,
            db,
            sink: Arc::new(crate::agent::events::VecSink::default()),
            config,
            frontend_tools: vec![],
            parts: None,
        }
    }
    async fn run(&self) {
        self.run_ids("prime-run", "prime-user", "prime-answer", None).await;
    }
    async fn reply_with_tool(&self, id: &str, name: &str, args: Value) {
        use wiremock::{matchers::method, Mock, ResponseTemplate};
        let response = format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"id":"tool","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":name,"arguments":args.to_string()}}]},"finish_reason":null}]}),
            json!({"id":"tool","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}})
        );
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(response, "text/event-stream"))
            .with_priority(1)
            .up_to_n_times(1)
            .expect(1)
            .mount(&self.server)
            .await;
    }
    #[cfg(feature = "prime-runtime-mxc-tests")]
    async fn approve_exact(&self, id: &str, code: &str) {
        // A later approval follows the prior contained cell, including cold startup.
        let (approval, hash, preview) = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                if let Some(found) = self.sink.events().iter().find_map(|event| match &event.payload {
                    AgentEventPayload::ToolApprovalRequired {
                        tool_call_id, approval_id, params_hash, preview, ..
                    } if tool_call_id == id => Some((approval_id.clone(), params_hash.clone(), preview.clone())),
                    _ => None,
                }) {
                    return found;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|error| panic!("approval {id} was not emitted: {error}; events={:?}", self.sink.events()));
        assert_eq!(preview.params[0].value, code);
        self.runtime.resolve_approval(&approval, id, &hash, Decision::Approve).await.unwrap();
    }
    fn seed_history(&self, count: i64, width: usize) -> Option<String> {
        self.db
            .with(|conn| {
                let tx = conn.transaction()?;
                let mut parent = None;
                for index in 0..count {
                    for (role, suffix, text) in [
                        (MessageRole::User, "u", format!("Saved note {index}: {}", "a".repeat(width))),
                        (MessageRole::Assistant, "a", format!("Earlier answer {index}")),
                    ] {
                        let id = format!("history-{index}-{suffix}");
                        messages::upsert(
                            &tx,
                            &StoredMessage {
                                id: id.clone(),
                                conversation_id: "conv".into(),
                                parent_id: parent,
                                role,
                                parts: vec![MessagePart::Text { text }],
                                status: MessageStatus::Complete,
                                stop_reason: None,
                                provider: None,
                                model: None,
                                usage: None,
                                error: None,
                                created_at: index,
                            },
                        )?;
                        parent = Some(id);
                    }
                }
                tx.commit()?;
                Ok(parent)
            })
            .unwrap()
    }
    async fn run_ids(&self, run: &str, user: &str, assistant: &str, parent: Option<&str>) {
        self.runtime
            .start_prime_preview_owned(
                StartRunRequest {
                    run_id: run.into(),
                    conversation_id: "conv".into(),
                    user_message: UserMessageInput {
                        id: user.into(),
                        parent_id: parent.map(str::to_string),
                        text: "hello".into(),
                        parts: self.parts.clone(),
                    },
                    assistant_message_id: assistant.into(),
                    frontend_tools: self.frontend_tools.clone(),
                    context: vec![],
                },
                self.sink.clone(),
                "main",
                self.config.clone(),
            )
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(45), async {
            while self.runtime.is_running("conv") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn changed_memory_revokes_follow_up_model_calls_and_preserves_the_reason_after_final_save() {
    use wiremock::{
        matchers::{method, path},
        Mock, ResponseTemplate,
    };
    struct EditBeforeReply {
        db: Db,
        body: String,
    }
    impl wiremock::Respond for EditBeforeReply {
        fn respond(&self, _: &wiremock::Request) -> ResponseTemplate {
            self.db
                .with(|conn| {
                    crate::storage::context::review_memory(
                        conn,
                        "leased-memory",
                        "edited",
                        Some("Changed after initial request"),
                        1,
                    )
                })
                .unwrap();
            ResponseTemplate::new(200).set_body_raw(self.body.clone(), "text/event-stream")
        }
    }
    let fixture = ChatFixture::new().await;
    fixture.db.with(|conn| {
        conn.execute("INSERT INTO memories(id,scope,body,status,profile_id,updated_at) VALUES('leased-memory','profile','Initial approved preference','approved','personal',1)",[])?;Ok(())
    }).unwrap();
    let response = format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"id":"tool","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":"proposal","type":"function","function":{"name":"propose_memory","arguments":json!({"scope":"chat","body":"A separate unapproved proposal"}).to_string()}}]},"finish_reason":null}]}),
        json!({"id":"tool","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}})
    );
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(EditBeforeReply { db: fixture.db.clone(), body: response })
        .with_priority(1)
        .up_to_n_times(1)
        .expect(1)
        .mount(&fixture.server)
        .await;
    fixture.run().await;
    assert_eq!(
        fixture.server.received_requests().await.unwrap().len(),
        1,
        "no follow-up request may include the revoked memory context"
    );
    let events = fixture.sink.events();
    assert!(events.iter().any(|event|matches!(&event.payload,AgentEventPayload::ContextUpdated {runtime_notice:Some(notice),..} if notice.contains("Memory context changed"))),"{events:?}");
    assert!(
        !events.iter().any(|event| matches!(&event.payload, AgentEventPayload::RunCompleted { .. })),
        "revoked context cannot produce a complete terminal answer"
    );
}

#[tokio::test]
async fn native_audio_preserves_owned_bytes_declared_route_and_literal_user_content_without_extra_model_calls() {
    let mut fixture = ChatFixture::new().await;
    let wav = crate::media_audio::wav(&vec![0; 240_000]);
    let endpoint = format!("{}/v1", fixture.server.uri());
    let declaration = crate::audio_input::declaration(ProviderId::OpenAi, "gpt-audio-1.5", Some(&endpoint)).unwrap();
    let asset = fixture
        .db
        .with(|conn| {
            // Selecting a different model deliberately clears a previous route
            // declaration. Match the UI: select first, then explicitly declare.
            conversations::set_model(
                conn,
                "conv",
                "openai",
                "gpt-audio-1.5",
                &ModelSettings { context_window: Some(65536), ..Default::default() },
            )?;
            conversations::set_model(
                conn,
                "conv",
                "openai",
                "gpt-audio-1.5",
                &ModelSettings { context_window: Some(65536), native_audio: Some(declaration), ..Default::default() },
            )?;
            crate::storage::assets::import(conn, fixture._profile.path(), "conv", "owned.wav", wav.as_slice())
        })
        .unwrap();
    fixture.parts = Some(vec![
        UserPartInput::Text { text: "/compact is literal text; describe this sound".into() },
        UserPartInput::Asset { asset_id: asset.id },
    ]);
    fixture.run().await;
    let answer = fixture.db.with(|conn| messages::get(conn, "prime-answer")).unwrap().unwrap();
    assert_eq!(answer.status, MessageStatus::Complete, "{:?}; {:?}", answer.error, fixture.sink.events());
    fixture.parts = None;
    fixture.run_ids("audio-followup", "audio-followup-user", "audio-followup-answer", Some("prime-answer")).await;
    let followup = fixture.db.with(|conn| messages::get(conn, "audio-followup-answer")).unwrap().unwrap();
    assert_eq!(followup.status, MessageStatus::Complete, "{:?}", followup.error);
    let requests = fixture.server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2, "A fresh or restored audio context must not spuriously compact base64 as text");
    let body: Value = serde_json::from_slice(&requests[0].body).unwrap();
    let parts = body["messages"].as_array().unwrap().last().unwrap()["content"].as_array().unwrap();
    assert!(parts.iter().any(|part| part["type"] == "input_audio" && part["input_audio"]["format"] == "wav"));
    assert!(parts
        .iter()
        .any(|part| part["text"].as_str().is_some_and(|text| text.contains("/compact is literal text"))));
    assert!(!body.to_string().contains("hostMediaBudget"), "Planning metadata must never be sent as user content");
    use base64::Engine;
    let data =
        parts.iter().find(|part| part["type"] == "input_audio").unwrap()["input_audio"]["data"].as_str().unwrap();
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(data).unwrap(), wav);
}

#[tokio::test]
async fn prime_owned_attachments_keep_native_images_cached_observations_and_local_documents() {
    for native in [false, true] {
        let mut fixture = ChatFixture::new().await;
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let (picture, document) = fixture
            .db
            .with(|conn| {
                if native {
                    conversations::set_model(
                        conn,
                        "conv",
                        "openai",
                        "gpt-4.1",
                        &ModelSettings { context_window: Some(65_536), ..Default::default() },
                    )?;
                }
                let picture = crate::storage::assets::import(
                    conn,
                    fixture._profile.path(),
                    "conv",
                    "owned.png",
                    png.into_inner().as_slice(),
                )?;
                if !native {
                    crate::storage::assets::save_context(conn, &picture.id, "Cached owned visual observation")?;
                }
                let document = crate::storage::assets::import(
                    conn,
                    fixture._profile.path(),
                    "conv",
                    "owned.txt",
                    b"Local owned document body".as_slice(),
                )?;
                Ok((picture, document))
            })
            .unwrap();
        fixture.parts = Some(vec![
            UserPartInput::Text { text: "Read these attachments".into() },
            UserPartInput::Asset { asset_id: picture.id },
            UserPartInput::Asset { asset_id: document.id },
        ]);
        fixture.run().await;
        let answer = fixture.db.with(|conn| messages::get(conn, "prime-answer")).unwrap().unwrap();
        assert_eq!(answer.status, MessageStatus::Complete, "{:?}", answer.error);
        let requests = fixture.server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 1, "owned native/cached inputs must not start auxiliary requests");
        let body: Value = serde_json::from_slice(&requests[0].body).unwrap();
        let prompt = body["messages"].to_string();
        assert!(prompt.contains("Local owned document body"));
        assert_eq!(prompt.contains("image_url"), native);
        assert_eq!(prompt.contains("Cached owned visual observation"), !native);
    }
}

#[cfg(feature = "prime-runtime-mxc-tests")]
#[tokio::test]
#[ignore = "requires immutable packaged runtime and a real Windows MXC host"]
async fn prime_recursive_host_runs_two_children_and_refuses_a_third_in_the_same_family() {
    use wiremock::{matchers::method, Mock, ResponseTemplate};
    let mut fixture = ChatFixture::new().await;
    fixture.config.assets = VerifiedPrimeAssets::verify(
        &PathBuf::from(std::env::var("HELIOS_PRIME_MXC_TEST_ROOT").unwrap()),
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/prime-runtime.lock.json")),
        &CancellationToken::new(),
    )
    .unwrap();
    for label in ["child-alpha", "child-beta"] {
        let response = format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"id":label,"object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{"role":"assistant","content":label},"finish_reason":null}]}),
            json!({"id":label,"object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}})
        );
        Mock::given(method("POST"))
            .and(LastUserContains(label))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_raw(response, "text/event-stream")
                    .set_delay(Duration::from_secs(1)),
            )
            .with_priority(1)
            .expect(1)
            .mount(&fixture.server)
            .await;
    }
    let code="from rlm import spawn, collect, list_subagents\na = await spawn('child-alpha', name='alpha')\nb = await spawn('child-beta', name='beta')\ntry:\n    await spawn('child-third', name='third')\n    raise AssertionError('third child must be denied')\nexcept RuntimeError as error:\n    assert 'Two child agents' in str(error), str(error)\n    print('THIRD_CHILD_DENIED')\nresults = await collect([a, b], timeout_ms=20000)\nassert all(item.settled and item.status == 'done' for item in results), results\nassert {item.answer_text for item in results} == {'child-alpha', 'child-beta'}, results\nroster = await list_subagents()\nassert len(roster) == 2\nprint('TWO_OWNED_CHILDREN_COMPLETED')";
    fixture.reply_with_tool("parent-spawn", pa_types::ai::PYTHON_TOOL_NAME, json!({"code":code})).await;
    tokio::join!(fixture.run(), fixture.approve_exact("parent-spawn", code));
    let answer = fixture.db.with(|conn| messages::get(conn, "prime-answer")).unwrap().unwrap();
    assert_eq!(answer.status, MessageStatus::Complete, "{:?}", answer.error);
    assert!(answer.parts.iter().any(|part|matches!(part,MessagePart::ToolCall {tool_call_id,result:Some(result),is_error:false,..} if tool_call_id=="parent-spawn"&&result.to_string().contains("TWO_OWNED_CHILDREN_COMPLETED")&&result.to_string().contains("THIRD_CHILD_DENIED"))),"{:?}",answer.parts);
    assert_eq!(answer.usage, Some(Usage { input_tokens: Some(20), output_tokens: Some(8) }));
    let audit = fixture.db.with(|conn| audit::audit_for_run(conn, "prime-run")).unwrap();
    assert_eq!(audit.iter().filter(|row| row.kind == "prime.child_requested").count(), 2);
    let sessions = audit
        .iter()
        .filter(|row| row.kind == "prime.provider_attempt")
        .map(|row| row.detail["primeSessionId"].as_str().unwrap())
        .collect::<HashSet<_>>();
    assert_eq!(sessions.len(), 3, "the root and children retain separate immutable session identities");
    assert_eq!(fixture.server.received_requests().await.unwrap().len(), 4);
}
#[tokio::test]
async fn prime_interface_tool_records_only_the_matching_host_result() {
    let mut fixture = ChatFixture::new().await;
    fixture.frontend_tools = vec![FrontendToolSpec {
        name: "set_theme".into(),
        description: "Change the requested app theme".into(),
        parameters: json!({"type":"object","properties":{"theme":{"type":"string"}},"required":["theme"],"additionalProperties":false}),
    }];
    fixture.reply_with_tool("owned-ui", "set_theme", json!({"theme":"dark"})).await;
    let interface = async {
        tokio::time::timeout(Duration::from_secs(10),async {
            loop {
                if fixture.sink.events().iter().any(|event|matches!(&event.payload,AgentEventPayload::ToolFrontendCall {tool_call_id,tool_name,args} if tool_call_id=="owned-ui" && tool_name=="set_theme" && args==&json!({"theme":"dark"}))) {break;}
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.unwrap();
        let outcome = FrontendToolOutcome { ok: true, value: Some(json!({"applied":"dark"})), error: None };
        assert!(fixture.runtime.submit_frontend_result("other-run", "owned-ui", outcome.clone()).is_err());
        fixture.runtime.submit_frontend_result("prime-run", "owned-ui", outcome.clone()).unwrap();
        assert!(fixture.runtime.submit_frontend_result("prime-run", "owned-ui", outcome).is_err());
    };
    tokio::join!(fixture.run(), interface);
    let answer = fixture.db.with(|conn| messages::get(conn, "prime-answer")).unwrap().unwrap();
    assert_eq!(answer.status, MessageStatus::Complete, "{:?}", answer.error);
    assert!(answer.parts.iter().any(|part|matches!(part,MessagePart::ToolCall {tool_call_id,result:Some(result),is_error:false,..} if tool_call_id=="owned-ui" && result==&json!({"applied":"dark"}))),"{:?}",answer.parts);
    let audit = fixture.db.with(|conn| audit::audit_for_run(conn, "prime-run")).unwrap();
    assert!(audit
        .iter()
        .any(|row| row.kind == "frontend_tool.completed" && row.subject.as_deref() == Some("owned-ui")));
}

#[cfg(feature = "prime-runtime-mxc-tests")]
#[tokio::test]
#[ignore = "requires immutable packaged runtime and a real Windows MXC host"]
async fn prime_child_kernel_keeps_its_own_approval_call_identity_and_returns_actual_output() {
    use wiremock::{matchers::method, Mock, ResponseTemplate};
    let mut fixture = ChatFixture::new().await;
    fixture.config.assets = VerifiedPrimeAssets::verify(
        &PathBuf::from(std::env::var("HELIOS_PRIME_MXC_TEST_ROOT").unwrap()),
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/prime-runtime.lock.json")),
        &CancellationToken::new(),
    )
    .unwrap();
    let child_code="from rlm import end_turn\nopen('child-proof.txt', 'w').write('owned child')\nprint('CHILD_KERNEL_RESULT')\nawait end_turn()";
    let parent_code="from rlm import spawn, collect\nchild = await spawn('nested-kernel-child', name='worker')\nresults = await collect(child, timeout_ms=20000)\nassert len(results) == 1 and results[0].status == 'done', results\nassert 'CHILD_KERNEL_RESULT' in results[0].answer_text, results\nassert open('child-proof.txt').read() == 'owned child'\nprint('CONTAINED_CHILD_CONFIRMED')";
    let response = format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"id":"child","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":"shared-call","type":"function","function":{"name":pa_types::ai::PYTHON_TOOL_NAME,"arguments":json!({"code":child_code}).to_string()}}]},"finish_reason":null}]}),
        json!({"id":"child","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}})
    );
    Mock::given(method("POST"))
        .and(LastUserContains("nested-kernel-child"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(response, "text/event-stream"))
        .with_priority(1)
        .expect(1)
        .mount(&fixture.server)
        .await;
    fixture.reply_with_tool("shared-call", pa_types::ai::PYTHON_TOOL_NAME, json!({"code":parent_code})).await;
    let approve = async {
        fixture.approve_exact("shared-call", parent_code).await;
        let (id, approval, hash) = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if let Some(found) = fixture.sink.events().iter().find_map(|event| match &event.payload {
                    AgentEventPayload::ToolApprovalRequired {
                        tool_call_id, approval_id, params_hash, preview, ..
                    } if preview.params[0].value == child_code => {
                        Some((tool_call_id.clone(), approval_id.clone(), params_hash.clone()))
                    }
                    _ => None,
                }) {
                    break found;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert!(id.starts_with("rlm:") && id.ends_with(":shared-call"));
        assert!(
            !fixture.config.scratch.join("child-proof.txt").exists(),
            "child code must wait for its own exact approval"
        );
        assert!(
            fixture.runtime.resolve_approval(&approval, "shared-call", &hash, Decision::Approve).await.is_err(),
            "a parent call cannot consume the child's approval"
        );
        fixture.runtime.resolve_approval(&approval, &id, &hash, Decision::Approve).await.unwrap();
    };
    tokio::join!(fixture.run(), approve);
    let answer = fixture.db.with(|conn| messages::get(conn, "prime-answer")).unwrap().unwrap();
    assert_eq!(answer.status, MessageStatus::Complete, "{:?}", answer.error);
    assert!(answer.parts.iter().any(|part|matches!(part,MessagePart::ToolCall {tool_call_id,result:Some(result),is_error:false,..} if tool_call_id=="shared-call"&&result.to_string().contains("CONTAINED_CHILD_CONFIRMED"))),"{:?}",answer.parts);
    assert!(answer.parts.iter().any(|part|matches!(part,MessagePart::ToolCall {tool_call_id,result:Some(result),is_error:false,..} if tool_call_id.starts_with("rlm:")&&result.to_string().contains("CHILD_KERNEL_RESULT"))),"{:?}",answer.parts);
    assert_eq!(std::fs::read_to_string(fixture.config.scratch.join("child-proof.txt")).unwrap(), "owned child");
    assert_eq!(answer.usage, Some(Usage { input_tokens: Some(15), output_tokens: Some(6) }));
    assert_eq!(fixture.server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn prime_preflight_failure_keeps_the_actual_error_without_starting_a_kernel() {
    for (name, args, needle) in [
        (pa_types::ai::PYTHON_TOOL_NAME, json!({"code":{}}), "code"),
        (pa_types::ai::PYTHON_TOOL_NAME, json!({"code":42}), "recorded origin"),
        ("unregistered_host_tool", json!({}), "not found"),
    ] {
        let fixture = ChatFixture::new().await;
        fixture.reply_with_tool("invalid-cell", name, args).await;
        fixture.run().await;
        let answer = fixture.db.with(|conn| messages::get(conn, "prime-answer")).unwrap().unwrap();
        assert!(answer.parts.iter().any(|part|matches!(part,MessagePart::ToolCall {tool_call_id,result:Some(result),is_error:true,..} if tool_call_id=="invalid-cell" && result.to_string().contains(needle) && !result.to_string().contains("run ended before"))),"{:?}",answer.parts);
        assert!(!fixture
            .sink
            .events()
            .iter()
            .any(|event| matches!(event.payload, AgentEventPayload::ToolApprovalRequired { .. })));
        let audit = fixture.db.with(|conn| audit::audit_for_run(conn, "prime-run")).unwrap();
        assert!(audit
            .iter()
            .any(|row| row.kind == "prime.tool_preflight_result" && row.subject.as_deref() == Some("invalid-cell")));
    }
}

#[cfg(feature = "prime-runtime-mxc-tests")]
#[tokio::test]
#[ignore = "requires immutable packaged runtime and a real Windows MXC host"]
async fn cancelling_the_parent_drains_a_running_child_kernel_and_its_independent_stdio_descendant() {
    use crate::agent::prime::{qualification_job_for_process, ObservedProcess};
    use wiremock::{matchers::method, Mock, ResponseTemplate};
    let mut fixture = ChatFixture::new().await;
    fixture.config.assets = VerifiedPrimeAssets::verify(
        &PathBuf::from(std::env::var("HELIOS_PRIME_MXC_TEST_ROOT").unwrap()),
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/prime-runtime.lock.json")),
        &CancellationToken::new(),
    )
    .unwrap();
    let child_code="import os, sys, subprocess, time\nfrom pathlib import Path\ndescendant = subprocess.Popen([sys.executable, '-I', '-B', '-c', 'import os,time; os.closerange(0,3); time.sleep(120)'], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)\nPath('cancel-child.tmp').write_text(str(os.getpid()) + ',' + str(descendant.pid))\nos.replace('cancel-child.tmp', 'cancel-child.ready')\nwhile True:\n    time.sleep(0.1)";
    let parent_code="import os\nfrom pathlib import Path\nfrom rlm import spawn, collect\nPath('cancel-parent.pid').write_text(str(os.getpid()))\nchild = await spawn('blocked-child', name='worker')\nawait collect(child, timeout_ms=60000)";
    let response = format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"id":"child","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":"cancel-child","type":"function","function":{"name":pa_types::ai::PYTHON_TOOL_NAME,"arguments":json!({"code":child_code}).to_string()}}]},"finish_reason":null}]}),
        json!({"id":"child","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}})
    );
    Mock::given(method("POST"))
        .and(LastUserContains("blocked-child"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(response, "text/event-stream"))
        .with_priority(1)
        .expect(1)
        .mount(&fixture.server)
        .await;
    fixture.reply_with_tool("cancel-parent", pa_types::ai::PYTHON_TOOL_NAME, json!({"code":parent_code})).await;
    let stop = async {
        fixture.approve_exact("cancel-parent", parent_code).await;
        let (id, approval, hash) = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if let Some(found) = fixture.sink.events().iter().find_map(|event| match &event.payload {
                    AgentEventPayload::ToolApprovalRequired {
                        tool_call_id, approval_id, params_hash, preview, ..
                    } if preview.params[0].value == child_code => {
                        Some((tool_call_id.clone(), approval_id.clone(), params_hash.clone()))
                    }
                    _ => None,
                }) {
                    break found;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        fixture.runtime.resolve_approval(&approval, &id, &hash, Decision::Approve).await.unwrap();
        let ready = fixture.config.scratch.join("cancel-child.ready");
        let pids = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if let Ok(text) = std::fs::read_to_string(&ready) {
                    break text.split(',').map(|part| part.parse::<u32>().unwrap()).collect::<Vec<_>>();
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let parent = ObservedProcess::open(
            std::fs::read_to_string(fixture.config.scratch.join("cancel-parent.pid")).unwrap().parse().unwrap(),
        )
        .unwrap();
        let child = ObservedProcess::open(pids[0]).unwrap();
        let descendant = ObservedProcess::open(pids[1]).unwrap();
        assert!(parent.alive() && child.alive() && descendant.alive());
        let parent_job = qualification_job_for_process(parent.handle()).unwrap();
        let child_job = qualification_job_for_process(child.handle()).unwrap();
        assert!(!parent_job.owns(child.handle()).unwrap());
        assert!(child_job.owns(descendant.handle()).unwrap(), "the descendant must belong to the exact child Job");
        fixture.runtime.cancel_run("prime-run");
        tokio::time::timeout(Duration::from_secs(8), async {
            while fixture.runtime.is_running("conv") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "Cancellation did not settle: parentStopped={}, childStopped={}, descendantStopped={}, events={:?}",
                parent.stopped(),
                child.stopped(),
                descendant.stopped(),
                fixture.sink.events()
            )
        });
        assert!(
            parent.stopped() && child.stopped() && descendant.stopped(),
            "run completion must await every owned process, including children with closed stdio"
        );
        assert!(parent_job.describe().unwrap().contains("active=0"));
        assert!(child_job.describe().unwrap().contains("active=0"));
    };
    tokio::join!(fixture.run(), stop);
    let events = fixture.sink.events();
    assert!(events.iter().any(|event| matches!(event.payload, AgentEventPayload::RunCancelled { .. })), "{events:?}");
    assert!(!events.iter().any(|event| matches!(event.payload, AgentEventPayload::RunCompleted { .. })));
    assert_eq!(fixture.server.received_requests().await.unwrap().len(), 2);
}
#[tokio::test]
async fn prime_native_tool_keeps_the_explicit_call_id_and_private_workspace() {
    use wiremock::{matchers::method, Mock, ResponseTemplate};
    let mut fixture = ChatFixture::new().await;
    let checkout = tempfile::tempdir().unwrap();
    std::fs::write(checkout.path().join("proof.txt"), "private checkout result").unwrap();
    fixture.config.private_checkout = Some(checkout.path().into());
    let response = format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"id":"read","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":"owned-read","type":"function","function":{"name":"read_text_file","arguments":"{\"path\":\"proof.txt\"}"}}]},"finish_reason":null}]}),
        json!({"id":"read","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}})
    );
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(response, "text/event-stream"))
        .with_priority(1)
        .up_to_n_times(1)
        .mount(&fixture.server)
        .await;
    fixture.run().await;
    let answer = fixture.db.with(|conn| messages::get(conn, "prime-answer")).unwrap().unwrap();
    assert_eq!(answer.status, MessageStatus::Complete, "{:?}", answer.error);
    assert!(answer.parts.iter().any(|part|matches!(part,MessagePart::ToolCall {tool_call_id,result:Some(result),is_error:false,..} if tool_call_id=="owned-read" && result.to_string().contains("private checkout result"))),"{:?}",answer.parts);
    let audit = fixture.db.with(|conn| audit::audit_for_run(conn, "prime-run")).unwrap();
    assert!(audit.iter().any(|row| row.kind == "tool.completed" && row.subject.as_deref() == Some("owned-read")));
}

#[cfg(feature = "prime-runtime-mxc-tests")]
#[tokio::test]
#[ignore = "requires immutable packaged runtime and a real Windows MXC host"]
async fn prime_private_call_scope_retirement_keeps_the_kernel_namespace_between_approved_cells() {
    use wiremock::{
        matchers::{body_string_contains, method},
        Mock, ResponseTemplate,
    };
    let mut fixture = ChatFixture::new().await;
    fixture.config.assets = VerifiedPrimeAssets::verify(
        &PathBuf::from(std::env::var("HELIOS_PRIME_MXC_TEST_ROOT").unwrap()),
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/prime-runtime.lock.json")),
        &CancellationToken::new(),
    )
    .unwrap();
    let first = "persistent_value = 41";
    let second = "print(persistent_value + 1)";
    fixture.reply_with_tool("persist-first-0123", pa_types::ai::PYTHON_TOOL_NAME, json!({"code":first})).await;
    let response = format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"id":"second","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":"persist-second-0123","type":"function","function":{"name":pa_types::ai::PYTHON_TOOL_NAME,"arguments":json!({"code":second}).to_string()}}]},"finish_reason":null}]}),
        json!({"id":"second","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}})
    );
    Mock::given(method("POST"))
        .and(body_string_contains("persist-first-0123"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(response, "text/event-stream"))
        .with_priority(1)
        .up_to_n_times(1)
        .expect(1)
        .mount(&fixture.server)
        .await;
    let approve = async {
        fixture.approve_exact("persist-first-0123", first).await;
        fixture.approve_exact("persist-second-0123", second).await;
    };
    tokio::join!(fixture.run(), approve);
    let answer = fixture.db.with(|conn| messages::get(conn, "prime-answer")).unwrap().unwrap();
    assert_eq!(answer.status, MessageStatus::Complete, "{:?}", answer.error);
    assert!(answer.parts.iter().any(|part|matches!(part,MessagePart::ToolCall {tool_call_id,result:Some(result),is_error:false,..} if tool_call_id=="persist-second-0123"&&result["details"]["stdout"]=="42\n")),"{:?}",answer.parts);
    assert_eq!(fixture.server.received_requests().await.unwrap().len(), 3);
}
#[tokio::test]
async fn prime_completes_a_run_with_delegation_turned_off_and_applies_tuned_limits() {
    let fixture = ChatFixture::with_config(RuntimeConfig {
        subagents: false,
        guard: GuardConfig::disabled(),
        ..Default::default()
    })
    .await;
    // Settings tune a copy of the base limits when the run starts.
    fixture.runtime.set_run_tuning(Arc::new(|config| config.max_steps = 4));
    fixture.run().await;
    let answer = fixture.db.with(|conn| messages::get(conn, "prime-answer")).unwrap().unwrap();
    assert_eq!(answer.status, MessageStatus::Complete, "{:?}", answer.error);
    let events = fixture.sink.events();
    assert!(events.iter().any(|event| matches!(&event.payload, AgentEventPayload::RuntimeUpdated { runtime } if runtime.phase == RuntimePhase::Completed)));
    assert!(!events.iter().any(
        |event| matches!(&event.payload, AgentEventPayload::RuntimeUpdated { runtime } if !runtime.subagents.is_empty())
    ));
}

#[tokio::test]
async fn prime_exhausted_step_budget_does_not_report_a_completed_runtime() {
    let fixture =
        ChatFixture::with_config(RuntimeConfig { max_steps: 1, guard: GuardConfig::disabled(), ..Default::default() })
            .await;
    fixture.reply_with_tool("last-step", "unregistered-tool", json!({})).await;
    fixture.run().await;
    let answer = fixture.db.with(|conn| messages::get(conn, "prime-answer")).unwrap().unwrap();
    assert_eq!(answer.status, MessageStatus::Incomplete);
    let events = fixture.sink.events();
    assert!(events.iter().any(|event| matches!(&event.payload, AgentEventPayload::RuntimeUpdated { runtime } if runtime.phase == RuntimePhase::Incomplete)));
    assert!(!events.iter().any(|event| matches!(&event.payload, AgentEventPayload::RuntimeUpdated { runtime } if runtime.phase == RuntimePhase::Completed)));
    assert_eq!(fixture.server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn deleted_prime_conversation_removes_its_checkpoints_and_startup_keeps_ready_state() {
    let fixture = ChatFixture::new().await;
    fixture.run().await;
    let root = fixture._profile.path().join("prime-checkpoints");
    let before = std::fs::read_dir(&root).unwrap().count();
    assert_eq!(before, 1);
    let pending = root.join(format!("{}.pending", uuid::Uuid::new_v4()));
    std::fs::write(&pending, "abandoned startup").unwrap();
    fixture
        .db
        .with(|conn| {
            assert_eq!(
                crate::agent::prime::checkpoint_lifecycle::collect_at_startup(conn, fixture._profile.path()).unwrap(),
                1
            );
            Ok(())
        })
        .unwrap();
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1, "saved ready checkpoint must survive orphan collection");
    fixture.runtime.delete_conversation("conv").await.unwrap();
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
    assert!(fixture.db.with(|conn| conversations::get(conn, "conv")).is_err());
}

#[tokio::test]
async fn full_prime_session_uses_native_dispatcher_provider_events_usage_and_final_save() {
    let fixture = ChatFixture::new().await;
    fixture.run().await;
    let events = fixture.sink.events();
    assert!(events.iter().any(|event| matches!(&event.payload, AgentEventPayload::RuntimeUpdated { runtime } if runtime.phase == RuntimePhase::Completed && runtime.profile_id == "personal")));
    assert!(events.iter().any(|event| matches!(&event.payload,AgentEventPayload::RunCompleted {parts,..} if parts.iter().any(|part| matches!(part,MessagePart::Text {text} if text=="Prime answer")))),"{events:?}");
    for (seq, event) in events.iter().enumerate() {
        assert_eq!(event.seq, seq as u32);
        assert_eq!(event.run_id, "prime-run");
        assert_eq!(event.conversation_id, "conv");
    }
    let answer = fixture.db.with(|c| messages::get(c, "prime-answer")).unwrap().unwrap();
    assert_eq!(answer.status, MessageStatus::Complete);
    assert_eq!(answer.usage, Some(Usage { input_tokens: Some(5), output_tokens: Some(2) }));
    let ready = fixture
        .db
        .with(|c| {
            Ok(c.query_row(
                "SELECT count(*) FROM prime_runtime_sessions WHERE run_id='prime-run' AND state='ready'",
                [],
                |row| row.get::<_, i64>(0),
            )?)
        })
        .unwrap();
    assert_eq!(ready, 1, "only a successfully saved answer may own reusable runtime state");
    let accounting = fixture.db.with(|c| audit::audit_for_run(c, "prime-run")).unwrap();
    assert_eq!(accounting.iter().filter(|row| row.kind == "prime.provider_attempt").count(), 1);
    let requests = fixture.server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1, "no background refinement or auxiliary model request is permitted");
    assert_eq!(requests[0].headers.get("authorization").unwrap(), "Bearer owned-chat-key");
    let body: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert!(body["messages"][0]["content"].to_string().contains("# prime-agent harness"));
    assert!(body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool["function"]["name"] == pa_types::ai::PYTHON_TOOL_NAME));
}

#[cfg(feature = "prime-runtime-mxc-tests")]
#[tokio::test]
#[ignore = "requires immutable packaged runtime and a real Windows MXC host"]
async fn prime_full_driver_executes_only_after_exact_approval_under_real_mxc() {
    use wiremock::{
        matchers::{method, path},
        Mock, ResponseTemplate,
    };
    let mut fixture = ChatFixture::new().await;
    let root = PathBuf::from(std::env::var("HELIOS_PRIME_MXC_TEST_ROOT").unwrap());
    fixture.config.assets = VerifiedPrimeAssets::verify(
        &root,
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/prime-runtime.lock.json")),
        &CancellationToken::new(),
    )
    .unwrap();
    let parent = fixture.seed_history(10, 200);
    let code = "value = 40\nprint(value + 2)\nopen('prime-driver-proof.txt', 'a').write(str(value + 2))\nclass InspectionTrap:\n    def __repr__(self):\n        open('unapproved-inspection.txt', 'w').write('must not run')\n        return 'trap'\ninspection_trap = InspectionTrap()\nprint('x' * 15000)";
    let response = format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"id":"tool","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":"reviewed-python","type":"function","function":{"name":pa_types::ai::PYTHON_TOOL_NAME,"arguments":json!({"code":code}).to_string()}}]},"finish_reason":null}]}),
        json!({"id":"tool","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}})
    );
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(response, "text/event-stream"))
        .up_to_n_times(1)
        .with_priority(1)
        .expect(1)
        .mount(&fixture.server)
        .await;
    let approve = async {
        let (id, hash, preview) = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let approval = fixture.sink.events().into_iter().find_map(|event| match event.payload {
                    AgentEventPayload::ToolApprovalRequired { approval_id, params_hash, preview, .. } => {
                        Some((approval_id, params_hash, preview))
                    }
                    _ => None,
                });
                if let Some(approval) = approval {
                    break approval;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("Prime must request approval before running its cell: {:?}", fixture.sink.events()));
        assert_eq!(preview.params[0].value, code);
        assert!(!fixture.config.scratch.join("prime-driver-proof.txt").exists());
        fixture.runtime.resolve_approval(&id, "reviewed-python", &hash, Decision::Approve).await.unwrap();
    };
    tokio::join!(fixture.run_ids("prime-run", "prime-user", "prime-answer", parent.as_deref()), approve);
    let events = fixture.sink.events();
    assert!(events.iter().any(|event| matches!(&event.payload, AgentEventPayload::RunCompleted { .. })), "{events:?}");
    assert_eq!(std::fs::read_to_string(fixture.config.scratch.join("prime-driver-proof.txt")).unwrap(), "42");
    let answer = fixture.db.with(|c| messages::get(c, "prime-answer")).unwrap().unwrap();
    assert!(answer.parts.iter().any(|part|matches!(part,MessagePart::ToolCall {tool_call_id,result:Some(result),is_error:false,..} if tool_call_id=="reviewed-python" && result.to_string().contains("42"))),"{:?}",answer.parts);
    assert!(
        !fixture.config.scratch.join("unapproved-inspection.txt").exists(),
        "compaction cannot execute an unapproved namespace probe"
    );
    let audit = fixture.db.with(|conn| audit::audit_for_run(conn, "prime-run")).unwrap();
    let purposes = audit
        .iter()
        .filter(|row| row.kind == "prime.provider_attempt")
        .map(|row| row.detail["purpose"].as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    assert_eq!(purposes.first().unwrap(), "Main");
    assert_eq!(purposes.last().unwrap(), "Main");
    assert!(
        purposes.len() >= 3 && purposes[1..purposes.len() - 1].iter().all(|purpose| purpose == "Compaction"),
        "compaction must settle the tool before continuing its native model loop: {purposes:?}"
    );
    assert_eq!(fixture.server.received_requests().await.unwrap().len(), purposes.len());
    assert_eq!(
        answer.usage,
        Some(Usage { input_tokens: Some(5 * purposes.len() as u32), output_tokens: Some(2 * purposes.len() as u32) })
    );
    fixture.config.branch_id = "fork".into();
    fixture.run_ids("fork-run", "fork-user", "fork-answer", Some("prime-answer")).await;
    assert_eq!(
        std::fs::read_to_string(fixture.config.scratch.join("prime-driver-proof.txt")).unwrap(),
        "42",
        "branch reconstruction must never replay the prior tool effect"
    );
}

#[cfg(feature = "prime-runtime-mxc-tests")]
#[tokio::test]
#[ignore = "requires immutable packaged runtime and a real Windows MXC host"]
async fn prime_full_accept_uses_saved_profile_policy_and_runs_only_inside_mxc() {
    let mut fixture = ChatFixture::new().await;
    fixture.config.assets = VerifiedPrimeAssets::verify(
        &PathBuf::from(std::env::var("HELIOS_PRIME_MXC_TEST_ROOT").unwrap()),
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/prime-runtime.lock.json")),
        &CancellationToken::new(),
    )
    .unwrap();
    fixture
        .db
        .with(|conn| {
            conn.execute("UPDATE agent_profiles SET approval_mode='full-accept',revision=2 WHERE id='personal'", [])?;
            Ok(())
        })
        .unwrap();
    // Deliberately stale supplied metadata: admission must resolve the saved owner/revision.
    fixture.config.profile_id = "coding".into();
    fixture.config.grants_revision = 999;
    fixture
        .reply_with_tool(
            "automatic-python",
            pa_types::ai::PYTHON_TOOL_NAME,
            json!({"code":"open('automatic-private-proof.txt', 'w').write('contained')\nprint('contained')"}),
        )
        .await;
    tokio::time::timeout(Duration::from_secs(45), fixture.run()).await.unwrap();
    let events = fixture.sink.events();
    assert!(events.iter().any(|event| matches!(&event.payload, AgentEventPayload::RunCompleted { .. })), "{events:?}");
    assert!(!events.iter().any(|event| matches!(&event.payload, AgentEventPayload::ToolApprovalRequired { .. })));
    assert_eq!(
        std::fs::read_to_string(fixture.config.scratch.join("automatic-private-proof.txt")).unwrap(),
        "contained"
    );
    let audit = fixture.db.with(|conn| audit::audit_for_run(conn, "prime-run")).unwrap();
    let accepted = audit.iter().find(|row| row.kind == "approval.acceptedByPolicy").unwrap();
    assert_eq!(accepted.detail["scope"]["profileId"], "personal");
    assert_eq!(accepted.detail["scope"]["profileRevision"], 2);
    assert_eq!(accepted.detail["mode"], "full-accept");
    assert!(events.iter().any(
        |event| matches!(&event.payload,AgentEventPayload::RuntimeUpdated {runtime} if runtime.profile_id=="personal")
    ));
}

#[tokio::test]
async fn prime_full_accept_native_file_adapter_keeps_writes_inside_the_private_checkout() {
    let mut fixture = ChatFixture::new().await;
    let checkout = tempfile::tempdir().unwrap();
    fixture.config.private_checkout = Some(checkout.path().into());
    fixture
        .db
        .with(|conn| {
            conn.execute("UPDATE agent_profiles SET approval_mode='full-accept',revision=2 WHERE id='personal'", [])?;
            Ok(())
        })
        .unwrap();
    fixture
        .reply_with_tool(
            "automatic-file",
            "write_text_file",
            json!({"path":"owned.txt","content":"Private file change"}),
        )
        .await;
    fixture.run().await;
    assert_eq!(std::fs::read_to_string(checkout.path().join("owned.txt")).unwrap(), "Private file change");
    assert!(!fixture.config.scratch.join("owned.txt").exists());
    let events = fixture.sink.events();
    assert!(events.iter().any(|event| matches!(&event.payload, AgentEventPayload::RunCompleted { .. })), "{events:?}");
    assert!(!events.iter().any(|event| matches!(&event.payload, AgentEventPayload::ToolApprovalRequired { .. })));
    let audit = fixture.db.with(|conn| audit::audit_for_run(conn, "prime-run")).unwrap();
    assert!(audit.iter().any(|row| row.kind == "approval.acceptedByPolicy"));
}

#[test]
fn unknown_attempt_usage_cannot_be_reported_as_a_known_total_later() {
    let mut totals = PrimeUsageTotals::default();
    assert_eq!(totals.add(Some(5), Some(2)), Usage { input_tokens: Some(5), output_tokens: Some(2) });
    assert_eq!(totals.add(None, Some(3)), Usage { input_tokens: None, output_tokens: Some(5) });
    assert_eq!(totals.add(Some(8), None), Usage::default());
    assert_eq!(totals.add(Some(1), Some(1)), Usage::default());
}

#[cfg(feature = "prime-runtime-mxc-tests")]
#[tokio::test]
#[ignore = "requires immutable packaged runtime and a real Windows MXC host"]
async fn prime_explicit_end_turn_needs_no_follow_up_model_or_unscoped_host_operation() {
    use wiremock::{matchers::method, Mock, ResponseTemplate};
    let mut fixture = ChatFixture::new().await;
    fixture.config.assets = VerifiedPrimeAssets::verify(
        &PathBuf::from(std::env::var("HELIOS_PRIME_MXC_TEST_ROOT").unwrap()),
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/prime-runtime.lock.json")),
        &CancellationToken::new(),
    )
    .unwrap();
    let code = "from rlm import end_turn\nprint('finished under the original execution')\nawait end_turn()";
    let response = format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"id":"end","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":"end-python","type":"function","function":{"name":pa_types::ai::PYTHON_TOOL_NAME,"arguments":json!({"code":code}).to_string()}}]},"finish_reason":null}]}),
        json!({"id":"end","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}})
    );
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(response, "text/event-stream"))
        .with_priority(1)
        .up_to_n_times(1)
        .expect(1)
        .mount(&fixture.server)
        .await;
    let approve = async {
        let (id, hash) = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Some(pair) = fixture.sink.events().iter().find_map(|event| match &event.payload {
                    AgentEventPayload::ToolApprovalRequired { approval_id, params_hash, .. } => {
                        Some((approval_id.clone(), params_hash.clone()))
                    }
                    _ => None,
                }) {
                    break pair;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        fixture.runtime.resolve_approval(&id, "end-python", &hash, Decision::Approve).await.unwrap();
    };
    tokio::join!(fixture.run(), approve);
    let answer = fixture.db.with(|conn| messages::get(conn, "prime-answer")).unwrap().unwrap();
    assert_eq!(answer.status, MessageStatus::Complete, "{:?}", answer.error);
    assert!(answer.parts.iter().any(|part|matches!(part,MessagePart::ToolCall {tool_call_id,result:Some(result),is_error:false,..} if tool_call_id=="end-python" && result["terminate"]==true)),"{:?}",answer.parts);
    assert_eq!(
        fixture.server.received_requests().await.unwrap().len(),
        1,
        "explicit end_turn must stop the native loop"
    );
}
#[tokio::test]
async fn prime_final_save_failure_uses_existing_unsaved_answer_recovery() {
    let fixture = ChatFixture::new().await;
    fixture.db.with(|c| {c.execute_batch("CREATE TRIGGER fail_prime_final BEFORE UPDATE ON messages WHEN NEW.id='prime-answer' AND NEW.status='complete' BEGIN SELECT RAISE(ABORT,'injected final save failure'); END;")?;Ok(())}).unwrap();
    fixture.run().await;
    let events = fixture.sink.events();
    assert!(events.iter().any(|event| matches!(&event.payload, AgentEventPayload::RuntimeUpdated { runtime } if runtime.phase == RuntimePhase::Unsaved)));
    assert!(!events.iter().any(|event| matches!(&event.payload, AgentEventPayload::RuntimeUpdated { runtime } if runtime.phase == RuntimePhase::Completed)));
    assert!(events.iter().any(|event|matches!(&event.payload,AgentEventPayload::RunUnsaved {parts,..} if parts.iter().any(|part|matches!(part,MessagePart::Text {text} if text=="Prime answer")))),"{events:?}");
    assert!(!events.iter().any(|event| matches!(event.payload, AgentEventPayload::RunCompleted { .. })));
    assert!(fixture.runtime.inner.pending.lock().unwrap().contains_key("prime-run"));
    let state = fixture
        .db
        .with(|conn| {
            Ok(conn.query_row("SELECT state FROM prime_runtime_sessions WHERE run_id='prime-run'", [], |row| {
                row.get::<_, String>(0)
            })?)
        })
        .unwrap();
    assert_eq!(state, "invalid", "retry-save must never make an unsaved runtime state reusable");
}

#[tokio::test]
async fn prime_fresh_run_restores_only_the_matching_saved_context() {
    let fixture = ChatFixture::new().await;
    fixture.run().await;
    fixture.run_ids("prime-run-2", "prime-user-2", "prime-answer-2", Some("prime-answer")).await;
    let answer = fixture.db.with(|conn| messages::get(conn, "prime-answer-2")).unwrap().unwrap();
    assert_eq!(answer.status, MessageStatus::Complete, "{:?}", answer.error);
    let audit = fixture.db.with(|conn| audit::audit_for_run(conn, "prime-run-2")).unwrap();
    assert!(audit
        .iter()
        .any(|row| row.kind == "prime.checkpoint_restored" && row.detail["sourceRunId"] == "prime-run"));
    let ids = fixture
        .db
        .with(|conn| {
            Ok(conn.query_row(
                "SELECT count(DISTINCT prime_session_id) FROM prime_runtime_sessions WHERE state='ready'",
                [],
                |row| row.get::<_, i64>(0),
            )?)
        })
        .unwrap();
    assert_eq!(ids, 2, "a restored model context never borrows the previous run's execution lease");

    let other_route = ChatFixture::new().await;
    fixture
        .db
        .with(|conn| kv::set(conn, "providerEndpoints", &json!({"openai":format!("{}/v1",other_route.server.uri())})))
        .unwrap();
    fixture.run_ids("prime-run-3", "prime-user-3", "prime-answer-3", Some("prime-answer-2")).await;
    let requests = other_route.server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert!(
        String::from_utf8_lossy(&requests[0].body).contains("Prime answer"),
        "canonical history survives route changes"
    );
    let audit = fixture.db.with(|conn| audit::audit_for_run(conn, "prime-run-3")).unwrap();
    assert!(
        !audit.iter().any(|row| row.kind == "prime.checkpoint_restored"),
        "opaque state belongs to the original endpoint"
    );

    fixture
        .db
        .with(|conn| kv::set(conn, "providerCredentialEpochs", &json!({"openai":uuid::Uuid::new_v4().to_string()})))
        .unwrap();
    fixture.run_ids("prime-run-4", "prime-user-4", "prime-answer-4", Some("prime-answer-3")).await;
    let audit = fixture.db.with(|conn| audit::audit_for_run(conn, "prime-run-4")).unwrap();
    assert!(
        !audit.iter().any(|row| row.kind == "prime.checkpoint_restored"),
        "credential replacement invalidates old account context"
    );
}

#[tokio::test]
async fn prime_compaction_uses_the_host_byte_budget_and_accounts_the_summary_call() {
    let fixture = ChatFixture::new().await;
    let parent = fixture
        .db
        .with(|conn| {
            let tx = conn.transaction()?;
            let mut parent = None;
            for index in 0..140 {
                for (role, suffix, text) in [
                    (MessageRole::User, "u", format!("Saved note {index}: {}", "a".repeat(400))),
                    (MessageRole::Assistant, "a", format!("Earlier answer {index}")),
                ] {
                    let id = format!("history-{index}-{suffix}");
                    messages::upsert(
                        &tx,
                        &StoredMessage {
                            id: id.clone(),
                            conversation_id: "conv".into(),
                            parent_id: parent,
                            role,
                            parts: vec![MessagePart::Text { text }],
                            status: MessageStatus::Complete,
                            stop_reason: None,
                            provider: None,
                            model: None,
                            usage: None,
                            error: None,
                            created_at: index,
                        },
                    )?;
                    parent = Some(id);
                }
            }
            tx.commit()?;
            Ok(parent)
        })
        .unwrap();
    fixture.run_ids("prime-run", "prime-user", "prime-answer", parent.as_deref()).await;
    let answer = fixture.db.with(|conn| messages::get(conn, "prime-answer")).unwrap().unwrap();
    assert_eq!(answer.status, MessageStatus::Complete, "{:?}", answer.error);
    let audit = fixture.db.with(|conn| audit::audit_for_run(conn, "prime-run")).unwrap();
    assert!(
        audit.iter().any(|row| row.kind == "prime.provider_attempt" && row.detail["purpose"] == "Compaction"),
        "the actual session must compact through its owned provider"
    );
    assert_eq!(answer.usage, Some(Usage { input_tokens: Some(10), output_tokens: Some(4) }));
    assert_eq!(fixture.server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn prime_checkpoint_failure_is_visible_without_marking_a_saved_answer_unsaved() {
    let fixture = ChatFixture::new().await;
    fixture.db.with(|conn|{conn.execute_batch("CREATE TRIGGER fail_prime_checkpoint BEFORE UPDATE ON prime_runtime_sessions WHEN NEW.state='ready' BEGIN SELECT RAISE(ABORT,'injected checkpoint save failure'); END;")?;Ok(())}).unwrap();
    fixture.run().await;
    let events = fixture.sink.events();
    assert!(events.iter().any(|event| matches!(event.payload, AgentEventPayload::RunCompleted { .. })), "{events:?}");
    assert!(events.iter().any(|event|matches!(&event.payload,AgentEventPayload::ContextUpdated {runtime_notice:Some(notice),..} if notice.contains("Your answer is saved") && notice.contains("Session state could not be saved"))));
    assert!(!events.iter().any(|event| matches!(event.payload, AgentEventPayload::RunUnsaved { .. })));
    let state = fixture
        .db
        .with(|conn| {
            Ok(conn.query_row("SELECT state FROM prime_runtime_sessions WHERE run_id='prime-run'", [], |row| {
                row.get::<_, String>(0)
            })?)
        })
        .unwrap();
    assert_eq!(state, "invalid");
}

#[tokio::test]
async fn prime_tampered_checkpoint_is_invalidated_before_fresh_history_continuation() {
    let fixture = ChatFixture::new().await;
    fixture.run().await;
    let id = fixture
        .db
        .with(|conn| {
            Ok(conn.query_row(
                "SELECT snapshot_id FROM prime_runtime_sessions WHERE run_id='prime-run'",
                [],
                |row| row.get::<_, String>(0),
            )?)
        })
        .unwrap();
    std::fs::write(fixture._profile.path().join("prime-checkpoints").join(format!("{id}.json")), b"tampered").unwrap();
    fixture.run_ids("prime-run-2", "prime-user-2", "prime-answer-2", Some("prime-answer")).await;
    let answer = fixture.db.with(|conn| messages::get(conn, "prime-answer-2")).unwrap().unwrap();
    assert_eq!(answer.status, MessageStatus::Complete);
    let state = fixture
        .db
        .with(|conn| {
            Ok(conn.query_row("SELECT state FROM prime_runtime_sessions WHERE run_id='prime-run'", [], |row| {
                row.get::<_, String>(0)
            })?)
        })
        .unwrap();
    assert_eq!(state, "invalid");
    let audit = fixture.db.with(|conn| audit::audit_for_run(conn, "prime-run-2")).unwrap();
    assert!(!audit.iter().any(|row| row.kind == "prime.checkpoint_restored"));
    assert!(fixture.sink.events().iter().any(|event|matches!(&event.payload,AgentEventPayload::ContextUpdated {runtime_notice:Some(notice),..} if notice.contains("could not be restored"))));
}
async fn pending(shared: &Arc<RunShared>) -> (String, String) {
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let row = shared
                .db
                .with(|c| {
                    use rusqlite::OptionalExtension;
                    Ok(c.query_row("SELECT id,params_hash FROM approvals WHERE state='pending'", [], |r| {
                        Ok((r.get(0)?, r.get(1)?))
                    })
                    .optional()?)
                })
                .unwrap();
            if let Some(row) = row {
                return row;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn narrow_cancellation_retires_approval_without_running_body_or_cancelling_parent() {
    let (_assets, _scratch, context, authority) = crate::agent::prime::host_tests::owner(
        crate::agent::prime::host::ExecutionBudget::new("budget".into(), 8),
        false,
    );
    let shared = super::super::broker_tests::shared();
    let state = python_state::PythonStateSession::new(context, shared.clone(), None, 8192);
    let broker = PythonBroker { shared: shared.clone(), authority, execution_allowed: true, namespace: None, state };
    let narrow = CancellationToken::new();
    let effects = Arc::new(AtomicUsize::new(0));
    let counter = effects.clone();
    let result = broker.execute(
        "cancelled-python".into(),
        json!({"code":"print(1)"}),
        Some(narrow.clone()),
        Box::new(move |_, _| {
            Box::pin(async move {
                counter.fetch_add(1, Ordering::SeqCst);
                Ok(ToolExecutionResult::text("never"))
            })
        }),
    );
    pending(&shared).await;
    narrow.cancel();
    assert!(tokio::time::timeout(Duration::from_secs(1), result)
        .await
        .expect("tool cancellation must retire its approval")
        .is_err());
    assert_eq!(effects.load(Ordering::SeqCst), 0);
    assert!(!shared.token.is_cancelled());
}

#[tokio::test]
async fn dropping_python_future_revokes_its_action_even_if_the_supplied_signal_stays_live() {
    for signal in [None, Some(CancellationToken::new())] {
        let (_assets, _scratch, context, authority) = crate::agent::prime::host_tests::owner(
            crate::agent::prime::host::ExecutionBudget::new("budget".into(), 8),
            false,
        );
        let shared = super::super::broker_tests::shared();
        let state = python_state::PythonStateSession::new(context, shared.clone(), None, 8192);
        let broker =
            PythonBroker { shared: shared.clone(), authority, execution_allowed: true, namespace: None, state };
        let effects = Arc::new(AtomicUsize::new(0));
        let counter = effects.clone();
        let result = broker.execute(
            "dropped-call".into(),
            json!({"code":"must_not_run()"}),
            signal.clone(),
            Box::new(move |_, _| {
                Box::pin(async move {
                    counter.fetch_add(1, Ordering::SeqCst);
                    Ok(ToolExecutionResult::text("must not run"))
                })
            }),
        );
        let (approval, hash) = pending(&shared).await;
        drop(result);
        let _ = shared.inner.approvals.resolve(&approval, "dropped-call", &hash, Decision::Approve);
        tokio::time::timeout(Duration::from_secs(1), shared.drain_native_work()).await.unwrap();
        assert_eq!(effects.load(Ordering::SeqCst), 0, "a dropped request must never acquire execution authority later");
        assert!(!shared.token.is_cancelled());
        assert!(signal.as_ref().is_none_or(|signal| !signal.is_cancelled()), "never cancel the caller's source token");
    }
}

#[tokio::test]
async fn dropping_inflight_python_passes_the_private_cancellation_into_its_actual_body() {
    let (_assets, _scratch, context, authority) = crate::agent::prime::host_tests::owner(
        crate::agent::prime::host::ExecutionBudget::new("budget".into(), 8),
        false,
    );
    let shared = super::super::broker_tests::shared();
    let state = python_state::PythonStateSession::new(context.clone(), shared.clone(), None, 8192);
    let broker = PythonBroker { shared: shared.clone(), authority, execution_allowed: true, namespace: None, state };
    let caller = CancellationToken::new();
    let (started, received) = tokio::sync::oneshot::channel();
    let result = broker.execute(
        "inflight".into(),
        json!({"code":"wait_for_cancellation()"}),
        Some(caller.clone()),
        Box::new(move |_, cancel| {
            Box::pin(async move {
                started.send(()).unwrap();
                cancel.cancelled().await;
                Ok(ToolExecutionResult {
                    is_error: true,
                    ..ToolExecutionResult::text("stopped by the private call scope")
                })
            })
        }),
    );
    let (approval, hash) = pending(&shared).await;
    shared.inner.approvals.resolve(&approval, "inflight", &hash, Decision::Approve).unwrap();
    tokio::time::timeout(Duration::from_secs(1), received).await.unwrap().unwrap();
    drop(result);
    tokio::time::timeout(Duration::from_secs(1), shared.drain_native_work())
        .await
        .expect("the running body must observe its own future being dropped");
    assert!(!caller.is_cancelled() && !shared.token.is_cancelled() && !context.cancel().is_cancelled());
    assert!(shared.parts().iter().any(|part|matches!(part,MessagePart::ToolCall {tool_call_id,result:Some(result),is_error:true,..} if tool_call_id=="inflight"&&result.to_string().contains("private call scope"))));
}

#[tokio::test]
async fn approval_records_actual_partial_failure_and_rejects_replay() {
    let (_assets, _scratch, context, authority) = crate::agent::prime::host_tests::owner(
        crate::agent::prime::host::ExecutionBudget::new("budget".into(), 8),
        false,
    );
    let shared = super::super::broker_tests::shared();
    let state = python_state::PythonStateSession::new(context, shared.clone(), None, 8192);
    let broker = PythonBroker { shared: shared.clone(), authority, execution_allowed: true, namespace: None, state };
    let effects = Arc::new(AtomicUsize::new(0));
    let counter = effects.clone();
    let params = json!({"code":"print('partial'); fail()"});
    let actual = broker.execute(
        "exact-python".into(),
        params.clone(),
        None,
        Box::new(move |receipt, _| {
            Box::pin(async move {
                receipt.validate(&pa_core::kernel::protocol::Request::Execute {
                    code: "print('partial'); fail()".into(),
                })?;
                counter.fetch_add(1, Ordering::SeqCst);
                Ok(ToolExecutionResult { is_error: true, ..ToolExecutionResult::text("partial output before failure") })
            })
        }),
    );
    let (id, hash) = pending(&shared).await;
    assert_eq!(effects.load(Ordering::SeqCst), 0);
    // The hash now also binds the host-selected state operations. It must never
    // collapse back to a code-only approval.
    assert_ne!(hash, crate::agent::tools::hash_params(&params));
    shared
        .inner
        .approvals
        .resolve_after::<AppError>(&id, "exact-python", &hash, Decision::Approve, |_| Ok(()))
        .unwrap();
    let output = actual.await.unwrap();
    assert!(output.is_error);
    assert_eq!(output.content[0].as_text(), Some("partial output before failure"));
    assert!(shared.parts().iter().any(|p| matches!(p,MessagePart::ToolCall { is_error:true,result:Some(value),.. } if value["content"][0]["text"] == "partial output before failure")));
    assert!(broker
        .execute("exact-python".into(), params, None, Box::new(|_, _| Box::pin(async { panic!("replayed body") })))
        .await
        .is_err());
    assert_eq!(effects.load(Ordering::SeqCst), 1);
}
#[test]
fn approval_contains_exact_code_and_hash_cannot_hide_timeout_or_unknown_fields() {
    let code = "print('first')\n".repeat(400);
    let args = json!({"code":code,"timeout":17});
    let prepared = prepare_python(&args).unwrap();
    let Gate::RequireApproval(preview) = prepared.gate else { panic!("execution requires review") };
    assert_eq!(preview.params[0].value, code);
    assert_eq!(prepared.params, args);
    for bad in [
        json!({"code":"x()","timeout":61}),
        json!({"code":"x()","timeout":1.5}),
        json!({"code":"x()","permissions":"all"}),
        json!({"code":"\0".repeat(50_000)}),
    ] {
        assert!(prepare_python(&bad).is_err());
    }
}
