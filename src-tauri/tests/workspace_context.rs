use helios_ai_lib::storage::{conversations, Db};

#[test]
fn temporary_storage_is_not_in_durable_database_or_backup() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("companion.db")).unwrap();
    let id = db.create_temporary("main", None, None).unwrap().id;
    let ephemeral = db.for_conversation(&id).unwrap();
    ephemeral.with(|c| {
        c.execute("INSERT INTO messages(id,conversation_id,role,content_json,search_text,created_at) VALUES('secret',?1,'user','[]','temporary-secret',1)", [&id])?;
        Ok(())
    }).unwrap();
    db.with(|c| {
        assert!(conversations::get(c, &id).is_err());
        helios_ai_lib::storage::recovery::backup_to(c, &dir.path().join("copy.sqlite"))?;
        Ok(())
    })
    .unwrap();
    let backup = Db::open(&dir.path().join("copy.sqlite")).unwrap();
    backup
        .with(|c| {
            assert_eq!(c.query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0))?, 0);
            Ok(())
        })
        .unwrap();
    let root = db.profile_for(&id, dir.path()).unwrap();
    assert!(!root.starts_with(dir.path()));
    db.discard_temporary(&id).unwrap();
    assert!(!root.exists());
    assert!(db.for_conversation(&id).is_err());
}

#[test]
fn project_retrieval_and_approved_memory_are_scoped_and_immediately_invalidated() {
    use helios_ai_lib::storage::context::*;
    let db = Db::open_in_memory().unwrap();
    db.with(|c| {
        conversations::create(c, "a", None, None, None)?;
        conversations::create(c, "b", None, None, None)?;
        let project = save_project(c, None, "Alpha", "Project policy")?;
        set_config(c, "a", ChatConfig { project_id: Some(project.id.clone()), ..Default::default() })?;
        let memory = propose_memory(c, "a", "project", "Remember the cobalt protocol", None)?;
        assert!(assemble(c, "a", "cobalt")?.memory_ids.is_empty());
        review_memory(c, &memory.id, "approved", None, 1)?;
        assert_eq!(assemble(c, "a", "cobalt")?.memory_ids, vec![memory.id.clone()]);
        assert!(assemble(c, "b", "cobalt")?.memory_ids.is_empty());
        review_memory(c, &memory.id, "edited", Some("Use azure instead"), 2)?;
        assert!(assemble(c, "a", "azure")?.memory_ids.is_empty());
        review_memory(c, &memory.id, "approved", None, 3)?;
        assert!(assemble(c, "a", "azure")?.instructions.contains("azure"));
        review_memory(c, &memory.id, "deleted", None, 4)?;
        assert!(assemble(c, "a", "azure")?.memory_ids.is_empty());
        assert!(assemble(c, "a", "cobalt OR * NOT \"")?.citations.is_empty());
        Ok(())
    })
    .unwrap();
}

#[test]
fn stale_memory_review_cannot_approve_or_replace_another_windows_edit() {
    use helios_ai_lib::storage::context::*;
    let db = Db::open_in_memory().unwrap();
    db.with(|c| {
        conversations::create(c, "review", None, None, None)?;
        let original = propose_memory(c, "review", "chat", "Stored A", None)?;
        review_memory(c, &original.id, "edited", Some("Other window B"), original.revision)?;
        for (status, body) in
            [("approved", None), ("edited", Some("Stale replacement")), ("rejected", None), ("deleted", None)]
        {
            let error = review_memory(c, &original.id, status, body, original.revision)
                .expect_err("stale review must not mutate the new revision");
            assert!(error.to_string().contains("changed"));
        }
        let updated = state(c, "review")?.memories.remove(0);
        assert_eq!(updated.body, "Other window B");
        assert_eq!(updated.status, "edited");
        assert!(assemble(c, "review", "B")?.memory_ids.is_empty());
        review_memory(c, &updated.id, "approved", None, updated.revision)?;
        assert!(assemble(c, "review", "B")?.instructions.contains("Other window B"));
        let approved = state(c, "review")?.memories.remove(0);
        review_memory(c, &approved.id, "rejected", None, approved.revision)?;
        assert!(assemble(c, "review", "B")?.memory_ids.is_empty());
        let rejected = state(c, "review")?.memories.remove(0);
        assert_eq!(rejected.status, "rejected");
        assert_eq!(rejected.body, "Other window B");
        review_memory(c, &rejected.id, "approved", None, rejected.revision)?;
        let reviewed = state(c, "review")?.memories.remove(0);
        review_memory(c, &reviewed.id, "deleted", None, reviewed.revision)?;
        assert!(assemble(c, "review", "B")?.memory_ids.is_empty());
        Ok(())
    })
    .unwrap();
}

