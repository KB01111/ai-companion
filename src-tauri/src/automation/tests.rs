use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
async fn stop_owns_pending_setup_before_grant_and_waits_for_cleanup() {
    use crate::{
        agent::{
            runtime::{jobs::CapabilityResult, AgentRuntime, RuntimeConfig},
            tools::ToolRegistry,
        },
        security::secrets::MemoryStore,
        storage::{conversations, Db},
    };
    let db = Db::open_in_memory().unwrap();
    db.with(|c| conversations::create(c, "owned", None, None, None).map(|_| ())).unwrap();
    let rt = AgentRuntime::new(
        db,
        Arc::new(MemoryStore::default()),
        Arc::new(ToolRegistry::builtin()),
        None,
        RuntimeConfig::default(),
    );
    let drained = Arc::new(AtomicUsize::new(0));
    let d = drained.clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    rt.start_capability_job("automation", Some("owned".into()), None, move |ctx| async move {
        let token = ctx.token.clone();
        ctx.owned(async move {
            let _ = tx.send(());
            token.cancelled().await;
            let _ = cancel_tx.send(());
            let _ = release_rx.await;
            tokio::time::sleep(Duration::from_millis(30)).await;
            d.store(1, Ordering::SeqCst);
            Ok(())
        })
        .await?;
        Ok(CapabilityResult::Connection { models: vec![] })
    })
    .await
    .unwrap();
    rx.await.unwrap();
    let stopping = {
        let rt = rt.clone();
        tokio::spawn(async move { rt.stop_automation("owned").await })
    };
    cancel_rx.await.unwrap();
    assert!(!stopping.is_finished());
    let rejected = rt
        .start_capability_job("automation", Some("owned".into()), None, |_| async {
            Ok(CapabilityResult::Connection { models: vec![] })
        })
        .await
        .unwrap_err();
    assert!(rejected.to_string().contains("finish stopping"));
    release_tx.send(()).unwrap();
    stopping.await.unwrap().unwrap();
    assert_eq!(drained.load(Ordering::SeqCst), 1, "Stop returned before its pending native setup drained");
    assert!(!rt.is_running("owned"));
}

