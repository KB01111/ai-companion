//! Full voice state-machine and real schedule executor against the installed Prime dispatcher.
//! Audio hardware and remote services are explicit fixtures; runtime assets are the real package.
use super::*;
use crate::storage::{agent_profiles::AgentProfileId, models::ModelSettings};
use wiremock::matchers::path;

struct PrimeVoiceIo {
    capture: SyntheticVoiceIo,
    spoken: Arc<Mutex<Vec<String>>>,
}
#[async_trait::async_trait]
impl VoiceIo for PrimeVoiceIo {
    fn device(
        &self,
        pcm: SharedPcm,
        input: bool,
        output: bool,
        name: Option<String>,
        cancel: CancellationToken,
        ready: tokio::sync::oneshot::Sender<AppResult<()>>,
    ) {
        self.capture.device(pcm, input, output, name, cancel, ready);
    }
    async fn transcribe(&self, key: &str, wav: Vec<u8>, cancel: &CancellationToken) -> AppResult<String> {
        self.capture.transcribe(key, wav, cancel).await
    }
    async fn speak(&self, _: &str, text: &str, _: SharedPcm, _: &CancellationToken) -> AppResult<String> {
        self.spoken.lock().unwrap().push(text.into());
        Ok(text.into())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the immutable installed runtime on a real Windows host"]
async fn installed_prime_voice_and_explicit_schedule_preserve_profile_history_and_checkpoint_ownership() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/transcribe"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"text":"Dictated native Prime request"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            reply(json!({"role":"assistant","content":"Native Prime spoken answer"}), "stop"),
            "text/event-stream",
        ))
        .expect(2)
        .mount(&server)
        .await;
    let directory = tempfile::tempdir().unwrap();
    let db = Db::open(&directory.path().join("companion.db")).unwrap();
    db.with(|conn| {
        conversations::create_for_profile(
            conn,
            "voice-prime",
            Some("openrouter"),
            Some("openai/gpt-4o-mini"),
            None,
            AgentProfileId::Personal,
        )?;
        conversations::set_model(
            conn,
            "voice-prime",
            "openrouter",
            "openai/gpt-4o-mini",
            &ModelSettings { context_window: Some(65536), ..Default::default() },
        )?;
        Ok(())
    })
    .unwrap();
    let rt = runtime(db.clone(), &server.uri());
    rt.configure_prime_installation(
        std::env::var_os("HELIOS_PRIME_MXC_TEST_ROOT").expect("pinned runtime root").into(),
    )
    .unwrap();
    let registry = rt.voice_registry();
    let sink = Arc::new(VecSink::default());
    let spoken = Arc::new(Mutex::new(Vec::new()));
    let input = SessionInput {
        runtime: rt.clone(),
        registry: registry.clone(),
        db: db.clone(),
        profile: directory.path().into(),
        owner: "voice-prime".into(),
        window: "companion".into(),
        key: "fixture-media-only".into(),
        options: options(),
        observer: Arc::new(|_| {}),
        sink: sink.clone(),
        permit: registry.device_gate.clone().try_acquire_owned().unwrap(),
        start: registry.reserve("companion", true, true).unwrap(),
    };
    let io = Arc::new(PrimeVoiceIo {
        capture: SyntheticVoiceIo { transcription: format!("{}/transcribe", server.uri()), deny: false },
        spoken: spoken.clone(),
    });
    let id = rt
        .start_capability_job("voice", Some("voice-prime".into()), None, move |ctx| session_with(ctx, input, io))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !registry.list().iter().any(|state| state.phase == "recording") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    registry.control(&id, VoiceControl::Finish).unwrap();
    tokio::time::timeout(Duration::from_secs(60), async {
        while spoken.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(*spoken.lock().unwrap(), ["Native Prime spoken answer"]);
    assert!(sink.events().iter().any(|event| matches!(&event.payload,AgentEventPayload::RuntimeUpdated{runtime} if runtime.engine=="prime" && runtime.profile_id=="personal")));
    rt.cancel_capability_job(&id);
    let voice = finished(&rt, &id).await;
    assert_eq!(voice.status, JobStatus::Cancelled);
    assert!(registry.list().is_empty());
    assert!(registry.device_gate.clone().try_acquire_owned().is_ok());
    let first_head = db.with(|conn| conversations::head(conn, "voice-prime")).unwrap().unwrap();
    let schedule = crate::schedules::Schedule {
        id: uuid::Uuid::new_v4().to_string(),
        conversation_id: "voice-prime".into(),
        title: "Explicit native schedule".into(),
        prompt: "Scheduled continuation".into(),
        interval_minutes: 60,
        next_at: crate::storage::now_ms() - 1,
        paused: false,
        catch_up: false,
        owner_window: "main".into(),
    };
    let schedule_id = schedule.id.clone();
    crate::schedules::save(&db, schedule).unwrap();
    let job_id = crate::schedules::executor::start(db.clone(), rt.clone(), schedule_id, false, None).await.unwrap();
    let job = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let job = rt.capability_jobs().await.unwrap().into_iter().find(|job| job.id == job_id).unwrap();
            if job.status != JobStatus::Running {
                return job;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(job.status, JobStatus::Completed, "{job:?}");
    assert_eq!(crate::schedules::history(&db).unwrap()[0].status, "completed");
    db.with(|conn| {
        assert_eq!(conversations::get(conn,"voice-prime")?.profile_id,AgentProfileId::Personal);
        let history=messages::list_for_conversation(conn,"voice-prime")?;
        assert_eq!(history.len(),4);
        assert_eq!(history[2].parent_id.as_deref(),Some(first_head.as_str()));
        assert!(history[0].parts.iter().any(|part|matches!(part,MessagePart::Text{text} if text=="Dictated native Prime request")));
        assert_eq!(conn.query_row("SELECT count(*) FROM prime_runtime_sessions WHERE conversation_id='voice-prime' AND profile_id='personal' AND state='ready'",[],|row|row.get::<_,i64>(0))?,2);
        assert_eq!(conn.query_row("SELECT count(*) FROM assets",[],|row|row.get::<_,i64>(0))?,0,"raw recordings are not retained by default");
        Ok(())
    }).unwrap();
    for request in server.received_requests().await.unwrap() {
        if request.url.path() == "/v1/chat/completions" {
            assert_eq!(request.headers["authorization"], "Bearer fixture-selected-chat");
            assert!(!String::from_utf8_lossy(&request.body).contains("fixture-media-only"));
        }
    }
}
