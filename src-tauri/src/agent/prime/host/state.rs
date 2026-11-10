//! State work is a bounded part of one approved Python operation, never a
//! session-wide permission. Every protocol request still consumes its own budget.
use super::*;

const MAX_STATE_BYTES: u64 = 8 * 1024 * 1024;

pub(crate) struct PythonStatePlan {
    snapshot: Request,
    restore: Option<(Request, String)>,
}
impl PythonStatePlan {
    pub(crate) fn new(
        context: &PrimeRunContext,
        snapshot: Request,
        restore: Option<(Request, String)>,
    ) -> Result<Arc<Self>> {
        match &snapshot {
            Request::Snapshot { path, manifest_path, max_bytes, max_variable_bytes, prune_oversized }
                if path != manifest_path && !prune_oversized =>
            {
                bounded(*max_bytes, *max_variable_bytes)?
            }
            _ => bail!("Python state capture requires an exact non-pruning snapshot request"),
        }
        context.check(None, Some(&snapshot))?;
        if let Some((request, hash)) = &restore {
            match request {
                Request::Restore { max_bytes, max_variable_bytes, .. } => bounded(*max_bytes, *max_variable_bytes)?,
                _ => bail!("Python state restoration requires an exact restore request"),
            }
            ensure!(
                hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
                "Invalid selected namespace hash"
            );
            context.check(None, Some(request))?;
        }
        Ok(Arc::new(Self { snapshot, restore }))
    }
    pub(crate) fn approval(&self) -> Value {
        serde_json::json!({
            "policy":"mxc-python-state-v1", "snapshot":self.snapshot.to_json(),
            "restore":self.restore.as_ref().map(|(request,_)| request.to_json()),
            "restoreSha256":self.restore.as_ref().map(|(_,hash)| hash),
            "maximumStateOperations":2,"hostOperations":[],
        })
    }
    pub(crate) fn snapshot(&self) -> &Request {
        &self.snapshot
    }
    pub(crate) fn restore(&self) -> Option<&Request> {
        self.restore.as_ref().map(|(request, _)| request)
    }
}
fn bounded(total: u64, variable: u64) -> Result<()> {
    ensure!(
        (1..=MAX_STATE_BYTES).contains(&total) && (1..=total).contains(&variable),
        "Python state exceeds its bounded execution policy"
    );
    Ok(())
}

