use super::*;
use crate::storage::{agent_profiles::AgentProfileId, coding_workspaces::CodingWorkspace};

fn fixture() -> (tempfile::TempDir, AgentRuntime, CodingWorkspace, PathBuf, PathBuf) {
    fixture_with_runtime(None, "fixture-runtime")
}
fn fixture_with_runtime(
    installation: Option<PathBuf>,
    identity: &str,
) -> (tempfile::TempDir, AgentRuntime, CodingWorkspace, PathBuf, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let profile = directory.path().join("profile");
    std::fs::create_dir(&profile).unwrap();
    let source = directory.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("file.txt"), "base\n").unwrap();
    // CI temp dirs use 8.3 short names; the code under test compares canonical paths.
    let source = dunce::canonicalize(&source).unwrap();
    let db = Db::open(&profile.join("helios.sqlite")).unwrap();
    let reservation = db
        .with(|conn| {
            conversations::create_for_profile(conn, "coding", None, None, source.to_str(), AgentProfileId::Coding)?;
            conversations::create_for_profile(conn, "other", None, None, source.to_str(), AgentProfileId::Coding)?;
            conversations::create(conn, "personal", None, None, None)?;
            coding_workspaces::reserve(conn, "coding", identity)
        })
        .unwrap();
    let parent = private_parent(&db).unwrap();
    let root = parent.join(&reservation.id);
    let private = root.join("checkout");
    std::fs::create_dir(&root).unwrap();
    checkout_lifecycle::initialize(&root, reservation.id.parse().unwrap(), "coding").unwrap();
    std::fs::create_dir(&private).unwrap();
    std::fs::write(private.join("file.txt"), "base\n").unwrap();
    let prepared = checkout::PreparedCheckout {
        id: reservation.id.clone(),
        conversation_id: "coding".into(),
        original: source.clone(),
        root,
        checkout: private.clone(),
        baseline_hash: String::new(),
        revision: reservation.revision,
        evidence: checkout::PreparationEvidence {
            base_revision: "a".repeat(40),
            file_count: 1,
            copied_object_bytes: 0,
            uncommitted_changes_included: false,
        },
    };
    let baseline_hash = checkout_patch::seal(&prepared, &CancellationToken::new()).unwrap();
    let ready = db
        .with(|conn| {
            coding_workspaces::complete_preparation(
                conn,
                &reservation,
                CheckoutReady { base_revision: "a".repeat(40), baseline_hash, file_count: 1 },
            )
        })
        .unwrap();
    let runtime = AgentRuntime::new(
        db,
        Arc::new(crate::security::secrets::MemoryStore::default()),
        Arc::new(ToolRegistry::builtin()),
        None,
        RuntimeConfig::default(),
    );
    runtime
        .configure_prime_installation(installation.unwrap_or_else(|| directory.path().join("installed-prime")))
        .unwrap();
    (directory, runtime, ready, source, private)
}

#[tokio::test]
async fn sealed_restart_admission_rejects_a_late_conversation_delete() {
    let (_directory, runtime, ready, _original, _private) = fixture();
    runtime.inner.stopping.store(true, Ordering::SeqCst);
    assert!(matches!(runtime.delete_conversation("coding").await, Err(AppError::InvalidInput(_))));
    assert!(private_parent(&runtime.inner.db).unwrap().join(ready.id).exists());
    assert!(runtime.inner.db.with(|conn| conversations::get(conn, "coding")).is_ok());
}