#[test]
fn project_knowledge_is_owned_literal_bounded_and_survives_backup_restore() {
    use helios_ai_lib::storage::{assets, backup, context::*, recovery};
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("companion.db")).unwrap();
    let project = db
        .with(|c| {
            conversations::create(c, "source", None, None, None)?;
            conversations::create(c, "member", None, None, None)?;
            conversations::create(c, "outside", None, None, None)?;
            let p = save_project(c, None, "Research", "Instructions")?;
            for chat in ["source", "member"] {
                set_config(c, chat, ChatConfig { project_id: Some(p.id.clone()), ..Default::default() })?;
            }
            let text = "Cobalt protocol: preserve ownership. ".repeat(500);
            let a = assets::import(c, dir.path(), "source", "manual.txt", text.as_bytes())?;
            add_knowledge(c, "source", &a.id)?;
            conversations::delete(c, "source")?;
            assert!(!conversations::list(c, None, false)?.iter().any(|chat| chat.id == p.library_id));
            let got = assemble(c, "member", "Cobalt OR \" * : NOT")?;
            assert!(!got.citations.is_empty() && got.citations.len() <= 4);
            assert!(got.citations.iter().map(|p| p.excerpt.len()).sum::<usize>() <= 6000);
            assert!(assemble(c, "outside", "Cobalt")?.citations.is_empty());
            assert!(got.citations[0].title.contains("manual.txt"));
            backup::write_complete(c, dir.path(), &dir.path().join("complete.zip"))?;
            Ok(p)
        })
        .unwrap();
    let restored = tempfile::tempdir().unwrap();
    backup::stage_complete(restored.path(), &dir.path().join("complete.zip")).unwrap();
    recovery::apply_staged_restore(restored.path()).unwrap();
    let db = Db::open(&restored.path().join("companion.db")).unwrap();
    db.with(|c| {
        assert!(!assemble(c, "member", "cobalt")?.citations.is_empty());
        delete_project(c, &project.id)?;
        assert!(assemble(c, "member", "cobalt")?.citations.is_empty());
        assert_eq!(c.query_row("SELECT count(*) FROM knowledge_fts", [], |r| r.get::<_, i64>(0))?, 0);
        Ok(())
    })
    .unwrap();
}

#[test]
fn presets_enforce_tools_and_metadata_respects_manual_override() {
    use helios_ai_lib::storage::{context::*, models::ModelSettings};
    let db = Db::open_in_memory().unwrap();
    db.with(|c| {
        conversations::create(c, "chat", Some("openai"), Some("gpt-4o-mini"), None)?;
        assert_eq!(model_metadata(c, "chat")?.context_window, Some(128000));
        conversations::set_model(
            c,
            "chat",
            "openai",
            "gpt-4o-mini",
            &ModelSettings { context_window: Some(4096), ..Default::default() },
        )?;
        assert_eq!(model_metadata(c, "chat")?.context_window, Some(4096));
        let mut p = Preset {
            id: String::new(),
            name: "Careful".into(),
            instructions: "Use short answers".into(),
            tools: vec!["read_file".into()],
            provider: Some("openai".into()),
            model: Some("gpt-5".into()),
            knowledge_ids: vec![],
        };
        assert!(save_preset(c, p.clone(), &[]).is_err());
        p = save_preset(c, p, &["read_file".into()])?;
        set_config(c, "chat", ChatConfig { preset_id: Some(p.id), ..Default::default() })?;
        assert_eq!(conversations::get(c, "chat")?.model.as_deref(), Some("gpt-5"));
        let a = assemble(c, "chat", "hello")?;
        assert_eq!(a.tools, Some(vec!["read_file".into()]));
        assert!(a.instructions.contains("User-provided preset instructions"));
        set_config(c, "chat", ChatConfig { reasoning: Some("high".into()), ..Default::default() })?;
        conversations::set_model(c, "chat", "openai", "unknown-local", &ModelSettings::default())?;
        assert!(model_metadata(c, "chat")?.context_window.is_none());
        assert!(set_config(c, "chat", ChatConfig { reasoning: Some("high".into()), ..Default::default() }).is_err());
        Ok(())
    })
    .unwrap();
}