#[derive(Default)]
struct Progress {
    restore_retired: AtomicBool,
    restored: AtomicBool,
    executed: AtomicBool,
}
pub(crate) struct ApprovedPythonOperation {
    owner: HostAuthority,
    call: String,
    execute: Request,
    plan: Arc<PythonStatePlan>,
    cancel: CancellationToken,
    progress: Arc<Progress>,
    execute_issued: AtomicBool,
    restore_issued: AtomicBool,
    snapshot_issued: AtomicBool,
}
impl Drop for ApprovedPythonOperation {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
impl HostAuthority {
    /// Only the broker's revalidated execution body may create this capability.
    pub(crate) fn approved_python_operation(
        &self,
        call: &str,
        code: &str,
        plan: Arc<PythonStatePlan>,
        cancel: CancellationToken,
    ) -> Result<ApprovedPythonOperation> {
        ensure!(
            !call.is_empty() && call.len() <= 200 && !call.chars().any(char::is_control),
            "Invalid originating Python call ID"
        );
        self.context.check(None, None)?;
        ensure!(!cancel.is_cancelled(), "Originating Python operation was cancelled");
        self.context.check(None, Some(&plan.snapshot))?;
        if let Some((request, _)) = &plan.restore {
            self.context.check(None, Some(request))?;
        }
        let mut claimed = self.origins.claimed_calls.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        ensure!(
            claimed.len() < 256 && claimed.insert(call.into()),
            "Originating Python call was replayed or its ledger is full"
        );
        Ok(ApprovedPythonOperation {
            owner: self.clone(),
            call: call.into(),
            execute: Request::Execute { code: code.into() },
            plan,
            cancel: cancel.child_token(),
            progress: Arc::new(Progress::default()),
            execute_issued: AtomicBool::new(false),
            restore_issued: AtomicBool::new(false),
            snapshot_issued: AtomicBool::new(false),
        })
    }
}
impl ApprovedPythonOperation {
    /// The adapter calls this only after rejecting partial/failed restoration.
    pub(crate) fn restoration_succeeded(&self) -> Result<()> {
        ensure!(
            !self.cancel.is_cancelled() && self.progress.restore_retired.load(Ordering::SeqCst),
            "The approved restoration has not retired its original guard"
        );
        self.progress.restored.store(true, Ordering::SeqCst);
        Ok(())
    }
    pub(crate) fn execute_receipt(&self) -> Result<Arc<dyn KernelExecutionReceipt>> {
        ensure!(
            self.plan.restore.is_none() || self.progress.restored.load(Ordering::SeqCst),
            "The exact selected namespace has not finished restoring"
        );
        ensure!(!self.execute_issued.swap(true, Ordering::SeqCst), "Python execute permission was already issued");
        self.receipt(&self.execute, self.owner.operations.clone(), Witness::Execute)
    }
    pub(crate) fn restore_receipt(&self) -> Result<Arc<dyn KernelExecutionReceipt>> {
        ensure!(!self.execute_issued.load(Ordering::SeqCst), "Restoration cannot follow Python execution");
        let request = self.plan.restore().ok_or_else(|| anyhow::anyhow!("No namespace restoration was approved"))?;
        ensure!(!self.restore_issued.swap(true, Ordering::SeqCst), "Python restore permission was already issued");
        self.receipt(request, Arc::new(HashSet::new()), Witness::Restore)
    }
    pub(crate) fn snapshot_receipt(&self) -> Result<Arc<dyn KernelExecutionReceipt>> {
        ensure!(self.progress.executed.load(Ordering::SeqCst), "Python execution has not retired its original guard");
        ensure!(!self.snapshot_issued.swap(true, Ordering::SeqCst), "Python snapshot permission was already issued");
        self.receipt(self.plan.snapshot(), Arc::new(HashSet::new()), Witness::Snapshot)
    }
    fn receipt(
        &self,
        request: &Request,
        operations: Arc<HashSet<String>>,
        kind: Witness,
    ) -> Result<Arc<dyn KernelExecutionReceipt>> {
        ensure!(!self.cancel.is_cancelled(), "Originating Python operation ended");
        let inner = self.owner.issue(self.call.clone(), request, operations, self.cancel.clone())?;
        Ok(Arc::new(WitnessReceipt { inner, progress: self.progress.clone(), kind }))
    }
}
#[derive(Clone, Copy)]
enum Witness {
    Execute,
    Restore,
    Snapshot,
}
struct WitnessReceipt {
    inner: Arc<dyn KernelExecutionReceipt>,
    progress: Arc<Progress>,
    kind: Witness,
}
impl KernelExecutionReceipt for WitnessReceipt {
    fn validate(&self, request: &Request) -> Result<()> {
        self.inner.validate(request)
    }
    fn bind(&self, origin: KernelExecutionOrigin, request: &Request) -> Result<Box<dyn KernelExecutionGuard>> {
        let inner = self.inner.bind(origin, request)?;
        Ok(Box::new(WitnessGuard { inner: Some(inner), progress: self.progress.clone(), kind: self.kind }))
    }
}
struct WitnessGuard {
    inner: Option<Box<dyn KernelExecutionGuard>>,
    progress: Arc<Progress>,
    kind: Witness,
}
impl KernelExecutionGuard for WitnessGuard {}
impl Drop for WitnessGuard {
    fn drop(&mut self) {
        drop(self.inner.take());
        match self.kind {
            Witness::Execute => self.progress.executed.store(true, Ordering::SeqCst),
            Witness::Restore => self.progress.restore_retired.store(true, Ordering::SeqCst),
            Witness::Snapshot => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn origin(execution: &str) -> KernelExecutionOrigin {
        KernelExecutionOrigin {
            process: pa_core::kernel::process::KernelProcessIdentity {
                generation: 1,
                nonce: "state-owned-process".into(),
            },
            execution_id: execution.into(),
        }
    }
    fn host_request(execution: &str) -> KernelHostRequestContext {
        KernelHostRequestContext {
            process: origin(execution).process,
            execution_id: Some(execution.into()),
            request_id: format!("request-{execution}"),
        }
    }
    fn plan(context: &PrimeRunContext, restore: bool) -> Arc<PythonStatePlan> {
        PythonStatePlan::new(
            context,
            Request::Snapshot {
                path: context.scratch().join("snapshot.dill").to_string_lossy().into(),
                manifest_path: context.scratch().join("snapshot.json").to_string_lossy().into(),
                max_bytes: MAX_STATE_BYTES,
                max_variable_bytes: MAX_STATE_BYTES,
                prune_oversized: false,
            },
            restore.then(|| {
                (
                    Request::Restore {
                        path: context.scratch().join("restore.dill").to_string_lossy().into(),
                        max_bytes: MAX_STATE_BYTES,
                        max_variable_bytes: MAX_STATE_BYTES,
                    },
                    "a".repeat(64),
                )
            }),
        )
        .unwrap()
    }
    #[test]
    fn state_receipts_keep_original_cancellation_empty_host_grants_and_strict_order() {
        let (_assets, _scratch, context, host) =
            super::super::super::host_tests::owner(ExecutionBudget::new("budget".into(), 8), false);
        let plan = plan(&context, true);
        let cancel = CancellationToken::new();
        let operation =
            host.approved_python_operation("python-action", "counter += 1", plan.clone(), cancel.clone()).unwrap();
        assert!(host.after_broker_approval("python-action", "counter += 1", CancellationToken::new()).is_err());
        assert!(
            host.receipt(KernelSystemOperation::Snapshot, plan.snapshot()).is_err(),
            "Per-call state admission must never enable ambient state permissions"
        );
        assert!(operation.execute_receipt().is_err());
        assert!(operation.snapshot_receipt().is_err());
        let restore = operation.restore_receipt().unwrap();
        let restore_guard = restore.bind(origin("restore"), plan.restore().unwrap()).unwrap();
        assert!(host.authorize_lease(&host_request("restore"), &serde_json::json!({"type":"helios.tool"})).is_err());
        assert!(operation.restoration_succeeded().is_err());
        drop(restore_guard);
        assert!(operation.execute_receipt().is_err(), "A retired failed restore must not authorize execution");
        operation.restoration_succeeded().unwrap();
        let execute = operation.execute_receipt().unwrap();
        let execute_request = Request::Execute { code: "counter += 1".into() };
        let execute_guard = execute.bind(origin("execute"), &execute_request).unwrap();
        let old_lease = host
            .authorize_lease(&host_request("execute"), &serde_json::json!({"type":"helios.tool"}))
            .unwrap()
            .unwrap();
        assert!(operation.snapshot_receipt().is_err());
        drop(execute_guard);
        assert!(old_lease.check().is_err(), "Checkpointing must not extend Execute host permissions");
        let snapshot = operation.snapshot_receipt().unwrap();
        let snapshot_guard = snapshot.bind(origin("snapshot"), plan.snapshot()).unwrap();
        assert!(host.authorize_lease(&host_request("snapshot"), &serde_json::json!({"type":"helios.tool"})).is_err());
        assert!(operation.snapshot_receipt().is_err());
        drop(snapshot_guard);
        cancel.cancel();
        assert!(snapshot.validate(plan.snapshot()).is_err());
        assert!(context.check(None, None).is_ok(), "Cancelling one action must not manufacture a different run lease");
    }
    #[test]
    fn ending_approved_action_revokes_unspent_state_receipts_and_state_consumes_shared_budget() {
        let (_assets, _scratch, context, host) =
            super::super::super::host_tests::owner(ExecutionBudget::new("budget".into(), 2), false);
        let plan = plan(&context, false);
        let operation =
            host.approved_python_operation("capture", "value=1", plan.clone(), CancellationToken::new()).unwrap();
        assert!(operation.restore_receipt().is_err());
        let execute = operation.execute_receipt().unwrap();
        drop(execute.bind(origin("execute"), &Request::Execute { code: "value=1".into() }).unwrap());
        let snapshot = operation.snapshot_receipt().unwrap();
        drop(snapshot.bind(origin("snapshot"), plan.snapshot()).unwrap());
        assert!(snapshot.bind(origin("replay"), plan.snapshot()).is_err());
        let another = host.after_broker_approval("another", "value=2", CancellationToken::new()).unwrap();
        assert!(another.bind(origin("over-budget"), &Request::Execute { code: "value=2".into() }).is_err());
        drop(operation);
        assert!(snapshot.validate(plan.snapshot()).is_err());
        assert!(context.check(None, None).is_ok());
    }
    #[test]
    fn state_policy_rejects_unbounded_pruning_and_foreign_paths() {
        let (_assets, scratch, context, _host) =
            super::super::super::host_tests::owner(ExecutionBudget::new("budget".into(), 8), false);
        let request = |path: std::path::PathBuf, bytes: u64, prune| Request::Snapshot {
            path: path.to_string_lossy().into(),
            manifest_path: scratch.path().join("manifest.json").to_string_lossy().into(),
            max_bytes: bytes,
            max_variable_bytes: bytes,
            prune_oversized: prune,
        };
        assert!(PythonStatePlan::new(
            &context,
            request(scratch.path().join("state.dill"), MAX_STATE_BYTES + 1, false),
            None
        )
        .is_err());
        assert!(PythonStatePlan::new(
            &context,
            request(scratch.path().join("state.dill"), MAX_STATE_BYTES, true),
            None
        )
        .is_err());
        let outside = tempfile::tempdir().unwrap();
        assert!(PythonStatePlan::new(
            &context,
            request(outside.path().join("state.dill"), MAX_STATE_BYTES, false),
            None
        )
        .is_err());
    }
}