#[cfg(feature = "prime-runtime-mxc-tests")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the immutable packaged runtime and real Windows MXC"]
async fn native_checkout_job_captures_committed_head_and_retains_replaced_work_without_ambient_git() {
    let root = PathBuf::from(std::env::var("HELIOS_PRIME_MXC_TEST_ROOT").unwrap());
    let assets = VerifiedPrimeAssets::verify(
        &root,
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/prime-runtime.lock.json")),
        &CancellationToken::new(),
    )
    .unwrap();
    let (_directory, runtime, old, original, _private) = fixture_with_runtime(Some(root.clone()), assets.identity());
    let empty = root.join("git/helios-empty.gitconfig");
    let git = |arguments: &[&str]| {
        let result = std::process::Command::new(root.join("git/bin/git.exe"))
            .args([
                "-c",
                "user.name=Helios Fixture",
                "-c",
                "user.email=fixture@invalid.example",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "gc.auto=0",
                "-c",
                "maintenance.auto=false",
            ])
            .arg("-C")
            .arg(&original)
            .args(arguments)
            .env_clear()
            .env("SystemRoot", std::env::var_os("SystemRoot").expect("Windows SystemRoot"))
            .env("TEMP", &original)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &empty)
            .env("GIT_CONFIG_SYSTEM", &empty)
            .output()
            .unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        String::from_utf8(result.stdout).unwrap().trim().to_string()
    };
    git(&["init", "--quiet"]);
    git(&["add", "file.txt"]);
    git(&["commit", "--quiet", "-m", "committed fixture"]);
    let head = git(&["rev-parse", "HEAD"]);
    std::fs::write(original.join("file.txt"), "uncommitted source\n").unwrap();
    let job = runtime
        .prepare_coding_checkout_owned(
            "coding".into(),
            Some(coding_workspaces::CodingWorkspaceReplacement {
                workspace_id: old.id.clone(),
                expected_revision: old.revision,
            }),
            None,
        )
        .await
        .unwrap();
    let finished = finished_with_bound(&runtime, &job, Duration::from_secs(120)).await;
    assert_eq!(finished.status, jobs::JobStatus::Completed, "{finished:?}");
    let current = runtime.inner.db.with(|conn| coding_workspaces::current(conn, "coding")).unwrap().unwrap();
    assert_ne!(current.id, old.id);
    assert_eq!(current.base_revision.as_deref(), Some(head.as_str()));
    let prepared = private_parent(&runtime.inner.db).unwrap().join(&current.id).join("checkout");
    assert_eq!(std::fs::read_to_string(prepared.join("file.txt")).unwrap(), "base\n");
    assert_eq!(std::fs::read_to_string(original.join("file.txt")).unwrap(), "uncommitted source\n");
    let snapshot = runtime
        .inner
        .db
        .with(|conn| coding_workspaces::find_snapshot(conn, "coding", "root", assets.identity()))
        .unwrap()
        .unwrap();
    assert_eq!(snapshot.0.id, current.id);
    assert_eq!(
        runtime.inner.db.with(|conn| coding_workspaces::get(conn, "coding", &old.id)).unwrap().status,
        coding_workspaces::CheckoutStatus::Interrupted
    );
}

