//! Exercises the real manager state machine and pipes without invoking an ambient interpreter.
use super::*;
use crate::kernel::process::*;
use std::sync::atomic::AtomicUsize;
use tokio::io::AsyncBufReadExt;
use tokio_util::sync::CancellationToken;

fn admitted_state(path: &std::path::Path, restore: bool, deadline: tokio::time::Instant) -> crate::kernel::state_snapshot::HostStateOperation {
    let request = if restore { Request::Restore { path:path.to_string_lossy().into(),max_bytes:1024,max_variable_bytes:1024 } }
    else { Request::Snapshot {path:path.to_string_lossy().into(),manifest_path:path.with_extension("json").to_string_lossy().into(),max_bytes:1024,max_variable_bytes:1024,prune_oversized:false} };
    crate::kernel::state_snapshot::HostStateOperation::new(request,Arc::new(FixtureReceipt),crate::kernel::AbortSignal::new(),deadline).unwrap()
}

#[tokio::test]
async fn embedded_explicit_state_leaves_ambient_state_disabled_and_kills_malformed_replies() {
    let directory=tempfile::tempdir().unwrap();
    let (manager,launcher)=fixture(Behavior::StateValid);
    manager.start(KernelStartOptions::default()).await.unwrap();
    let result=manager.snapshot_state_authorized(admitted_state(&directory.path().join("state.dill"),false,tokio::time::Instant::now()+Duration::from_secs(2))).await.unwrap();
    assert_eq!(result.saved,["persisted"]);
    assert!(manager.snapshot_state().await.is_none(),"Explicit admission must not turn on ambient snapshots");
    assert_eq!(lock(&launcher.requests).iter().filter(|request|request["type"]=="snapshot").count(),1);
    manager.kill();
    let (malformed,launcher)=fixture(Behavior::Normal);
    malformed.start(KernelStartOptions::default()).await.unwrap();
    assert!(malformed.snapshot_state_authorized(admitted_state(&directory.path().join("bad.dill"),false,tokio::time::Instant::now()+Duration::from_secs(2))).await.is_err());
    assert!(launcher.killed.load(Ordering::SeqCst)>0,"Malformed state fields terminate their owned manager");
}

#[tokio::test]
async fn embedded_explicit_state_deadline_or_drop_stops_only_its_owned_manager() {
    let directory=tempfile::tempdir().unwrap();
    let (peer,peer_launcher)=fixture(Behavior::Normal);
    peer.start(KernelStartOptions::default()).await.unwrap();
    let (manager,launcher)=fixture(Behavior::Blocked);
    manager.start(KernelStartOptions::default()).await.unwrap();
    assert!(manager.snapshot_state_authorized(admitted_state(&directory.path().join("timeout.dill"),false,tokio::time::Instant::now()+Duration::from_millis(40))).await.is_err());
    assert!(launcher.killed.load(Ordering::SeqCst)>0);
    assert!(peer.is_running());
    assert_eq!(peer_launcher.killed.load(Ordering::SeqCst),0);
    let (manager,launcher)=fixture(Behavior::Blocked);
    manager.start(KernelStartOptions::default()).await.unwrap();
    let owned=manager.clone();
    let operation=admitted_state(&directory.path().join("abandoned.dill"),false,tokio::time::Instant::now()+Duration::from_secs(2));
    let task=tokio::spawn(async move {owned.snapshot_state_authorized(operation).await});
    tokio::time::timeout(Duration::from_secs(2),async {
        while lock(&launcher.requests).is_empty() {tokio::task::yield_now().await;}
    }).await.unwrap();
    task.abort();
    let _=task.await;
    assert!(launcher.killed.load(Ordering::SeqCst)>0);
    assert!(peer.is_running());
    peer.kill();
}