async fn run_fixture(
    db: Db,
    conversation: &str,
    provider: &str,
    endpoint: &str,
    parent: Option<String>,
    id: &str,
) -> std::sync::Arc<helios_ai_lib::agent::events::VecSink> {
    use helios_ai_lib::{
        agent::{events::VecSink, runtime::*, tools::ToolRegistry},
        security::secrets::{provider_account, MemoryStore, SecretStore},
        storage::kv,
    };
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };
    db.with(|c| kv::set(c, "providerEndpoints", &serde_json::json!({provider:endpoint}))).unwrap();
    let secrets = Arc::new(MemoryStore::default());
    secrets.set(&provider_account(provider), "isolated-fixture-key").unwrap();
    let runtime = AgentRuntime::new(db, secrets, Arc::new(ToolRegistry::builtin()), None, RuntimeConfig::default());
    let sink = Arc::new(VecSink::default());
    runtime
        .start_run(
            StartRunRequest {
                run_id: format!("run-{id}"),
                conversation_id: conversation.into(),
                user_message: UserMessageInput {
                    id: format!("user-{id}"),
                    parent_id: parent,
                    text: "Cobalt: answer briefly".into(),
                    parts: None,
                },
                assistant_message_id: format!("answer-{id}"),
                frontend_tools: vec![],
                context: vec![],
            },
            sink.clone(),
        )
        .await
        .unwrap();
    let until = Instant::now() + Duration::from_secs(15);
    while !sink.events().iter().any(|e| e.payload.is_terminal()) {
        assert!(Instant::now() < until, "{:?}", sink.types());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        sink.events()
            .iter()
            .any(|e| matches!(e.payload, helios_ai_lib::agent::events::AgentEventPayload::RunCompleted { .. })),
        "{:?}",
        sink.events()
    );
    sink
}
fn chat_stream() -> String {
    format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        serde_json::json!({"id":"fixture","object":"chat.completion.chunk","created":1,"model":"gpt-4o","choices":[{"index":0,"delta":{"role":"assistant","content":"accepted"},"finish_reason":null}]}),
        serde_json::json!({"id":"fixture","object":"chat.completion.chunk","created":1,"model":"gpt-4o","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})
    )
}

#[tokio::test]
async fn actual_rig_request_layers_scoped_context_filters_preset_tools_and_excludes_temporary_memories() {
    use helios_ai_lib::storage::{assets, context::*, kv};
    use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(chat_stream(), "text/event-stream"))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("companion.db")).unwrap();
    let memory = db
        .with(|c| {
            conversations::create(c, "chat", Some("openai"), Some("gpt-4o"), None)?;
            conversations::create(c, "other", Some("openai"), Some("gpt-4o"), None)?;
            let settings = helios_ai_lib::settings::AppSettings {
                custom_instructions: "global-unique-layer".into(),
                ..Default::default()
            };
            kv::set(c, "appSettings", &settings)?;
            let p = save_project(c, None, "Research", "project-unique-layer")?;
            set_config(
                c,
                "chat",
                ChatConfig {
                    project_id: Some(p.id.clone()),
                    instructions: "chat-unique-layer".into(),
                    ..Default::default()
                },
            )?;
            let preset = save_preset(
                c,
                Preset {
                    id: String::new(),
                    name: "Only reader".into(),
                    instructions: "preset-unique-layer".into(),
                    tools: vec!["read_text_file".into()],
                    provider: Some("openai".into()),
                    model: Some("gpt-4o-mini".into()),
                    knowledge_ids: vec![],
                },
                &["read_text_file".into()],
            )?;
            set_config(
                c,
                "chat",
                ChatConfig {
                    project_id: Some(p.id),
                    preset_id: Some(preset.id),
                    instructions: "chat-unique-layer".into(),
                    ..Default::default()
                },
            )?;
            let approved = propose_memory(c, "chat", "project", "approved-unique-memory", None)?;
            review_memory(c, &approved.id, "approved", None, approved.revision)?;
            propose_memory(c, "chat", "global", "unapproved-unique-memory", None)?;
            let deleted = propose_memory(c, "chat", "global", "deleted-unique-memory", None)?;
            review_memory(c, &deleted.id, "approved", None, deleted.revision)?;
            review_memory(c, &deleted.id, "deleted", None, deleted.revision + 1)?;
            let foreign = propose_memory(c, "other", "chat", "foreign-unique-memory", None)?;
            review_memory(c, &foreign.id, "approved", None, foreign.revision)?;
            let a = assets::import(
                c,
                dir.path(),
                "chat",
                "research.txt",
                &b"Cobalt project knowledge with source provenance"[..],
            )?;
            add_knowledge(c, "chat", &a.id)?;
            Ok(approved.id)
        })
        .unwrap();
    run_fixture(db.clone(), "chat", "openai", &format!("{}/v1", server.uri()), None, "layers").await;
    let requests = server.received_requests().await.unwrap();
    let body = String::from_utf8(requests[0].body.clone()).unwrap();
    for text in [
        "global-unique-layer",
        "project-unique-layer",
        "preset-unique-layer",
        "chat-unique-layer",
        "approved-unique-memory",
        "Cobalt project knowledge",
    ] {
        assert!(body.contains(text), "missing {text}: {body}");
    }
    for text in ["unapproved-unique-memory", "deleted-unique-memory", "foreign-unique-memory", "write_text_file"] {
        assert!(!body.contains(text), "unexpected {text}");
    }
    let json: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(json["model"], "gpt-4o-mini");
    assert_eq!(json["tools"].as_array().unwrap().len(), 1);
    db.with(|c| {
        let state = state(c, "chat")?;
        assert_eq!(state.used_memory_ids, vec![memory]);
        assert!(!state.citations.is_empty());
        Ok(())
    })
    .unwrap();
    let temporary = db.create_temporary("main", Some("openai"), Some("gpt-4o")).unwrap();
    run_fixture(db.clone(), &temporary.id, "openai", &format!("{}/v1", server.uri()), None, "temporary").await;
    let requests = server.received_requests().await.unwrap();
    let body = String::from_utf8(requests.last().unwrap().body.clone()).unwrap();
    assert!(
        !body.contains("approved-unique-memory")
            && !body.contains("propose_memory")
            && !body.contains("project-unique-layer")
    );
    db.with(|c| {
        assert!(conversations::get(c, &temporary.id).is_err());
        assert_eq!(
            c.query_row("SELECT count(*) FROM messages WHERE id='user-temporary'", [], |r| r.get::<_, i64>(0))?,
            0
        );
        Ok(())
    })
    .unwrap();
    db.discard_temporary(&temporary.id).unwrap();
}

