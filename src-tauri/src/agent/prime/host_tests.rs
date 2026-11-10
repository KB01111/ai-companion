use super::{assets, authority, host::*, PrimeRunContext, VerifiedPrimeAssets};
use pa_core::kernel::{process::*, protocol::Request};
use serde_json::json;
use std::{collections::HashSet, sync::Arc};
use tokio_util::sync::CancellationToken;

pub(crate) fn owner(
    budget: Arc<ExecutionBudget>,
    state: bool,
) -> (tempfile::TempDir, tempfile::TempDir, Arc<PrimeRunContext>, Arc<HostAuthority>) {
    let (root, manifest) = assets::tests::fixture();
    let assets = VerifiedPrimeAssets::verify(root.path(), manifest, &CancellationToken::new()).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let context = PrimeRunContext::from_host_authorization(
        authority::tests::identity(),
        assets,
        scratch.path(),
        None,
        None,
        CancellationToken::new(),
    )
    .unwrap();
    let authority = HostAuthority::new(
        context.clone(),
        budget,
        HashSet::from(["helios.tool".into()]),
        "trusted_bootstrap()",
        state,
    )
    .unwrap();
    (root, scratch, context, authority)
}
fn origin(id: &str) -> KernelExecutionOrigin {
    KernelExecutionOrigin {
        process: KernelProcessIdentity { generation: 1, nonce: "owned-nonce".into() },
        execution_id: id.into(),
    }
}
fn host_request(execution: &str, id: &str) -> KernelHostRequestContext {
    KernelHostRequestContext {
        process: origin(execution).process,
        execution_id: Some(execution.into()),
        request_id: id.into(),
    }
}

#[test]
fn original_host_lease_cannot_borrow_a_later_execution_or_run() {
    let (_root, _scratch, context, host) = owner(ExecutionBudget::new("budget".into(), 10), false);
    let code = Request::Execute { code: "first()".into() };
    let receipt = host.after_broker_approval("tool-a", "first()", CancellationToken::new()).unwrap();
    assert!(host.after_broker_approval("tool-a", "first()", CancellationToken::new()).is_err());
    assert!(receipt.validate(&Request::Execute { code: "changed()".into() }).is_err());
    let guard = receipt.bind(origin("execution-a"), &code).unwrap();
    assert!(receipt.bind(origin("replayed"), &code).is_err());
    let first = host
        .authorize_lease(&host_request("execution-a", "request-a"), &json!({"type":"helios.tool"}))
        .unwrap()
        .unwrap();
    assert!(host.authorize_lease(&host_request("execution-a", "request-a"), &json!({"type":"helios.tool"})).is_err());
    let mut forged = host_request("execution-a", "forged");
    forged.process.nonce = "other-nonce".into();
    assert!(host.authorize_lease(&forged, &json!({"type":"helios.tool"})).is_err());
    forged.process = origin("execution-a").process;
    forged.process.generation += 1;
    assert!(host.authorize_lease(&forged, &json!({"type":"helios.tool"})).is_err());
    drop(guard);
    let next = host.after_broker_approval("tool-b", "second()", CancellationToken::new()).unwrap();
    let next_guard = next.bind(origin("execution-b"), &Request::Execute { code: "second()".into() }).unwrap();
    assert!(first.check().is_err(), "an approval waiter must lose its original execution authority");
    assert!(host.authorize_lease(&host_request("execution-a", "late"), &json!({"type":"helios.tool"})).is_err());
    let second = host
        .authorize_lease(&host_request("execution-b", "request-b"), &json!({"type":"helios.tool"}))
        .unwrap()
        .unwrap();
    context.revoke();
    let (_root2, _scratch2, _context2, new_host) = owner(ExecutionBudget::new("budget".into(), 10), false);
    let new_receipt = new_host.after_broker_approval("tool-new-run", "second()", CancellationToken::new()).unwrap();
    let _new_guard = new_receipt.bind(origin("execution-b"), &Request::Execute { code: "second()".into() }).unwrap();
    assert!(second.check().is_err(), "a later live run must not supply the old request's token");
    assert!(host.after_broker_approval("late", "second()", CancellationToken::new()).is_err());
    drop(next_guard);
}

