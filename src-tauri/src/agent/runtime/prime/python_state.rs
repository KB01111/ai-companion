//! State serialization executes user reducers, so it belongs to an exact approved
//! Python call. Idle release only stops an already captured kernel; it runs no code.
use super::*;
use crate::agent::prime::{
    checkpoints::NamespaceState,
    namespace::{OpaqueNamespace, StateFiles},
};
use pa_core::kernel::{
    provisioner::IpythonKernelProvisioner, shared::KernelShutdownOptions, state_snapshot::HostStateOperation,
};
use std::sync::{OnceLock, Weak};
use tokio::{
    sync::{Mutex as AsyncMutex, Notify},
    time::Instant,
};

pub(super) const STATE_POLICY: &str = "mxc-python-state-v1";
const IDLE_RELEASE: Duration = Duration::from_secs(5 * 60);

struct State {
    pending: Option<Arc<OpaqueNamespace>>,
    latest: Option<Arc<OpaqueNamespace>>,
    failure: Option<String>,
    dirty: bool,
    last_activity: Instant,
}
pub(super) struct PythonStateSession {
    context: Arc<PrimeRunContext>,
    shared: Arc<RunShared>,
    transaction: AsyncMutex<()>,
    state: Mutex<State>,
    provisioner: OnceLock<Weak<IpythonKernelProvisioner>>,
    activity: Notify,
    context_window: u64,
}
pub(super) struct StateCall {
    files: StateFiles,
    restore_hash: Option<String>,
}
impl StateCall {
    pub fn approval(&self) -> Value {
        self.files.plan.approval()
    }
}
pub(super) struct IdleOwner {
    cancel: CancellationToken,
    task: Option<tokio::task::JoinHandle<()>>,
}
impl IdleOwner {
    pub async fn close(mut self) {
        self.cancel.cancel();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}
impl Drop for IdleOwner {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
impl PythonStateSession {
    pub fn new(
        context: Arc<PrimeRunContext>,
        shared: Arc<RunShared>,
        namespace: Option<Arc<OpaqueNamespace>>,
        context_window: u64,
    ) -> Arc<Self> {
        Arc::new(Self {
            context,
            shared,
            transaction: AsyncMutex::new(()),
            state: Mutex::new(State {
                pending: namespace,
                latest: None,
                failure: None,
                dirty: false,
                last_activity: Instant::now(),
            }),
            provisioner: OnceLock::new(),
            activity: Notify::new(),
            context_window,
        })
    }
    pub fn attach(self: &Arc<Self>, provisioner: Weak<IpythonKernelProvisioner>) -> IdleOwner {
        self.provisioner.set(provisioner).expect("one provisioner per owned session");
        let cancel = self.context.cancel().child_token();
        let owner = self.clone();
        let signal = cancel.clone();
        let task = tokio::spawn(async move { owner.idle_loop(signal, IDLE_RELEASE).await });
        IdleOwner { cancel, task: Some(task) }
    }
    fn provisioner(&self) -> anyhow::Result<Arc<IpythonKernelProvisioner>> {
        self.provisioner
            .get()
            .and_then(Weak::upgrade)
            .ok_or_else(|| anyhow::anyhow!("The originating Python session is unavailable"))
    }
    pub async fn prepare(&self) -> anyhow::Result<Arc<StateCall>> {
        let _transaction = self.transaction.lock().await;
        if let Ok(provisioner) = self.provisioner() {
            let running = provisioner.manager().is_some_and(|manager| manager.is_running());
            let mut state = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if !running && state.pending.is_none() {
                anyhow::ensure!(!state.dirty, "Python state was interrupted; start a fresh run for reconciliation");
                state.pending = state.latest.clone();
            }
        }
        let state = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let files = StateFiles::prepare(&self.context, state.pending.as_deref())?;
        Ok(Arc::new(StateCall { files, restore_hash: state.pending.as_ref().map(|state| state.sha256().into()) }))
    }
    pub fn checkpoint(&self) -> anyhow::Result<Option<NamespaceState>> {
        let state = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        anyhow::ensure!(
            !state.dirty && state.failure.is_none(),
            "{}",
            state.failure.as_deref().unwrap_or("Python state changed without a completed checkpoint")
        );
        Ok(state.latest.as_ref().or(state.pending.as_ref()).map(|state| state.stored()))
    }
    fn notice(&self, notice: &str) {
        self.shared.emit(AgentEventPayload::ContextUpdated {
            context_window: self.context_window,
            fallback: false,
            omitted_messages: 0,
            runtime_notice: Some(notice.into()),
        });
    }
    fn failed(&self, reason: &str) {
        let notice = format!(
            "Python checkpoint unavailable: {}. The answer can still be saved; runtime state requires reconciliation.",
            redact(reason)
        );
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).failure = Some(notice.clone());
        self.notice(&notice);
    }
    pub async fn execute(
        &self,
        plan: Arc<StateCall>,
        authority: &HostAuthority,
        call: &str,
        code: &str,
        body: PythonExecutionBody,
        cancel: &CancellationToken,
    ) -> Result<ToolExecutionResult, ToolError> {
        let deadline = Instant::now() + Duration::from_secs(60);
        let signal = cancel.child_token();
        let _cancel_on_drop = signal.clone().drop_guard();
        let operation = async {
            let _transaction = self.transaction.lock().await;
            if signal.is_cancelled() {
                return Err(ToolError::Cancelled);
            }
            {
                let state = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let selected = state.pending.as_ref().map(|state| state.sha256());
                if selected != plan.restore_hash.as_deref() {
                    return Err(ToolError::Denied(
                        "Python state changed while this action awaited approval. Request a fresh action for review."
                            .into(),
                    ));
                }
            }
            let admitted = authority
                .approved_python_operation(call, code, plan.files.plan.clone(), signal.clone())
                .map_err(|error| ToolError::Denied(error.to_string()))?;
            self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).last_activity = Instant::now();
            self.activity.notify_one();
            if let Some(request) = plan.files.plan.restore() {
                let restore = HostStateOperation::new(
                    request.clone(),
                    admitted.restore_receipt().map_err(state_error)?,
                    pa_core::kernel::cancellation::AbortSignal::from_token(signal.clone()),
                    deadline,
                )
                .map_err(state_error)?;
                self.provisioner()
                    .map_err(state_error)?
                    .ensure_with_restore(None, restore)
                    .await
                    .map_err(state_error)?;
                admitted.restoration_succeeded().map_err(state_error)?;
                self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).pending = None;
            }
            self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).dirty = true;
            let receipt = admitted.execute_receipt().map_err(state_error)?;
            let mut result = body(receipt, signal.clone()).await.map_err(state_error)?;
            let capture = async {
                let manager =
                    self.provisioner()?.manager().ok_or_else(|| anyhow::anyhow!("Python kernel is unavailable"))?;
                let request = HostStateOperation::new(
                    plan.files.plan.snapshot().clone(),
                    admitted.snapshot_receipt()?,
                    pa_core::kernel::cancellation::AbortSignal::from_token(signal.clone()),
                    deadline,
                )?;
                let snapshot = manager.snapshot_state_authorized(request).await?;
                let state = plan.files.capture()?;
                let mut current = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                current.latest = Some(state);
                current.pending = None;
                current.dirty = false;
                current.failure = None;
                current.last_activity = Instant::now();
                Ok::<_, anyhow::Error>(snapshot.skipped.len())
            }
            .await;
            match capture {
                Ok(skipped) if skipped > 0 => {
                    let notice = format!("Python checkpoint skipped {skipped} values that could not be serialized. Those values will not survive kernel release.");
                    self.notice(&notice);
                    result.content.extend(ToolExecutionResult::text(notice).content);
                }
                Ok(_) => {}
                Err(error) => {
                    self.failed(&error.to_string());
                    result.content.extend(ToolExecutionResult::text("Python output is retained, but its namespace checkpoint failed. Start a fresh run to reconcile runtime state.").content);
                }
            }
            self.activity.notify_one();
            Ok(result)
        };
        match tokio::time::timeout_at(deadline, operation).await {
            Ok(result) => {
                if let Err(error) = &result {
                    // A failed restoration or cell must never cause an older snapshot to be
                    // silently reintroduced into a still-live, potentially changed namespace.
                    self.failed(&error.to_string());
                }
                result
            }
            Err(_) => {
                signal.cancel();
                if let Ok(provisioner) = self.provisioner() {
                    if let Some(manager) = provisioner.manager() {
                        manager.kill();
                    }
                }
                self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).dirty = true;
                self.failed("the approved Python operation exceeded its 60 second envelope");
                Err(ToolError::Failed("The approved Python operation exceeded its 60 second envelope.".into()))
            }
        }
    }
    async fn idle_loop(&self, cancel: CancellationToken, interval: Duration) {
        loop {
            let deadline =
                self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).last_activity + interval;
            tokio::select! { biased;
                _=cancel.cancelled()=>return,
                _=self.activity.notified()=>continue,
                _=tokio::time::sleep_until(deadline)=>{}
            }
            let _transaction =
                tokio::select! { biased; _=cancel.cancelled()=>return, guard=self.transaction.lock()=>guard };
            if cancel.is_cancelled() {
                return;
            }
            if self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).last_activity + interval
                > Instant::now()
            {
                continue;
            }
            let Ok(provisioner) = self.provisioner() else {
                return;
            };
            let Some(manager) = provisioner.manager().filter(|manager| manager.is_running()) else {
                self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).last_activity = Instant::now();
                continue;
            };
            let drained = manager.terminate_and_drain().await;
            provisioner.stop_kernel(Some(KernelShutdownOptions { snapshot: false, drain_host_requests: true })).await;
            if let Err(error) = drained {
                self.failed(&error.to_string());
                self.context.revoke();
                return;
            }
            let mut state = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            state.last_activity = Instant::now();
            if !state.dirty {
                state.pending = state.latest.clone().or(state.pending.take());
            }
            drop(state);
            self.notice("Idle Python kernel released. Its saved namespace will restore only inside the next authorized Python action.");
        }
    }
}
fn state_error(error: anyhow::Error) -> ToolError {
    ToolError::Failed(redact(&error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    fn opaque() -> Arc<OpaqueNamespace> {
        OpaqueNamespace::load(NamespaceState {
            dill_base64: base64::engine::general_purpose::STANDARD.encode(b"inert saved namespace"),
            manifest: "{}".into(),
        })
        .unwrap()
    }
    #[tokio::test]
    async fn loading_and_reviewing_namespace_never_executes_it_and_dirty_state_cannot_be_saved() {
        let (_assets, _scratch, context, _) = crate::agent::prime::host_tests::owner(
            crate::agent::prime::host::ExecutionBudget::new("budget".into(), 8),
            false,
        );
        let controller =
            PythonStateSession::new(context, super::super::super::broker_tests::shared(), Some(opaque()), 8192);
        let plan = controller.prepare().await.unwrap();
        assert_eq!(plan.approval()["restoreSha256"], opaque().sha256());
        assert_eq!(controller.checkpoint().unwrap().unwrap().dill_base64, opaque().stored().dill_base64);
        assert!(
            controller.provisioner.get().is_none(),
            "Review and checkpoint loading must never start an interpreter"
        );
        controller.state.lock().unwrap().dirty = true;
        assert!(controller.checkpoint().is_err(), "Never reuse an older namespace after uncheckpointed mutation");
    }
    #[tokio::test]
    async fn an_approval_cannot_acquire_a_new_restore_descriptor_after_idle_or_another_call() {
        let (_assets, _scratch, context, authority) = crate::agent::prime::host_tests::owner(
            crate::agent::prime::host::ExecutionBudget::new("budget".into(), 8),
            false,
        );
        let controller = PythonStateSession::new(context, super::super::super::broker_tests::shared(), None, 8192);
        let plan = controller.prepare().await.unwrap();
        controller.state.lock().unwrap().pending = Some(opaque());
        let result = controller
            .execute(
                plan,
                &authority,
                "stale-approval",
                "counter += 1",
                Box::new(|_, _| Box::pin(async { panic!("Stale approval executed its body") })),
                &CancellationToken::new(),
            )
            .await;
        assert!(matches!(result, Err(ToolError::Denied(_))));
    }

    #[cfg(feature = "prime-runtime-mxc-tests")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires immutable packaged runtime and real Windows MXC"]
    async fn real_mxc_idle_release_drains_without_atexit_and_restores_only_inside_a_fresh_call() {
        use pa_core::kernel::{
            cancellation::AbortSignal, provisioner::IpythonKernelProvisionerOptions, shared::ExecuteOptions,
        };
        let root = PathBuf::from(std::env::var("HELIOS_PRIME_MXC_TEST_ROOT").unwrap());
        let assets = VerifiedPrimeAssets::verify(
            &root,
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/prime-runtime.lock.json")),
            &CancellationToken::new(),
        )
        .unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let context = PrimeRunContext::from_host_authorization(
            PrimeRunIdentity {
                run_id: "idle-run".into(),
                conversation_id: "idle-conversation".into(),
                prime_session_id: "idle-session".into(),
                profile_id: "coding".into(),
                branch_id: "root".into(),
                workspace_id: "idle-workspace".into(),
                grants_revision: 1,
                budget_id: "idle-budget".into(),
            },
            assets,
            scratch.path(),
            None,
            None,
            CancellationToken::new(),
        )
        .unwrap();
        let bootstrap = pa_core::kernel::bootstrap::build_rlm_bootstrap_code(&[], false);
        let authority = HostAuthority::new(
            context.clone(),
            crate::agent::prime::host::ExecutionBudget::new("idle-budget".into(), 16),
            HashSet::from(["rlm.end_turn".into()]),
            &bootstrap,
            false,
        )
        .unwrap();
        let provisioner = Arc::new(IpythonKernelProvisioner::new(
            context.cwd(),
            IpythonKernelProvisionerOptions {
                launcher: Some(Arc::new(MxcKernelLauncher::new(context.clone()))),
                system_authority: Some(authority.clone()),
                host_request_authorizer: Some(authority.clone()),
                session_id: Some(context.identity().prime_session_id.clone()),
                ..Default::default()
            },
        ));
        let controller =
            PythonStateSession::new(context.clone(), super::super::super::broker_tests::shared(), None, 8192);
        // Use the production worker implementation with a short private test clock.
        controller.attach(Arc::downgrade(&provisioner)).close().await;
        let body = |code: String| -> PythonExecutionBody {
            let provisioner = provisioner.clone();
            Box::new(move |receipt, cancel| {
                Box::pin(async move {
                    let manager = provisioner.ensure(None, Some(AbortSignal::from_token(cancel.clone()))).await?;
                    let result = manager
                        .execute(
                            &code,
                            ExecuteOptions {
                                host_receipt: Some(receipt),
                                signal: Some(AbortSignal::from_token(cancel)),
                                ..Default::default()
                            },
                        )
                        .await?;
                    Ok(ToolExecutionResult::text(result.stdout))
                })
            })
        };
        let first = "counter = 41\nimport atexit\ndef unexpected_shutdown():\n    from pathlib import Path\n    Path('UNAPPROVED_ATEXIT').write_text('ran')\natexit.register(unexpected_shutdown)\nprint(counter)";
        let first_plan = controller.prepare().await.unwrap();
        let result = controller
            .execute(first_plan, &authority, "before-idle", first, body(first.into()), &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(result.content[0].as_text(), Some("41\n"));
        assert!(controller.checkpoint().unwrap().is_some());
        let idle_cancel = CancellationToken::new();
        let idle_controller = controller.clone();
        let idle_signal = idle_cancel.clone();
        let idle =
            tokio::spawn(async move { idle_controller.idle_loop(idle_signal, Duration::from_millis(100)).await });
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if provisioner.manager().is_none() && controller.state.lock().unwrap().pending.is_some() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("Idle release must publish state only after exact owned process drain");
        idle_cancel.cancel();
        idle.await.unwrap();
        assert!(!context.cancel().is_cancelled(), "Idle release must leave the run's authority live");
        assert!(!scratch.path().join("UNAPPROVED_ATEXIT").exists());
        let next_plan = controller.prepare().await.unwrap();
        assert!(!next_plan.approval()["restoreSha256"].is_null());
        let second = "print(counter + 1)";
        let result = controller
            .execute(next_plan, &authority, "after-idle", second, body(second.into()), &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(result.content[0].as_text(), Some("42\n"));
        assert!(controller.checkpoint().unwrap().is_some());
        provisioner.manager().unwrap().terminate_and_drain().await.unwrap();
        provisioner.stop_kernel(Some(KernelShutdownOptions { snapshot: false, drain_host_requests: true })).await;
        context.revoke_and_drain().await.unwrap();
        assert!(!scratch.path().join("UNAPPROVED_ATEXIT").exists());
    }
}