#[tokio::test]
async fn embedded_host_restore_precedes_bootstrap_and_revival_requires_fresh_admission() {
    use crate::kernel::provisioner::{IpythonKernelProvisioner,IpythonKernelProvisionerOptions};
    let directory=tempfile::tempdir().unwrap();
    let source=directory.path().join("selected.dill");
    std::fs::write(&source,[1]).unwrap();
    let (_,launcher)=fixture(Behavior::StateValid);
    let provisioner=IpythonKernelProvisioner::new(directory.path(),IpythonKernelProvisionerOptions {
        system_authority:Some(Arc::new(FixtureSystemAuthority)),launcher:Some(launcher.clone()),..Default::default()
    });
    let manager=provisioner.ensure_with_restore(None,admitted_state(&source,true,tokio::time::Instant::now()+Duration::from_secs(2))).await.unwrap();
    assert!(manager.is_running());
    let requests=lock(&launcher.requests).clone();
    assert_eq!(requests[0]["type"],"restore");
    assert_eq!(requests[1]["type"],"execute");
    assert!(provisioner.ensure_with_restore(None,admitted_state(&source,true,tokio::time::Instant::now()+Duration::from_secs(2))).await.is_err(),"A running interpreter cannot be silently retargeted to a checkpoint");
    provisioner.stop_kernel(Some(KernelShutdownOptions {snapshot:false,drain_host_requests:true})).await;
    let revived=provisioner.ensure_with_restore(None,admitted_state(&source,true,tokio::time::Instant::now()+Duration::from_secs(2))).await.unwrap();
    assert!(revived.is_running());
    assert_eq!(launcher.launches.load(Ordering::SeqCst),2);
    provisioner.kill();
}

#[tokio::test]
async fn embedded_host_state_capsule_rejects_ambient_unbounded_or_expired_requests() {
    use crate::kernel::{AbortSignal,state_snapshot::HostStateOperation};
    let directory=tempfile::tempdir().unwrap();
    let request=|bytes,prune| Request::Snapshot {
        path:directory.path().join("state.dill").to_string_lossy().into(),
        manifest_path:directory.path().join("state.json").to_string_lossy().into(),
        max_bytes:bytes,max_variable_bytes:bytes,prune_oversized:prune,
    };
    let make=|request,signal,deadline| HostStateOperation::new(request,Arc::new(FixtureReceipt),signal,deadline);
    assert!(make(request(1024,true),AbortSignal::new(),tokio::time::Instant::now()+Duration::from_secs(1)).is_err());
    assert!(make(request(8*1024*1024+1,false),AbortSignal::new(),tokio::time::Instant::now()+Duration::from_secs(1)).is_err());
    assert!(make(request(1024,false),AbortSignal::aborted(),tokio::time::Instant::now()+Duration::from_secs(1)).is_err());
    assert!(make(request(1024,false),AbortSignal::new(),tokio::time::Instant::now()).is_err());
    assert!(make(request(1024,false),AbortSignal::new(),tokio::time::Instant::now()+Duration::from_secs(61)).is_err());
    assert!(make(Request::ListNames,AbortSignal::new(),tokio::time::Instant::now()+Duration::from_secs(1)).is_err());
}

struct FixtureReceipt;
struct FixtureExecution;
struct FixtureSystemAuthority;
impl KernelSystemAuthority for FixtureSystemAuthority {
    fn receipt(&self, _: KernelSystemOperation, _: &Request) -> anyhow::Result<Arc<dyn KernelExecutionReceipt>> {
        Ok(Arc::new(FixtureReceipt))
    }
}
impl KernelExecutionGuard for FixtureExecution {}
impl KernelExecutionReceipt for FixtureReceipt {
    fn validate(&self, _: &Request) -> anyhow::Result<()> { Ok(()) }
    fn bind(&self, _: KernelExecutionOrigin, _: &Request) -> anyhow::Result<Box<dyn KernelExecutionGuard>> {
        Ok(Box::new(FixtureExecution))
    }
}
fn admitted_options() -> ExecuteOptions {
    ExecuteOptions { host_receipt: Some(Arc::new(FixtureReceipt)), ..Default::default() }
}