#[test]
fn bootstrap_state_operations_and_user_calls_have_distinct_authority() {
    let (_root, scratch, _context, host) = owner(ExecutionBudget::new("budget".into(), 10), false);
    assert!(host.receipt(KernelSystemOperation::Bootstrap, &Request::Execute { code: "unapproved()".into() }).is_err());
    let bootstrap = Request::Execute { code: "trusted_bootstrap()".into() };
    let permit = host.receipt(KernelSystemOperation::Bootstrap, &bootstrap).unwrap();
    let _guard = permit.bind(origin("setup"), &bootstrap).unwrap();
    assert!(host.authorize_lease(&host_request("setup", "escalate"), &json!({"type":"helios.tool"})).is_err());
    assert!(host.authorize_lease(&host_request("setup", "unknown"), &json!({"type":"model.call"})).is_err());
    assert!(host.receipt(KernelSystemOperation::Inspect, &Request::ListNames).is_err());
    let snapshot = Request::Snapshot {
        path: scratch.path().join("state.bin").display().to_string(),
        manifest_path: scratch.path().join("state.json").display().to_string(),
        max_bytes: 1024,
        max_variable_bytes: 512,
        prune_oversized: false,
    };
    assert!(host.receipt(KernelSystemOperation::Snapshot, &snapshot).is_err());
    assert!(host.receipt(KernelSystemOperation::Bootstrap, &snapshot).is_err());
    let (_root2, scratch2, _context2, allowed) = owner(ExecutionBudget::new("budget".into(), 10), true);
    let restore = Request::Restore {
        path: scratch2.path().join("state.bin").display().to_string(),
        max_bytes: 1024,
        max_variable_bytes: 512,
    };
    let state_receipt = allowed.receipt(KernelSystemOperation::Restore, &restore).unwrap();
    let _state_guard = state_receipt.bind(origin("restore"), &restore).unwrap();
    assert!(allowed.authorize_lease(&host_request("restore", "escalate"), &json!({"type":"helios.tool"})).is_err());
}

#[test]
fn execution_allowance_is_shared_and_host_request_history_never_evicts_replay_evidence() {
    let budget = ExecutionBudget::new("budget".into(), 1);
    let (_root, _scratch, _context, host) = owner(budget.clone(), false);
    let (_root2, _scratch2, _context2, child) = owner(budget, false);
    let request = Request::Execute { code: "work()".into() };
    let receipt = host.after_broker_approval("parent", "work()", CancellationToken::new()).unwrap();
    let guard = receipt.bind(origin("parent"), &request).unwrap();
    let child_receipt = child.after_broker_approval("child", "work()", CancellationToken::new()).unwrap();
    assert!(child_receipt.bind(origin("child"), &request).is_err());
    for index in 0..512 {
        host.authorize_lease(&host_request("parent", &format!("r{index}")), &json!({"type":"helios.tool"})).unwrap();
    }
    assert!(host.authorize_lease(&host_request("parent", "overflow"), &json!({"type":"helios.tool"})).is_err());
    assert!(host.authorize_lease(&host_request("parent", "r0"), &json!({"type":"helios.tool"})).is_err());
    drop(guard);
    assert!(host.authorize_lease(&host_request("parent", "after-drop"), &json!({"type":"helios.tool"})).is_err());
}

#[test]
fn cancelling_one_tool_revokes_its_waiting_host_request_without_cancelling_the_run() {
    let (_root, _scratch, context, host) = owner(ExecutionBudget::new("budget".into(), 10), false);
    let cancel = CancellationToken::new();
    let request = Request::Execute { code: "work()".into() };
    let receipt = host.after_broker_approval("narrow-tool", "work()", cancel.clone()).unwrap();
    let _guard = receipt.bind(origin("narrow"), &request).unwrap();
    let lease =
        host.authorize_lease(&host_request("narrow", "waiting"), &json!({"type":"helios.tool"})).unwrap().unwrap();
    cancel.cancel();
    assert!(receipt.validate(&request).is_err());
    assert!(lease.check().is_err());
    assert!(host.authorize_lease(&host_request("narrow", "late"), &json!({"type":"helios.tool"})).is_err());
    assert!(context.check(None, None).is_ok());
}
