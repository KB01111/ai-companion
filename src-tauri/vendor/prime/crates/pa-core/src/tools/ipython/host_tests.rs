use super::*;
use crate::kernel::{process::*, protocol::Request};
use std::sync::{Mutex, atomic::{AtomicUsize, Ordering}};

#[derive(Default)]
struct Provisioner { calls: Arc<AtomicUsize> }
impl IpythonKernelProvisioner for Provisioner {
    fn ensure(&self, _: Option<BootstrapProgressHandler>, _: Option<AbortSignal>) -> EnsureFuture {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { anyhow::bail!("fixture never starts a kernel") })
    }
    fn kill(&self) -> Pin<Box<dyn Future<Output=()> + Send>> { Box::pin(async {}) }
}
struct DeniedHost(Arc<Mutex<Vec<(String, serde_json::Value)>>>);
impl PythonToolHost for DeniedHost {
    fn execute(&self, id: String, params: serde_json::Value, _: Option<AbortSignal>, _: PythonExecutionBody)
        -> crate::tools::tool_definition::ExecuteFuture {
        self.0.lock().unwrap().push((id, params));
        Box::pin(async { anyhow::bail!("exact action was not approved") })
    }
}
struct RevokedReceipt;
impl KernelExecutionReceipt for RevokedReceipt {
    fn validate(&self, _: &Request) -> anyhow::Result<()> { anyhow::bail!("original run revoked") }
    fn bind(&self, _: KernelExecutionOrigin, _: &Request) -> anyhow::Result<Box<dyn KernelExecutionGuard>> {
        panic!("revoked receipt must never reach protocol admission")
    }
}
struct RevokedHost;
impl PythonToolHost for RevokedHost {
    fn execute(&self, _: String, _: serde_json::Value, _: Option<AbortSignal>, body: PythonExecutionBody)
        -> crate::tools::tool_definition::ExecuteFuture { body(Arc::new(RevokedReceipt), AbortSignal::new()) }
}

#[tokio::test]
async fn embedded_python_broker_denial_and_revocation_precede_provisioning() {
    for mode in ["missing", "denied", "revoked"] {
        let provisioner = Arc::new(Provisioner::default());
        let observed = Arc::new(Mutex::new(Vec::new()));
        let host: Option<Arc<dyn PythonToolHost>> = match mode {
            "missing" => None,
            "denied" => Some(Arc::new(DeniedHost(observed.clone()))),
            _ => Some(Arc::new(RevokedHost)),
        };
        let tool = create_ipython_tool_definition("private", IpythonToolOptions {
            provisioner: provisioner.clone(), host, ui: None, on_late_sent_agent_message: None,
        });
        let args = json!({"code":"must_not_execute()","timeout":3});
        let error = (tool.execute)("original-explicit-call", args.clone(), None, None).await.unwrap_err();
        assert_eq!(provisioner.calls.load(Ordering::SeqCst), 0, "{mode}: {error}");
        if mode == "denied" {
            assert_eq!(*observed.lock().unwrap(), vec![("original-explicit-call".into(), args)]);
        }
    }
}

struct AllowedReceipt;
impl KernelExecutionReceipt for AllowedReceipt {
    fn validate(&self, _: &Request) -> anyhow::Result<()> { Ok(()) }
    fn bind(&self, _: KernelExecutionOrigin, _: &Request) -> anyhow::Result<Box<dyn KernelExecutionGuard>> {
        panic!("signal-only fixture never starts a kernel")
    }
}
struct CancelledHost;
impl PythonToolHost for CancelledHost {
    fn execute(&self, _: String, _: serde_json::Value, _: Option<AbortSignal>, body: PythonExecutionBody)
        -> crate::tools::tool_definition::ExecuteFuture {
        let signal = AbortSignal::new();
        signal.cancel();
        body(Arc::new(AllowedReceipt), signal)
    }
}
struct SignalProbe(Arc<AtomicUsize>);
impl IpythonKernelProvisioner for SignalProbe {
    fn ensure(&self, _: Option<BootstrapProgressHandler>, signal: Option<AbortSignal>) -> EnsureFuture {
        assert!(signal.is_some_and(|signal| signal.is_cancelled()), "use the host's private scope, even when the original caller passed None");
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { anyhow::bail!("signal fixture never starts a kernel") })
    }
    fn kill(&self) -> Pin<Box<dyn Future<Output=()> + Send>> { Box::pin(async {}) }
}
#[tokio::test]
async fn host_action_cancellation_reaches_the_actual_provisioning_body() {
    let observed = Arc::new(AtomicUsize::new(0));
    let tool = create_ipython_tool_definition("private", IpythonToolOptions {
        provisioner: Arc::new(SignalProbe(observed.clone())), host: Some(Arc::new(CancelledHost)),
        ui: None, on_late_sent_agent_message: None,
    });
    let _ = (tool.execute)("original", json!({"code":"must_not_execute()"}), None, None).await;
    assert_eq!(observed.load(Ordering::SeqCst), 1);
}