#[tokio::test]
async fn temporary_close_cancels_pending_automation_before_target_and_profile_cleanup() {
    use crate::{
        agent::{
            runtime::{jobs::CapabilityResult, AgentRuntime, RuntimeConfig},
            tools::ToolRegistry,
        },
        security::secrets::MemoryStore,
        storage::Db,
    };
    let rt = AgentRuntime::new(
        Db::open_in_memory().unwrap(),
        Arc::new(MemoryStore::default()),
        Arc::new(ToolRegistry::builtin()),
        None,
        RuntimeConfig::default(),
    );
    let temporary = rt.create_temporary_conversation("main".into(), None, None).await.unwrap();
    let id = temporary.id;
    let drained = Arc::new(AtomicUsize::new(0));
    let d = drained.clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    rt.start_capability_job("automation", Some(id.clone()), None, move |ctx| async move {
        let token = ctx.token.clone();
        ctx.owned(async move {
            let _ = tx.send(());
            token.cancelled().await;
            tokio::time::sleep(Duration::from_millis(30)).await;
            d.store(1, Ordering::SeqCst);
            Ok(())
        })
        .await?;
        Ok(CapabilityResult::Connection { models: vec![] })
    })
    .await
    .unwrap();
    rx.await.unwrap();
    assert_eq!(rt.close_temporary_chats(Some("main")).await.unwrap(), vec![id.clone()]);
    assert_eq!(drained.load(Ordering::SeqCst), 1);
    assert!(!rt.automation().available(&id));
}
struct Fixture {
    revision: Arc<AtomicUsize>,
    effects: Arc<AtomicUsize>,
    closed: Arc<AtomicUsize>,
    blocked: bool,
}
struct Failing {
    closed: Arc<AtomicUsize>,
}
struct ClosingFailure {
    started: Option<tokio::sync::oneshot::Sender<()>>,
    release: Option<tokio::sync::oneshot::Receiver<()>>,
    closed: Arc<AtomicUsize>,
}
#[async_trait::async_trait]
impl Driver for ClosingFailure {
    fn browser(&self) -> bool {
        true
    }
    async fn observe(&mut self, _: &CancellationToken) -> AppResult<Observation> {
        Err(failed())
    }
    async fn act(&mut self, _: &Action, _: &Observation, _: &CancellationToken) -> AppResult<()> {
        Err(failed())
    }
    async fn close(&mut self) {
        if let Some(tx) = self.started.take() {
            let _ = tx.send(());
        }
        if let Some(rx) = self.release.take() {
            let _ = rx.await;
        }
        self.closed.fetch_add(1, Ordering::SeqCst);
    }
}
#[tokio::test]
async fn retirement_reserves_capacity_until_close_and_cannot_remove_replacement() {
    let r = Arc::new(Registry::default());
    let closed = Arc::new(AtomicUsize::new(0));
    let (tx, rx) = tokio::sync::oneshot::channel();
    let (release, wait) = tokio::sync::oneshot::channel();
    r.grant(
        "owned",
        "old".into(),
        Box::new(ClosingFailure { started: Some(tx), release: Some(wait), closed: closed.clone() }),
    )
    .await
    .unwrap();
    let old = r.slots.lock().unwrap()["owned"].clone();
    for n in 0..7 {
        r.grant(&format!("other{n}"), "other".into(), Box::new(Failing { closed: closed.clone() })).await.unwrap();
    }
    let observing = {
        let r = r.clone();
        tokio::spawn(async move { r.observe("owned", &CancellationToken::new()).await })
    };
    rx.await.unwrap();
    assert_eq!(closed.load(Ordering::SeqCst), 0);
    assert_eq!(r.view("owned").unwrap().expires_in_seconds, 0);
    assert!(r
        .grant("overlap", "overlap".into(), Box::new(Failing { closed: Arc::new(AtomicUsize::new(0)) }))
        .await
        .is_err());
    let replacing = {
        let r = r.clone();
        let closed = closed.clone();
        tokio::spawn(async move {
            r.grant(
                "owned",
                "replacement".into(),
                Box::new(Fixture {
                    revision: Arc::new(AtomicUsize::new(4)),
                    effects: Arc::new(AtomicUsize::new(0)),
                    closed,
                    blocked: false,
                }),
            )
            .await
        })
    };
    tokio::task::yield_now().await;
    assert!(!replacing.is_finished());
    release.send(()).unwrap();
    assert!(observing.await.unwrap().is_err());
    replacing.await.unwrap().unwrap();
    r.observe("owned", &CancellationToken::new()).await.unwrap();
    let pending = r.preview("owned", fill()).unwrap();
    r.retire("owned", old, true, "late old retirement").await;
    assert!(r.available("owned"));
    assert_eq!(r.view("owned").unwrap().target, "replacement");
    assert_eq!(r.approvals.state(&pending.id), Some(crate::agent::permissions::ApprovalState::Pending));
    r.drain(None).await;
}
#[tokio::test]
async fn retired_history_is_bounded_and_profile_drain_clears_it() {
    let r = Registry::default();
    let closed = Arc::new(AtomicUsize::new(0));
    for n in 0..20 {
        let owner = format!("history{n}");
        r.grant(&owner, "owned".into(), Box::new(Failing { closed: closed.clone() })).await.unwrap();
        assert!(r.observe(&owner, &CancellationToken::new()).await.is_err());
    }
    assert_eq!(r.slots.lock().unwrap().len(), 0);
    assert_eq!(r.retired.lock().unwrap().len(), 16);
    r.drain(None).await;
    assert!(r.retired.lock().unwrap().is_empty());
}
#[async_trait::async_trait]
impl Driver for Failing {
    fn browser(&self) -> bool {
        true
    }
    async fn observe(&mut self, _: &CancellationToken) -> AppResult<Observation> {
        Err(failed())
    }
    async fn act(&mut self, _: &Action, _: &Observation, _: &CancellationToken) -> AppResult<()> {
        Err(failed())
    }
    async fn close(&mut self) {
        self.closed.fetch_add(1, Ordering::SeqCst);
    }
}
#[tokio::test]
async fn eight_failed_slots_release_capacity_and_keep_bounded_owner_history() {
    let r = Registry::default();
    let closed = Arc::new(AtomicUsize::new(0));
    for n in 0..8 {
        let owner = format!("failed{n}");
        r.grant(&owner, "owned failed target".into(), Box::new(Failing { closed: closed.clone() })).await.unwrap();
        assert!(r.observe(&owner, &CancellationToken::new()).await.is_err());
    }
    assert_eq!(closed.load(Ordering::SeqCst), 8);
    r.grant("new", "new".into(), Box::new(Failing { closed }))
        .await
        .expect("Closed failed slots must not consume live capacity");
    assert_eq!(r.view("failed0").unwrap().expires_in_seconds, 0);
    r.drain(None).await;
    assert!(r.view("failed0").is_none());
}
#[tokio::test(start_paused = true)]
async fn eight_expired_slots_release_capacity_and_pending_approvals() {
    let r = Registry::default();
    let closed = Arc::new(AtomicUsize::new(0));
    for n in 0..8 {
        r.grant(
            &format!("expired{n}"),
            "owned".into(),
            Box::new(Fixture {
                revision: Arc::new(AtomicUsize::new(0)),
                effects: Arc::new(AtomicUsize::new(0)),
                closed: closed.clone(),
                blocked: false,
            }),
        )
        .await
        .unwrap();
    }
    r.observe("expired0", &CancellationToken::new()).await.unwrap();
    let pending = r.preview("expired0", fill()).unwrap();
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_secs(901)).await;
    for _ in 0..32 {
        tokio::task::yield_now().await;
    }
    assert_eq!(closed.load(Ordering::SeqCst), 8);
    r.grant("new", "new".into(), Box::new(Failing { closed }))
        .await
        .expect("Closed expired slots must not consume capacity");
    assert!(r.approvals.state(&pending.id).is_none());
    assert_eq!(r.view("expired0").unwrap().expires_in_seconds, 0);
    r.drain(None).await;
}
#[async_trait::async_trait]
impl Driver for Fixture {
    fn browser(&self) -> bool {
        true
    }
    async fn observe(&mut self, token: &CancellationToken) -> AppResult<Observation> {
        if self.blocked {
            token.cancelled().await;
            tokio::time::sleep(Duration::from_millis(30)).await;
            return Err(failed());
        }
        Ok(Observation {
            revision: self.revision.load(Ordering::SeqCst).to_string(),
            location: "https://example.com/".into(),
            elements: vec![Element {
                id: "1".into(),
                role: "input".into(),
                label: "Document title".into(),
                editable: true,
            }],
            screenshot: Some("LOCAL_ONLY_PIXEL".into()),
        })
    }
    async fn act(&mut self, _: &Action, _: &Observation, token: &CancellationToken) -> AppResult<()> {
        if token.is_cancelled() {
            return Err(failed());
        }
        self.effects.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn close(&mut self) {
        self.closed.fetch_add(1, Ordering::SeqCst);
    }
}
async fn fixture() -> (Arc<Registry>, Arc<AtomicUsize>, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let r = Arc::new(Registry::default());
    let revision = Arc::new(AtomicUsize::new(1));
    let effects = Arc::new(AtomicUsize::new(0));
    let closed = Arc::new(AtomicUsize::new(0));
    r.grant(
        "owned",
        "selected target".into(),
        Box::new(Fixture {
            revision: revision.clone(),
            effects: effects.clone(),
            closed: closed.clone(),
            blocked: false,
        }),
    )
    .await
    .unwrap();
    r.observe("owned", &CancellationToken::new()).await.unwrap();
    (r, revision, effects, closed)
}
fn fill() -> Action {
    Action::Fill { element: "1".into(), text: "New title".into() }
}
#[tokio::test]
async fn rejected_target_capacity_drains_the_unadmitted_provider() {
    let r = Registry::default();
    let closed = Arc::new(AtomicUsize::new(0));
    for n in 0..9 {
        let result = r
            .grant(
                &format!("owner{n}"),
                "owned".into(),
                Box::new(Fixture {
                    revision: Arc::new(AtomicUsize::new(0)),
                    effects: Arc::new(AtomicUsize::new(0)),
                    closed: closed.clone(),
                    blocked: false,
                }),
            )
            .await;
        if n < 8 {
            result.unwrap()
        } else {
            assert!(result.is_err());
        }
    }
    assert_eq!(closed.load(Ordering::SeqCst), 1, "Capacity rejection must await actual cleanup");
    r.drain(None).await;
}
#[tokio::test]
async fn exact_direct_action_requires_binding_consumes_once_and_reobserves() {
    let (r, _, effects, _) = fixture().await;
    let p = r.preview("owned", fill()).unwrap();
    assert_eq!(effects.load(Ordering::SeqCst), 0);
    assert!(r.decide("other", &p.id, &p.hash, true, &CancellationToken::new()).await.is_err());
    assert!(r.decide("owned", &p.id, "wrong", true, &CancellationToken::new()).await.is_err());
    r.decide("owned", &p.id, &p.hash, true, &CancellationToken::new()).await.unwrap();
    assert_eq!(effects.load(Ordering::SeqCst), 1);
    assert!(r.view("owned").unwrap().history.iter().any(|s| s.contains("reobserved")));
    assert!(r.decide("owned", &p.id, &p.hash, true, &CancellationToken::new()).await.is_err());
    assert_eq!(effects.load(Ordering::SeqCst), 1);
}
#[tokio::test]
async fn changed_observation_revoke_and_cancel_never_reach_effect() {
    let (r, revision, effects, closed) = fixture().await;
    let (p, _) = r.prepare("owned", fill()).unwrap();
    revision.store(2, Ordering::SeqCst);
    assert!(r.execute("owned", &p, &CancellationToken::new()).await.is_err());
    assert_eq!(effects.load(Ordering::SeqCst), 0);
    assert_eq!(closed.load(Ordering::SeqCst), 1);
    let (r, _, effects, _) = fixture().await;
    let (p, _) = r.prepare("owned", fill()).unwrap();
    r.drain(Some("owned")).await;
    assert!(r.execute("owned", &p, &CancellationToken::new()).await.is_err());
    assert_eq!(effects.load(Ordering::SeqCst), 0);
    let (r, _, effects, closed) = fixture().await;
    let (p, _) = r.prepare("owned", fill()).unwrap();
    let token = CancellationToken::new();
    token.cancel();
    assert!(r.execute("owned", &p, &token).await.is_err());
    assert_eq!(effects.load(Ordering::SeqCst), 0);
    assert_eq!(closed.load(Ordering::SeqCst), 1);
}
#[tokio::test]
async fn stop_waits_for_actual_provider_drain_and_removes_authority() {
    let r = Arc::new(Registry::default());
    let closed = Arc::new(AtomicUsize::new(0));
    r.grant(
        "owned",
        "target".into(),
        Box::new(Fixture {
            revision: Arc::new(AtomicUsize::new(0)),
            effects: Arc::new(AtomicUsize::new(0)),
            closed: closed.clone(),
            blocked: true,
        }),
    )
    .await
    .unwrap();
    let task = {
        let r = r.clone();
        tokio::spawn(async move { r.observe("owned", &CancellationToken::new()).await })
    };
    tokio::time::sleep(Duration::from_millis(5)).await;
    let start = Instant::now();
    r.drain(Some("owned")).await;
    assert!(start.elapsed() >= Duration::from_millis(25));
    assert!(task.await.unwrap().is_err());
    assert!(!r.available("owned"));
    assert!(closed.load(Ordering::SeqCst) >= 1);
}
#[tokio::test]
async fn normal_rig_tool_has_exact_approval_and_never_returns_screenshot() {
    use crate::agent::tools::{Gate, Tool, ToolContext};
    let (r, _, effects, _) = fixture().await;
    let ctx = ToolContext { workspace: None };
    let tool = crate::agent::tools::automation::AutomationTool::new(r.clone(), "owned".into(), false);
    assert_eq!(tool.spec().input_schema["type"], "object", "Provider function parameters need an object root");
    let p = tool.prepare(&json!({"action":fill()}), &ctx).await.unwrap();
    assert!(matches!(p.gate, Gate::RequireApproval(_)));
    assert_eq!(effects.load(Ordering::SeqCst), 0);
    let observe = crate::agent::tools::automation::AutomationTool::new(r, "owned".into(), true);
    let output = observe.execute(&json!({}), &ctx, &CancellationToken::new()).await.unwrap();
    assert!(output["screenshot"].is_null());
    assert!(!output.to_string().contains("LOCAL_ONLY_PIXEL"));
    assert!(tool.prepare(&json!({"type":"evaluate","script":"x"}), &ctx).await.is_err());
}