#[tokio::test]
async fn assistant_proposal_cannot_self_approve_and_only_subsequent_approved_run_uses_it() {
    use helios_ai_lib::storage::{context::*, kv};
    use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST")).respond_with(|request:&wiremock::Request|{
        let body=String::from_utf8_lossy(&request.body);
        let stream=if body.contains("tool_call_id")||body.contains("model-proposed-unique"){chat_stream()}else{
            format!("data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",serde_json::json!({"id":"proposal","object":"chat.completion.chunk","created":1,"model":"gpt-4o","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":"call-proposal","type":"function","function":{"name":"propose_memory","arguments":"{\"body\":\"model-proposed-unique\",\"scope\":\"chat\"}"}}]},"finish_reason":null}]}),serde_json::json!({"id":"proposal","object":"chat.completion.chunk","created":1,"model":"gpt-4o","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}))
        };
        ResponseTemplate::new(200).set_body_raw(stream,"text/event-stream")
    }).mount(&server).await;
    let db = Db::open_in_memory().unwrap();
    db.with(|c| {
        conversations::create(c, "chat", Some("openai"), Some("gpt-4o"), None)?;
        kv::set(c, "providerEndpoints", &serde_json::json!({"openai":format!("{}/v1",server.uri())}))
    })
    .unwrap();
    run_fixture(db.clone(), "chat", "openai", &format!("{}/v1", server.uri()), None, "proposal").await;
    let proposal = db
        .with(|c| {
            let state = state(c, "chat")?;
            assert_eq!(state.memories.len(), 1);
            let m = &state.memories[0];
            assert_eq!(m.status, "proposed");
            assert_eq!(m.source_message_id.as_deref(), Some("user-proposal"));
            assert!(assemble(c, "chat", "next")?.memory_ids.is_empty());
            Ok(m.id.clone())
        })
        .unwrap();
    db.with(|c| review_memory(c, &proposal, "approved", None, 1)).unwrap();
    run_fixture(
        db.clone(),
        "chat",
        "openai",
        &format!("{}/v1", server.uri()),
        Some("answer-proposal".into()),
        "approved",
    )
    .await;
    let requests = server.received_requests().await.unwrap();
    let body = String::from_utf8_lossy(&requests.last().unwrap().body);
    assert!(body.contains("approved memory") && body.contains("model-proposed-unique"));
    db.with(|c| {
        assert_eq!(state(c, "chat")?.used_memory_ids, vec![proposal]);
        Ok(())
    })
    .unwrap();
}

