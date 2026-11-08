//! Explicit opt-in, billable real-provider qualification. No OS credential writes.
use helios_ai_lib::{
    agent::{
        events::{AgentEventPayload, VecSink},
        runtime::{AgentRuntime, RuntimeConfig, StartRunRequest, UserMessageInput},
        tools::ToolRegistry,
    },
    security::secrets::{provider_account, MemoryStore, SecretStore},
    storage::{conversations, kv, models::MessagePart, Db},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[tokio::test]
#[cfg(all(windows, feature = "prime-runtime"))]
#[ignore = "requires explicit live-provider credentials/models and may incur provider charges"]
async fn real_provider_matrix() {
    assert_eq!(
        helios_ai_lib::environment::read_string("LIVE_PROVIDERS").unwrap().as_deref(),
        Some("1"),
        "explicit opt-in required"
    );
    for (label, provider) in
        [("OPENAI", "openai"), ("ANTHROPIC", "anthropic"), ("OPENROUTER", "openrouter"), ("LOCAL", "openai")]
    {
        let model = std::env::var(format!("{label}_MODEL")).expect("release provider model required");
        let key = std::env::var(format!("{label}_API_KEY"))
            .expect("release provider credential required (local may be empty)");
        let profile = tempfile::tempdir().unwrap();
        let db = Db::open(&profile.path().join("app.sqlite")).unwrap();
        db.with(|c| {
            if label == "LOCAL" {
                let endpoint = std::env::var("LOCAL_ENDPOINT").expect("local model endpoint required");
                kv::set(c, "providerEndpoints", &serde_json::json!({ provider: endpoint }))?;
            }
            conversations::create(c, "live", Some(provider), Some(&model), None)?;
            Ok(())
        })
        .unwrap();
        let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
        secrets.set(&provider_account(provider), &key).unwrap();
        let runtime =
            AgentRuntime::new(db.clone(), secrets, Arc::new(ToolRegistry::builtin()), None, RuntimeConfig::default());
        let assets = std::env::var("HELIOS_PRIME_MXC_TEST_ROOT").expect("verified Prime runtime package required");
        runtime.configure_prime_installation(std::path::PathBuf::from(assets)).unwrap();
        let sink = Arc::new(VecSink::default());
        runtime
            .start_run(
                StartRunRequest {
                    run_id: "live-run".into(),
                    conversation_id: "live".into(),
                    user_message: UserMessageInput {
                        parts: None,
                        id: "live-user".into(),
                        parent_id: None,
                        text: "Reply with the single word READY.".into(),
                    },
                    assistant_message_id: "live-answer".into(),
                    frontend_tools: vec![],
                    context: vec![],
                },
                sink.clone(),
            )
            .await
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if let Some(event) = sink.events().into_iter().find(|event| event.payload.is_terminal()) {
                match event.payload {
                    AgentEventPayload::RunCompleted { parts, .. } => assert!(parts.iter().any(|part| matches!(part, MessagePart::Text { text } if !text.trim().is_empty())), "{label} empty response"),
                    _ => panic!("{label} live request did not complete; inspect provider configuration without logging credentials"),
                }
                break;
            }
            assert!(Instant::now() < deadline, "{label} live provider timeout");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        runtime.prepare_exit().await.unwrap();
        let audit = db.with(|conn| helios_ai_lib::storage::audit::audit_for_run(conn, "live-run")).unwrap();
        assert!(audit.iter().any(|row| row.kind == "prime.provider_attempt"), "{label} must use Prime");
    }
}