#[cfg(feature = "prime-runtime-mxc-tests")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the immutable packaged runtime and real Windows MXC"]
async fn installed_dispatcher_keeps_coding_files_across_saved_turns_and_parent_jobs() {
    use wiremock::{
        matchers::{method, path},
        Mock, MockServer, ResponseTemplate,
    };
    let root = PathBuf::from(std::env::var("HELIOS_PRIME_MXC_TEST_ROOT").unwrap());
    let assets = VerifiedPrimeAssets::verify(
        &root,
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/prime-runtime.lock.json")),
        &CancellationToken::new(),
    )
    .unwrap();
    let (_directory, runtime, ready, original, private) = fixture_with_runtime(Some(root), assets.identity());
    crate::settings::SettingsStore::load(runtime.inner.db.clone())
        .unwrap()
        .patch(crate::settings::SettingsPatch {
            agent_engine: Some(crate::settings::AgentEngine::Harness),
            ..Default::default()
        })
        .await
        .unwrap();
    let server = MockServer::start().await;
    runtime.inner.secrets.set(&provider_account("openai"), "owned-dispatch-key").unwrap();
    runtime
        .inner
        .db
        .with(|conn| {
            conversations::set_model(
                conn,
                "coding",
                "openai",
                "host-model",
                &ModelSettings { context_window: Some(65536), ..Default::default() },
            )?;
            kv::set(conn, "providerEndpoints", &json!({"openai":format!("{}/v1",server.uri())}))?;
            Ok(())
        })
        .unwrap();
    std::fs::write(private.join("AGENTS.md"), "PROJECT_NATIVE_DISPATCH_GUIDANCE").unwrap();
    let frame = |delta: Value, finish: Value| {
        format!(
            "data: {}\n\n",
            json!({"id":"native","object":"chat.completion.chunk","created":1,"model":"host-model","choices":[{"index":0,"delta":delta,"finish_reason":finish}]})
        )
    };
    let code = "from pathlib import Path\nPath('file.txt').write_bytes(b'changed by contained primary\\n')\nprint('CONTAINED_PRIMARY_RESULT')";
    let code = format!("persistent_counter = 41\n{code}");
    let tool = format!(
        "{}{}data: [DONE]\n\n",
        frame(
            json!({"role":"assistant","tool_calls":[{"index":0,"id":"native-python","type":"function","function":{"name":pa_types::ai::PYTHON_TOOL_NAME,"arguments":json!({"code":code}).to_string()}}]}),
            Value::Null
        ),
        frame(json!({}), json!("tool_calls"))
    );
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(tool, "text/event-stream"))
        .with_priority(1)
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    let answer = format!(
        "{}{}data: [DONE]\n\n",
        frame(json!({"role":"assistant","content":"Prime primary answer"}), Value::Null),
        frame(json!({}), json!("stop"))
    );
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(answer, "text/event-stream"))
        .mount(&server)
        .await;
    let request = |suffix: &str, parent: Option<String>| StartRunRequest {
        run_id: format!("native-{suffix}"),
        conversation_id: "coding".into(),
        user_message: UserMessageInput {
            id: format!("user-{suffix}"),
            parent_id: parent,
            text: "Continue the Coding task".into(),
            parts: None,
        },
        assistant_message_id: format!("answer-{suffix}"),
        frontend_tools: vec![],
        context: vec![],
    };
    let sink = Arc::new(crate::agent::events::VecSink::default());
    runtime.start_run_owned(request("first", None), sink.clone(), "main").await.unwrap();
    tokio::time::timeout(Duration::from_secs(45), async {
        while runtime.is_running("coding") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let stored = runtime.inner.db.with(|conn| Ok(messages::get(conn, "answer-first")?.unwrap())).unwrap();
    assert_eq!(stored.status, MessageStatus::Complete, "{stored:?}; events={:?}", sink.events());
    assert_eq!(
        std::fs::read_to_string(private.join("file.txt")).unwrap(),
        "changed by contained primary\n",
        "{stored:?}; events={:?}",
        sink.events()
    );
    assert_eq!(std::fs::read_to_string(original.join("file.txt")).unwrap(), "base\n");
    let current = runtime.inner.db.with(|conn| coding_workspaces::current(conn, "coding")).unwrap().unwrap();
    assert_eq!(current.id, ready.id);
    assert_eq!(current.current_head, "message:answer-first");
    assert!(current.revision > ready.revision);
    assert!(sink
        .events()
        .iter()
        .any(|event| matches!(&event.payload,AgentEventPayload::RuntimeUpdated {runtime} if runtime.engine=="prime")));
    assert!(server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .any(|request| String::from_utf8_lossy(&request.body).contains("PROJECT_NATIVE_DISPATCH_GUIDANCE")));
    let next_code = "assert persistent_counter == 41\npersistent_counter += 1\nfrom pathlib import Path\nPath('file.txt').write_bytes(b'later task edit\\n')\nprint(persistent_counter)";
    let continued = format!(
        "{}{}data: [DONE]\n\n",
        frame(
            json!({"role":"assistant","tool_calls":[{"index":0,"id":"native-restored","type":"function","function":{"name":pa_types::ai::PYTHON_TOOL_NAME,"arguments":json!({"code":next_code}).to_string()}}]}),
            Value::Null
        ),
        frame(json!({}), json!("tool_calls"))
    );
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(continued, "text/event-stream"))
        .with_priority(1)
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    let next = request("parent-job", Some("answer-first".into()));
    let parent_sink = sink.clone();
    let parent_runtime = runtime.clone();
    let job = runtime
        .start_capability_job("scheduled-work", Some("coding".into()), None, move |ctx| async move {
            ctx.agent_turn(next, parent_sink, "main").await?;
            while parent_runtime.inner.runs.lock().unwrap().contains_key("native-parent-job") {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Ok(jobs::CapabilityResult::Voice { transcript: "Explicit parent-job turn".into() })
        })
        .await
        .unwrap();
    assert_eq!(finished_with_bound(&runtime, &job, Duration::from_secs(60)).await.status, jobs::JobStatus::Completed);
    let current = runtime.inner.db.with(|conn| coding_workspaces::current(conn, "coding")).unwrap().unwrap();
    assert_eq!(current.id, ready.id);
    assert_eq!(current.current_head, "message:answer-parent-job");
    let continued = runtime.inner.db.with(|conn| Ok(messages::get(conn, "answer-parent-job")?.unwrap())).unwrap();
    assert!(
        continued
            .parts
            .iter()
            .any(|part| matches!(part, MessagePart::ToolCall {tool_call_id, result: Some(result), is_error: false, ..}
        if tool_call_id == "native-restored" && result["details"]["stdout"] == "42\n")),
        "{:?}",
        continued.parts
    );
    assert_eq!(
        runtime.inner.db.with(|conn| Ok(messages::get(conn, "answer-parent-job")?.unwrap().status)).unwrap(),
        MessageStatus::Complete
    );
    assert_eq!(std::fs::read_to_string(private.join("file.txt")).unwrap(), "later task edit\n");
    runtime.start_run_owned(request("historical", Some("answer-first".into())), sink.clone(), "main").await.unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        while runtime.is_running("coding") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let historical = runtime.inner.db.with(|conn| coding_workspaces::current(conn, "coding")).unwrap().unwrap();
    assert_ne!(historical.id, ready.id, "An earlier head needs a separate private checkout");
    assert_eq!(historical.current_head, "message:answer-historical");
    let restored = private_parent(&runtime.inner.db).unwrap().join(&historical.id).join("checkout");
    assert_eq!(std::fs::read_to_string(restored.join("file.txt")).unwrap(), "changed by contained primary\n");
    assert_eq!(
        std::fs::read_to_string(private.join("file.txt")).unwrap(),
        "later task edit\n",
        "Later work must remain intact"
    );
    assert_eq!(std::fs::read_to_string(original.join("file.txt")).unwrap(), "base\n");
    assert_eq!(
        runtime.inner.db.with(|conn| Ok(messages::get(conn, "answer-historical")?.unwrap().status)).unwrap(),
        MessageStatus::Complete
    );
    runtime
        .inner
        .db
        .with(|conn| {
            conversations::set_model(
                conn,
                "personal",
                "openai",
                "host-model",
                &ModelSettings { context_window: Some(65536), ..Default::default() },
            )
        })
        .unwrap();
    let mut general = request("personal-first", None);
    general.conversation_id = "personal".into();
    runtime.start_run_owned(general, sink.clone(), "companion").await.unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        while runtime.active_run_count() != 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let mut regenerate = request("personal-regeneration", None);
    regenerate.conversation_id = "personal".into();
    regenerate.user_message.id = "user-personal-first".into();
    runtime.start_run_owned(regenerate, sink.clone(), "companion").await.unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        while runtime.active_run_count() != 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        runtime.inner.db.with(|conn| Ok(messages::get(conn, "answer-personal-regeneration")?.unwrap().status)).unwrap(),
        MessageStatus::Complete
    );
    let requests = server.received_requests().await.unwrap();
    let last: Value = serde_json::from_slice(&requests.last().unwrap().body).unwrap();
    assert!(
        !last["messages"].as_array().unwrap().iter().any(|message| message["role"] == "assistant"),
        "Regeneration must not replay the discarded answer"
    );
    assert!(
        std::fs::read_dir(runtime.inner.db.profile_path().unwrap().unwrap().join("prime-scratch"))
            .unwrap()
            .next()
            .is_none(),
        "Drained per-turn scratch must be removed"
    );
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropping_delete_ipc_keeps_lifecycle_admission_until_owned_cleanup_finishes() {
    let (_directory, runtime, ready, _original, _private) = fixture();
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let db = runtime.inner.db.clone();
    let held = std::thread::spawn(move || {
        db.with(|_| {
            let _ = entered_tx.send(());
            release_rx.recv().unwrap();
            Ok(())
        })
    });
    entered_rx.await.unwrap();
    let task_runtime = runtime.clone();
    let caller = tokio::spawn(async move { task_runtime.delete_conversation("coding").await });
    tokio::time::timeout(Duration::from_secs(5), async {
        while runtime.inner.lifecycle.try_lock().is_ok() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    caller.abort();
    let _ = caller.await;
    tokio::task::yield_now().await;
    let retained = runtime.inner.lifecycle.try_lock().is_err();
    release_tx.send(()).unwrap();
    held.join().unwrap().unwrap();
    assert!(retained, "Dropping IPC must not release the deletion fence around a live Db worker");
    let _guard = tokio::time::timeout(Duration::from_secs(5), runtime.inner.lifecycle.lock()).await.unwrap();
    assert!(runtime.inner.db.with(|conn| conversations::get(conn, "coding")).is_err());
    assert!(!private_parent(&runtime.inner.db).unwrap().join(ready.id).exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropping_start_ipc_keeps_admission_owned_until_setup_or_rejection_finishes() {
    let (_directory, runtime, _ready, _original, _private) = fixture();
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let db = runtime.inner.db.clone();
    let held = std::thread::spawn(move || {
        db.with(|_| {
            let _ = entered_tx.send(());
            release_rx.recv().unwrap();
            Ok(())
        })
    });
    entered_rx.await.unwrap();
    let task_runtime = runtime.clone();
    let caller = tokio::spawn(async move {
        task_runtime
            .start_run_owned(
                StartRunRequest {
                    run_id: "dropped-start".into(),
                    conversation_id: "coding".into(),
                    user_message: UserMessageInput {
                        id: "dropped-user".into(),
                        parent_id: None,
                        text: "Start owned work".into(),
                        parts: None,
                    },
                    assistant_message_id: "dropped-answer".into(),
                    frontend_tools: vec![],
                    context: vec![],
                },
                Arc::new(crate::agent::events::VecSink::default()),
                "main",
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while runtime.inner.lifecycle.try_lock().is_ok() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    caller.abort();
    let _ = caller.await;
    tokio::task::yield_now().await;
    let retained = runtime.inner.lifecycle.try_lock().is_err();
    release_tx.send(()).unwrap();
    held.join().unwrap().unwrap();
    assert!(retained, "A receiving caller cannot detach native admission from lifecycle ownership");
    let _guard = tokio::time::timeout(Duration::from_secs(5), runtime.inner.lifecycle.lock()).await.unwrap();
    assert_eq!(runtime.active_run_count(), 0, "Unavailable assets reject before execution");
}

async fn finished(runtime: &AgentRuntime, id: &str) -> jobs::CapabilityJob {
    finished_with_bound(runtime, id, Duration::from_secs(10)).await
}
async fn finished_with_bound(runtime: &AgentRuntime, id: &str, bound: Duration) -> jobs::CapabilityJob {
    tokio::time::timeout(bound, async {
        loop {
            let job = runtime.capability_jobs().await.unwrap().into_iter().find(|job| job.id == id).unwrap();
            if job.status != jobs::JobStatus::Running {
                return job;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}
#[tokio::test]
async fn native_coding_apply_uses_the_reviewed_owner_and_never_replays_after_a_conflict() {
    let (_directory, runtime, ready, original, private) = fixture();
    std::fs::write(private.join("file.txt"), "proposed\n").unwrap();
    assert!(runtime.preview_coding_patch("other".into(), ready.id.clone()).await.is_err());
    assert!(runtime.preview_coding_patch("personal".into(), ready.id.clone()).await.is_err());
    let reviewed = runtime.preview_coding_patch("coding".into(), ready.id.clone()).await.unwrap();
    std::fs::write(original.join("file.txt"), "concurrent edit\n").unwrap();
    let rejected = runtime
        .apply_coding_patch_owned("coding".into(), ready.id.clone(), ready.revision, reviewed.review_hash.clone(), None)
        .await
        .unwrap();
    let result = finished(&runtime, &rejected).await;
    assert_eq!(result.status, jobs::JobStatus::Failed);
    assert!(result.error.unwrap().contains("refresh"));
    assert_eq!(std::fs::read_to_string(original.join("file.txt")).unwrap(), "concurrent edit\n");
    let refreshed = runtime.preview_coding_patch("coding".into(), ready.id.clone()).await.unwrap();
    assert_ne!(reviewed.review_hash, refreshed.review_hash);
    let applied = runtime
        .apply_coding_patch_owned(
            "coding".into(),
            ready.id.clone(),
            refreshed.workspace_revision,
            refreshed.review_hash.clone(),
            None,
        )
        .await
        .unwrap();
    let result = finished(&runtime, &applied).await;
    assert_eq!(result.status, jobs::JobStatus::Completed, "{result:?}");
    assert!(matches!(result.result, Some(jobs::CapabilityResult::CodingPatch { .. })));
    assert_eq!(std::fs::read_to_string(original.join("file.txt")).unwrap(), "proposed\n");
    assert!(
        runtime.inner.db.with(|conn| conversations::head(conn, "coding")).unwrap().is_none(),
        "Applying a patch must not create a chat turn"
    );
    let replay = runtime
        .apply_coding_patch_owned(
            "coding".into(),
            ready.id.clone(),
            refreshed.workspace_revision,
            refreshed.review_hash,
            None,
        )
        .await
        .unwrap();
    assert_eq!(finished(&runtime, &replay).await.status, jobs::JobStatus::Failed);
    let count = runtime
        .inner
        .db
        .with(|conn| {
            Ok(conn.query_row("SELECT COUNT(*) FROM audit_log WHERE kind='coding.patch_application'", [], |row| {
                row.get::<_, i64>(0)
            })?)
        })
        .unwrap();
    assert_eq!(count, 2, "Only actually admitted attempts create application audit entries");
}