#[derive(Clone, Copy)]
pub(super) enum Behavior {
    Normal,
    BadFrame,
    Oversized,
    Closed,
    Blocked,
    MissingPipe,
    StaleIdentity,
    Slow,
    NearLimitAdjacent,
    StateValid,
}
pub(super) struct TestLauncher {
    behavior: Behavior,
    launches: AtomicUsize,
    killed: Arc<AtomicUsize>,
    revoked: AtomicBool,
    requests: Arc<Mutex<Vec<Value>>>,
}
struct TestControl {
    identity: KernelProcessIdentity,
    stop: CancellationToken,
    killed: Arc<AtomicUsize>,
    terminated: AtomicBool,
}
impl KernelProcessControl for TestControl {
    fn identity(&self) -> &KernelProcessIdentity {
        &self.identity
    }
    fn diagnostic_pid(&self) -> Option<u32> {
        None
    }
    fn interrupt(&self) -> anyhow::Result<()> {
        Ok(())
    }
    fn terminate_tree(&self) {
        if !self.terminated.swap(true, Ordering::SeqCst) {
            self.killed.fetch_add(1, Ordering::SeqCst);
            self.stop.cancel();
        }
    }
    fn wait(self: Arc<Self>) -> ProcessFuture<KernelProcessExit> {
        Box::pin(async move {
            self.stop.cancelled().await;
            Ok(KernelProcessExit {
                code: Some(0),
                signal: None,
            })
        })
    }
}
impl KernelProcessLauncher for TestLauncher {
    fn authorize(&self, _: Option<&str>, _: Option<&Request>) -> anyhow::Result<()> {
        if self.revoked.load(Ordering::SeqCst) {
            anyhow::bail!("lease revoked");
        }
        Ok(())
    }
    fn launch(&self, request: KernelLaunchRequest) -> ProcessFuture<KernelProcess> {
        self.launches.fetch_add(1, Ordering::SeqCst);
        let behavior = self.behavior;
        let killed = self.killed.clone();
        let requests = self.requests.clone();
        Box::pin(async move {
            if matches!(behavior, Behavior::Slow) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            let stop = CancellationToken::new();
            let control = Arc::new(TestControl {
                identity: KernelProcessIdentity {
                    generation: request.generation
                        + u64::from(matches!(behavior, Behavior::StaleIdentity)),
                    nonce: uuid::Uuid::new_v4().to_string(),
                },
                stop: stop.clone(),
                killed,
                terminated: AtomicBool::new(false),
            });
            let (input, output) = tokio::io::duplex(4096);
            let (reader, mut writer) =
                tokio::io::duplex(if matches!(behavior, Behavior::NearLimitAdjacent) {
                    MAX_PROTOCOL_LINE_BYTES * 2
                } else {
                    4096
                });
            let (stderr, stderr_writer) = tokio::io::duplex(4096);
            tokio::spawn(async move {
                let _stderr_writer = stderr_writer;
                if writer
                    .write_all(b"{\"event\":\"ready\",\"protocol\":3}\n")
                    .await
                    .is_err()
                {
                    return;
                }
                if matches!(behavior, Behavior::Closed) {
                    return;
                }
                let mut input = BufReader::new(output).lines();
                loop {
                    let line = tokio::select! { _ = stop.cancelled() => break, line = input.next_line() => line };
                    let Ok(Some(line)) = line else {
                        break;
                    };
                    let frame: Value = serde_json::from_str(&line).unwrap();
                    lock(&requests).push(frame.clone());
                    if frame["type"] == "interrupt" || frame["type"] == "host_reply" {
                        continue;
                    }
                    if frame["type"] == "shutdown" {
                        stop.cancel();
                        break;
                    }
                    if matches!(behavior, Behavior::Blocked) {
                        continue;
                    }
                    if matches!(behavior, Behavior::BadFrame) {
                        let _ = writer.write_all(b"not-json\n").await;
                        continue;
                    }
                    if matches!(behavior, Behavior::Oversized) {
                        let _ = writer
                            .write_all(&vec![b'x'; MAX_PROTOCOL_LINE_BYTES + 1])
                            .await;
                        continue;
                    }
                    let done = if matches!(behavior, Behavior::StateValid) && frame["type"] == "snapshot" {
                        json!({"event":"done","id":frame["id"],"status":"ok","saved":["persisted"],"skipped":[],"bytes":1})
                    } else if matches!(behavior, Behavior::StateValid) && frame["type"] == "restore" {
                        json!({"event":"done","id":frame["id"],"status":"ok","restored":["persisted"],"failed":[]})
                    } else { json!({"event":"done", "id":frame["id"], "status":"ok", "restored":[], "skipped":[]}) };
                    if matches!(behavior, Behavior::NearLimitAdjacent) {
                        let mut stream = json!({"event":"stdout", "id":frame["id"], "text":""});
                        let overhead = stream.to_string().len() + 1;
                        stream["text"] = json!("x".repeat(MAX_PROTOCOL_LINE_BYTES - 1 - overhead));
                        let prefix = json!({"event":"stdout","id":frame["id"],"text":"prefix"});
                        let both = format!("{prefix}\n{stream}\n{done}\n");
                        let _ = writer.write_all(both.as_bytes()).await;
                        continue;
                    }
                    if writer
                        .write_all(format!("{done}\n").as_bytes())
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            });
            Ok(KernelProcess {
                stdin: Some(Box::new(input)),
                stdout: (!matches!(behavior, Behavior::MissingPipe))
                    .then(|| Box::new(reader) as KernelReader),
                stderr: Some(Box::new(stderr)),
                control,
            })
        })
    }
}
pub(super) fn fixture(behavior: Behavior) -> (ReplKernelManager, Arc<TestLauncher>) {
    let launcher = Arc::new(TestLauncher {
        behavior,
        launches: AtomicUsize::new(0),
        killed: Arc::new(AtomicUsize::new(0)),
        revoked: AtomicBool::new(false),
        requests: Arc::new(Mutex::new(Vec::new())),
    });
    let manager = ReplKernelManager::new(KernelManagerOptions {
        system_authority: Some(Arc::new(FixtureSystemAuthority)),
        launcher: Some(launcher.clone()),
        ..Default::default()
    });
    (manager, launcher)
}

#[tokio::test]
async fn embedded_execution_origin_requires_receipt_before_launch_or_write() {
    let (manager, launcher) = fixture(Behavior::Normal);
    let result = manager.execute("must_not_execute()", ExecuteOptions::default()).await;
    manager.kill();
    assert!(result.is_err(), "missing execution receipt must fail closed");
    assert_eq!(launcher.launches.load(Ordering::SeqCst), 0);
    assert!(lock(&launcher.requests).is_empty());
}

#[tokio::test]
async fn embedded_near_limit_frame_with_adjacent_valid_frame_is_accepted() {
    let (manager, _) = fixture(Behavior::NearLimitAdjacent);
    let result = tokio::time::timeout(
        Duration::from_secs(2),
        manager.execute("1", admitted_options()),
    )
    .await
    .unwrap();
    let running = manager.is_running();
    manager.kill();
    assert!(
        result.is_ok(),
        "valid adjacent frames must not be counted as one oversized frame: {result:?}"
    );
    assert!(running);
}

#[tokio::test]
async fn embedded_restart_uses_launcher_and_retires_owned_generation() {
    let (manager, launcher) = fixture(Behavior::Normal);
    manager.start(KernelStartOptions::default()).await.unwrap();
    let first = lock(&manager.inner.child)
        .as_ref()
        .unwrap()
        .control
        .identity()
        .clone();
    manager.restart().await.unwrap();
    let second = lock(&manager.inner.child)
        .as_ref()
        .unwrap()
        .control
        .identity()
        .clone();
    assert_ne!(first, second);
    assert_eq!(launcher.launches.load(Ordering::SeqCst), 2);
    assert!(launcher.killed.load(Ordering::SeqCst) >= 1);
    manager.kill();
}
#[tokio::test]
async fn embedded_lost_pipes_and_stale_launch_ownership_fail_closed() {
    for behavior in [Behavior::MissingPipe, Behavior::StaleIdentity] {
        let (manager, launcher) = fixture(behavior);
        assert!(manager.start(KernelStartOptions::default()).await.is_err());
        assert!(launcher.killed.load(Ordering::SeqCst) >= 1);
        assert!(lock(&manager.inner.child).is_none());
    }
}
#[tokio::test]
async fn embedded_corruption_and_oversized_frames_are_terminal_without_restore_replay() {
    for behavior in [Behavior::BadFrame, Behavior::Oversized] {
        let (manager, launcher) = fixture(behavior);
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            manager.execute("1", admitted_options()),
        )
        .await
        .unwrap();
        assert!(result.is_err());
        assert!(manager.is_defunct());
        assert_eq!(launcher.launches.load(Ordering::SeqCst), 1);
        assert!(launcher.killed.load(Ordering::SeqCst) >= 1);
    }
}
#[tokio::test]
async fn embedded_closed_protocol_pipe_terminates_the_session() {
    let (manager, launcher) = fixture(Behavior::Closed);
    let _ = tokio::time::timeout(
        Duration::from_secs(2),
        manager.start(KernelStartOptions::default()),
    )
    .await
    .unwrap();
    tokio::task::yield_now().await;
    // EOF may race ready. Either start fails or the first execute must observe terminal failure.
    let _ = tokio::time::timeout(
        Duration::from_secs(2),
        manager.execute("1", admitted_options()),
    )
    .await
    .unwrap();
    assert!(manager.is_defunct());
    assert!(launcher.killed.load(Ordering::SeqCst) >= 1);
}
#[tokio::test]
async fn embedded_sync_blocked_cell_is_hard_stopped_after_interrupt_grace() {
    let (manager, launcher) = fixture(Behavior::Blocked);
    let result = tokio::time::timeout(
        Duration::from_secs(3),
        manager.execute(
            "while True: pass",
            ExecuteOptions {
                cell_timeout_ms: Some(10),
                ..admitted_options()
            },
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(result.status, ExecuteStatus::Aborted);
    assert!(manager.is_defunct());
    assert!(launcher.killed.load(Ordering::SeqCst) >= 1);
}
#[tokio::test]
async fn embedded_cancelled_start_never_publishes_the_late_process() {
    let (manager, launcher) = fixture(Behavior::Slow);
    let signal = AbortSignal::new();
    let cancellation = signal.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(10)).await;
        cancellation.abort();
    });
    assert!(manager
        .start(KernelStartOptions {
            signal: Some(signal),
            ..Default::default()
        })
        .await
        .is_err());
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(lock(&manager.inner.child).is_none());
    assert_eq!(launcher.killed.load(Ordering::SeqCst), 1);
}
#[tokio::test]
async fn embedded_restore_rechecks_lease_and_does_not_write_when_revoked() {
    let (manager, launcher) = fixture(Behavior::Normal);
    manager.start(KernelStartOptions::default()).await.unwrap();
    launcher.revoked.store(true, Ordering::SeqCst);
    let restore = Request::Restore {
        path: "private.dill".into(),
        max_bytes: 1024,
        max_variable_bytes: 1024,
    };
    assert!(manager
        .enqueue_request(
            restore,
            ExecuteOptions {
                internal: true,
                ..Default::default()
            },
            Some(100)
        )
        .await
        .is_err());
    assert!(lock(&launcher.requests).is_empty());
    manager.kill();
}