#[tokio::test]
async fn temporary_jobs_assets_context_and_runtime_observations_are_purged_together() {
    use helios_ai_lib::{
        agent::{
            runtime::{jobs::CapabilityResult, AgentRuntime, RuntimeConfig},
            tools::ToolRegistry,
        },
        security::secrets::MemoryStore,
        storage::{assets, context},
    };
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("companion.db")).unwrap();
    let chat = db.create_temporary("companion", None, None).unwrap();
    let root = db.profile_for(&chat.id, dir.path()).unwrap();
    let ephemeral = db.for_conversation(&chat.id).unwrap();
    let asset = ephemeral
        .with(|c| assets::import(c, &root, &chat.id, "private.txt", &b"temporary private context"[..]))
        .unwrap();
    assert!(ephemeral.with(|c| context::propose_memory(c, &chat.id, "global", "secret", None)).is_err());
    let runtime = AgentRuntime::new(
        db.clone(),
        Arc::new(MemoryStore::default()),
        Arc::new(ToolRegistry::builtin()),
        None,
        RuntimeConfig::default(),
    );
    runtime
        .start_capability_job("owned-test", Some(chat.id.clone()), None, |_| async {
            Ok(CapabilityResult::Content {
                parts: vec![helios_ai_lib::storage::models::MessagePart::Text {
                    text: "temporary research result".into(),
                }],
            })
        })
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while runtime.is_running(&chat.id) {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(runtime.capability_jobs().await.unwrap().iter().any(|j| j.conversation_id.as_deref() == Some(&chat.id)));
    db.with(|c| {
        for table in ["messages", "assets", "asset_context", "capability_jobs", "runs", "audit_log", "memories"] {
            let count: i64 = c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
            assert_eq!(count, 0, "{table}");
        }
        Ok(())
    })
    .unwrap();
    assert!(runtime.close_temporary_chats(Some("main")).await.unwrap().is_empty());
    assert!(root.exists());
    runtime.close_temporary_chats(Some("companion")).await.unwrap();
    assert!(!root.exists());
    assert!(runtime.capability_jobs().await.unwrap().is_empty());
    assert!(runtime.active_run_snapshot(&chat.id).is_none());
    assert!(db.for_conversation(&chat.id).is_err());
    assert!(assets::blob_path(&root, &asset.sha256).is_err());
}