struct OriginGate {
    observed: Arc<Mutex<Vec<KernelHostRequestContext>>>,
}
struct FixtureHostLease(KernelHostRequestContext);
impl KernelHostLease for FixtureHostLease {
    fn context(&self) -> &KernelHostRequestContext { &self.0 }
    fn check(&self) -> anyhow::Result<()> { Ok(()) }
}
impl KernelHostRequestAuthorizer for OriginGate {
    fn authorize(&self, context: &KernelHostRequestContext, _: &Value) -> anyhow::Result<()> {
        lock(&self.observed).push(context.clone());
        if context.execution_id.as_deref() != Some("permitted-origin") {
            anyhow::bail!("unknown or stale origin execution");
        }
        Ok(())
    }
    fn authorize_lease(&self, context: &KernelHostRequestContext, data: &Value)
        -> anyhow::Result<Option<Arc<dyn KernelHostLease>>> {
        self.authorize(context, data)?;
        Ok(Some(Arc::new(FixtureHostLease(context.clone()))))
    }
}
#[tokio::test]
async fn embedded_final_host_guard_preserves_origin_and_runs_before_registered_handlers() {
    let (mut manager, _) = fixture(Behavior::Normal);
    let observed = Arc::new(Mutex::new(Vec::new()));
    let called = Arc::new(AtomicUsize::new(0));
    let options = &mut Arc::get_mut(&mut manager.inner).unwrap().options;
    options.host_request_authorizer = Some(Arc::new(OriginGate {
        observed: observed.clone(),
    }));
    let counter = called.clone();
    options.host_handlers.register(
        "test.action",
        crate::kernel::shared::host_handler(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            async { Ok(Value::Null) }
        }),
    );
    manager.start(KernelStartOptions::default()).await.unwrap();
    let identity = lock(&manager.inner.child)
        .as_ref()
        .unwrap()
        .control
        .identity()
        .clone();
    manager.inner.start_host_request(
        &identity,
        "old",
        Some("stale-origin".into()),
        json!({"type":"test.action"}),
    );
    manager
        .inner
        .start_host_request(&identity, "unknown", None, json!({"type":"test.action"}));
    manager.inner.start_host_request(
        &identity,
        "current",
        Some("permitted-origin".into()),
        json!({"type":"test.action"}),
    );
    tokio::time::timeout(Duration::from_secs(1), async {
        while lock(&observed).len() != 3 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(called.load(Ordering::SeqCst), 1);
    let contexts = lock(&observed);
    assert!(contexts.iter().all(|context| context.process == identity));
    assert!(contexts
        .iter()
        .any(|context| context.execution_id.is_none()));
    assert!(contexts
        .iter()
        .any(|context| context.execution_id.as_deref() == Some("stale-origin")));
    drop(contexts);
    manager.kill();
}

#[tokio::test]
async fn embedded_retired_emitter_cannot_acquire_restarted_process_identity() {
    let (mut manager, _) = fixture(Behavior::Normal);
    let observed = Arc::new(Mutex::new(Vec::new()));
    Arc::get_mut(&mut manager.inner)
        .unwrap()
        .options
        .host_request_authorizer = Some(Arc::new(OriginGate {
        observed: observed.clone(),
    }));
    manager.start(KernelStartOptions::default()).await.unwrap();
    let retired_emitter = lock(&manager.inner.child)
        .as_ref()
        .unwrap()
        .control
        .identity()
        .clone();
    manager.restart().await.unwrap();
    // A reader may have parsed an old frame before teardown and resume dispatch afterwards.
    manager.inner.handle_event_from(
        &retired_emitter,
        Event::HostRequest {
            id: "retired-source".into(),
            execution_id: Some("permitted-origin".into()),
            data: json!({"type":"test.action"}),
        },
    );
    let mut forged = retired_emitter.clone();
    forged.generation = manager.inner.current_generation();
    manager.inner.handle_event_from(
        &forged,
        Event::HostRequest {
            id: "wrong-nonce".into(),
            execution_id: Some("permitted-origin".into()),
            data: json!({"type":"test.action"}),
        },
    );
    tokio::time::sleep(Duration::from_millis(20)).await;
    manager.kill();
    assert!(lock(&observed).is_empty(), "old emitter must be rejected before admission or final authorization, never relabeled as current");
}

#[tokio::test]
async fn embedded_host_request_count_and_payload_budgets_invalidate_before_extra_dispatch() {
    for oversized_payload in [false, true] {
        let (mut manager, _) = fixture(Behavior::Normal);
        let observed = Arc::new(Mutex::new(Vec::new()));
        let options = &mut Arc::get_mut(&mut manager.inner).unwrap().options;
        options.host_request_authorizer = Some(Arc::new(OriginGate {
            observed: observed.clone(),
        }));
        options.host_handlers.register(
            "test.action",
            crate::kernel::shared::host_handler(|_| std::future::pending()),
        );
        manager.start(KernelStartOptions::default()).await.unwrap();
        let identity = lock(&manager.inner.child)
            .as_ref()
            .unwrap()
            .control
            .identity()
            .clone();
        let admitted = if oversized_payload {
            2
        } else {
            MAX_HOST_INFLIGHT
        };
        let padding = if oversized_payload {
            "x".repeat(240 * 1024)
        } else {
            String::new()
        };
        for index in 0..admitted {
            manager.inner.start_host_request(
                &identity,
                &format!("r-{index}"),
                Some("permitted-origin".into()),
                json!({"type":"test.action","padding":padding}),
            );
        }
        tokio::time::timeout(Duration::from_secs(1), async {
            while lock(&observed).len() != admitted {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        manager.inner.start_host_request(
            &identity,
            "over-limit",
            Some("permitted-origin".into()),
            json!({"type":"test.action","padding":padding}),
        );
        assert!(manager.is_defunct());
        assert_eq!(lock(&observed).len(), admitted);
        assert!(lock(&manager.inner.guarded).host_inflight.is_empty());
    }
}

#[tokio::test]
async fn embedded_provisioner_prewarm_and_lazy_ensure_share_the_required_launcher() {
    use crate::kernel::provisioner::{IpythonKernelProvisioner, IpythonKernelProvisionerOptions};
    let (_, launcher) = fixture(Behavior::Normal);
    let directory = tempfile::tempdir().unwrap();
    let provisioner = IpythonKernelProvisioner::new(
        directory.path(),
        IpythonKernelProvisionerOptions {
            system_authority: Some(Arc::new(FixtureSystemAuthority)),
            launcher: Some(launcher.clone()),
            ..Default::default()
        },
    );
    provisioner.prewarm();
    let manager = tokio::time::timeout(Duration::from_secs(2), provisioner.ensure(None, None))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(launcher.launches.load(Ordering::SeqCst), 1);
    assert!(manager.is_running());
    provisioner.kill();
    tokio::time::timeout(Duration::from_secs(2), async {
        while launcher.killed.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let (_, revoked) = fixture(Behavior::Normal);
    revoked.revoked.store(true, Ordering::SeqCst);
    let denied = IpythonKernelProvisioner::new(
        directory.path(),
        IpythonKernelProvisionerOptions {
            system_authority: Some(Arc::new(FixtureSystemAuthority)),
            launcher: Some(revoked.clone()),
            ..Default::default()
        },
    );
    denied.prewarm();
    assert!(
        tokio::time::timeout(Duration::from_secs(2), denied.ensure(None, None))
            .await
            .unwrap()
            .is_err()
    );
    assert_eq!(revoked.launches.load(Ordering::SeqCst), 0);
    denied.kill();
}

#[tokio::test]
async fn embedded_child_engine_missing_launcher_fails_before_setup_or_prewarm() {
    let directory = tempfile::tempdir().unwrap();
    let config = crate::session_engine::engine::SessionEngineConfig {
        cwd: directory.path().into(),
        agent_dir: directory.path().into(),
        rlm_depth: Some(1),
        prewarm_ipython_kernel: Some(true),
        ..Default::default()
    };
    let error = match crate::session_engine::engine::create_session(config).await {
        Ok(_) => panic!("an embedded child cannot obtain ambient authority"),
        Err(error) => error,
    };
    assert!(error
        .to_string()
        .contains("requires a host kernel launcher"));
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
}