#[tokio::test]
async fn branch_summaries_use_canonical_ancestry_preserve_originals_and_reach_each_provider() {
    use helios_ai_lib::storage::{context::*, messages, models::*};
    use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};
    for provider in ["openai", "openrouter", "anthropic"] {
        let server = MockServer::start().await;
        let stream = if provider == "anthropic" {
            [("message_start",serde_json::json!({"type":"message_start","message":{"id":"m","type":"message","role":"assistant","model":"claude-sonnet-4-5","content":[],"stop_reason":null,"usage":{"input_tokens":1,"output_tokens":1}}})),("content_block_start",serde_json::json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}})),("content_block_delta",serde_json::json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"accepted"}})),("content_block_stop",serde_json::json!({"type":"content_block_stop","index":0})),("message_delta",serde_json::json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":1}})),("message_stop",serde_json::json!({"type":"message_stop"}))].iter().map(|(event,data)|format!("event: {event}\ndata: {data}\n\n")).collect()
        } else {
            chat_stream()
        };
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(stream, "text/event-stream"))
            .mount(&server)
            .await;
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            let model = if provider == "anthropic" { "claude-sonnet-4-5" } else { "gpt-4o" };
            conversations::create(c, "chat", Some(provider), Some(model), None)?;
            conversations::set_model(
                c,
                "chat",
                provider,
                model,
                &ModelSettings { context_window: Some(8192), ..Default::default() },
            )?;
            let preset = save_preset(
                c,
                Preset {
                    id: String::new(),
                    name: "No tools".into(),
                    instructions: String::new(),
                    tools: vec![],
                    provider: None,
                    model: None,
                    knowledge_ids: vec![],
                },
                &[],
            )?;
            set_config(c, "chat", ChatConfig { preset_id: Some(preset.id), ..Default::default() })?;
            let mut parent = None;
            for n in 0..12 {
                let id = format!("old-{n}");
                messages::upsert(
                    c,
                    &StoredMessage {
                        id: id.clone(),
                        conversation_id: "chat".into(),
                        parent_id: parent,
                        role: if n % 2 == 0 { MessageRole::User } else { MessageRole::Assistant },
                        parts: vec![MessagePart::Text { text: format!("decision-{n}: {}", "context ".repeat(200)) }],
                        status: MessageStatus::Complete,
                        stop_reason: None,
                        provider: None,
                        model: None,
                        usage: None,
                        error: None,
                        created_at: n,
                    },
                )?;
                parent = Some(id);
            }
            let mut sibling = messages::get(c, "old-1")?.unwrap();
            sibling.id = "sibling".into();
            sibling.parts = vec![MessagePart::Text { text: "sibling-secret-not-current-branch".into() }];
            messages::upsert(c, &sibling)?;
            Ok(())
        })
        .unwrap();
        run_fixture(db.clone(), "chat", provider, &format!("{}/v1", server.uri()), Some("old-11".into()), provider)
            .await;
        let requests = server.received_requests().await.unwrap();
        let body = String::from_utf8_lossy(&requests[0].body);
        assert!(body.contains("Local extractive digest"));
        assert!(!body.contains("sibling-secret-not-current-branch"));
        db.with(|c| {
            let snapshot = state(c, "chat")?;
            assert_eq!(snapshot.summaries.len(), 1);
            let summary = &snapshot.summaries[0];
            assert!(!summary.message_ids.is_empty());
            assert!(summary.message_ids.iter().all(|id| id.starts_with("old-")));
            assert_eq!(
                messages::get(c, "old-0")?.unwrap().parts[0],
                MessagePart::Text { text: format!("decision-0: {}", "context ".repeat(200)) }
            );
            conversations::set_head(c, "chat", "sibling")?;
            assert!(state(c, "chat")?.summaries.is_empty());
            Ok(())
        })
        .unwrap();
    }
}

#[test]
fn startup_temporary_cleanup_is_confined_to_the_current_profile() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let first = Db::open(&a.path().join("companion.db")).unwrap();
    let other = Db::open(&b.path().join("companion.db")).unwrap();
    let x = first.create_temporary("main", None, None).unwrap();
    let y = other.create_temporary("main", None, None).unwrap();
    let root_a = first.profile_for(&x.id, a.path()).unwrap();
    let root_b = other.profile_for(&y.id, b.path()).unwrap();
    drop(first);
    let reopened = Db::open(&a.path().join("companion.db")).unwrap();
    reopened.cleanup_stale_temporary().unwrap();
    assert!(!root_a.exists());
    assert!(root_b.exists());
    other.discard_temporary(&y.id).unwrap();
}

#[test]
fn temporary_model_metadata_uses_the_same_provider_catalogue() {
    let db = Db::open_in_memory().unwrap();
    db.with(|c| {
        helios_ai_lib::storage::kv::store_models(
            c,
            "openai",
            r#"[{"id":"custom-model","name":null,"contextWindow":65536}]"#,
        )
    })
    .unwrap();
    let chat = db.create_temporary("main", Some("openai"), Some("custom-model")).unwrap();
    assert_eq!(
        db.for_conversation(&chat.id)
            .unwrap()
            .with(|c| helios_ai_lib::storage::context::model_metadata(c, &chat.id))
            .unwrap()
            .context_window,
        Some(65536)
    );
    db.discard_temporary(&chat.id).unwrap();
}

#[tokio::test]
async fn supported_reasoning_control_reaches_the_actual_rig_request() {
    use helios_ai_lib::storage::context::*;
    use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(chat_stream(), "text/event-stream"))
        .mount(&server)
        .await;
    let db = Db::open_in_memory().unwrap();
    db.with(|c| {
        conversations::create(c, "reasoning", Some("openai"), Some("gpt-5"), None)?;
        set_config(c, "reasoning", ChatConfig { reasoning: Some("high".into()), ..Default::default() })
    })
    .unwrap();
    run_fixture(db, "reasoning", "openai", &format!("{}/v1", server.uri()), None, "reasoning").await;
    let requests = server.received_requests().await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(body["reasoning_effort"], "high");
}
