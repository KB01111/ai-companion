//! Required host process boundary. PIDs are diagnostic; only owned controls carry authority.
use super::{cancellation::AbortSignal, protocol::Request, shared::KernelSnapshotConfig};
use std::{collections::HashMap, future::Future, path::PathBuf, pin::Pin, sync::Arc};
use tokio::io::{AsyncRead, AsyncWrite};

pub type ProcessFuture<T> = Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send + 'static>>;
pub type KernelReader = Box<dyn AsyncRead + Unpin + Send>;
pub type KernelWriter = Box<dyn AsyncWrite + Unpin + Send>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KernelProcessIdentity {
    pub generation: u64,
    /// A fresh host-generated identity, never an OS PID or a model-provided value.
    pub nonce: String,
}

#[derive(Clone, Copy, Debug)]
pub struct KernelProcessExit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

pub trait KernelProcessControl: Send + Sync {
    fn identity(&self) -> &KernelProcessIdentity;
    fn diagnostic_pid(&self) -> Option<u32>;
    /// Optional owned-handle interrupt. Protocol interruption is also sent by the manager.
    fn interrupt(&self) -> anyhow::Result<()>;
    /// Synchronous, idempotent whole-tree stop, including pipe cancellation.
    fn terminate_tree(&self);
    /// Completion includes bounded pipe cleanup. Implementations retain all asset leases until then.
    fn wait(self: Arc<Self>) -> ProcessFuture<KernelProcessExit>;
}

pub struct KernelLaunchRequest {
    pub generation: u64,
    pub session_id: Option<String>,
    pub python: Option<PathBuf>,
    pub cwd: Option<PathBuf>,
    pub env: HashMap<String, String>,
    pub snapshot: Option<KernelSnapshotConfig>,
    pub signal: Option<AbortSignal>,
}

/// Dropping a launch result, including a cancelled launch future's unclaimed result, tears it down.
pub struct KernelProcess {
    pub stdin: Option<KernelWriter>,
    pub stdout: Option<KernelReader>,
    pub stderr: Option<KernelReader>,
    pub control: Arc<dyn KernelProcessControl>,
}
impl Drop for KernelProcess {
    fn drop(&mut self) {
        self.control.terminate_tree();
    }
}

pub trait KernelProcessLauncher: Send + Sync {
    /// Consult the immutable host lease on every start/reuse, immediately before execution/restore.
    fn authorize(&self, session_id: Option<&str>, request: Option<&Request>) -> anyhow::Result<()>;
    fn launch(&self, request: KernelLaunchRequest) -> ProcessFuture<KernelProcess>;
}

/// One host-admitted execution, bound before its first protocol write. Never deserialized.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KernelExecutionOrigin {
    pub process: KernelProcessIdentity,
    pub execution_id: String,
}

/// Dropping this guard retires the originating execution even when its future is abandoned.
pub trait KernelExecutionGuard: Send + Sync {}

pub trait KernelExecutionReceipt: Send + Sync {
    /// Rechecked before startup/queueing and again immediately before binding/writing.
    fn validate(&self, request: &Request) -> anyhow::Result<()>;
    /// The host must reject receipt replay and register this exact process/request pair.
    fn bind(&self, origin: KernelExecutionOrigin, request: &Request)
        -> anyhow::Result<Box<dyn KernelExecutionGuard>>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KernelSystemOperation { Bootstrap, Snapshot, Restore, Inspect }

pub trait KernelSystemAuthority: Send + Sync {
    fn receipt(&self, operation: KernelSystemOperation, request: &Request)
        -> anyhow::Result<Arc<dyn KernelExecutionReceipt>>;
}

/// Final host dispatch gate, after every handler registration. The captured execution identity
/// belongs to the request's arrival; an asynchronous request cannot borrow a later turn's lease.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KernelHostRequestContext {
    pub process: KernelProcessIdentity,
    pub execution_id: Option<String>,
    pub request_id: String,
}

/// Original host authority carried into handlers for revalidation after waits/approvals.
pub trait KernelHostLease: Send + Sync {
    fn context(&self) -> &KernelHostRequestContext;
    fn check(&self) -> anyhow::Result<()>;
}

pub trait KernelHostRequestAuthorizer: Send + Sync {
    fn authorize(
        &self,
        context: &KernelHostRequestContext,
        data: &serde_json::Value,
    ) -> anyhow::Result<()>;
    fn authorize_lease(&self, context: &KernelHostRequestContext, data: &serde_json::Value)
        -> anyhow::Result<Option<Arc<dyn KernelHostLease>>> {
        self.authorize(context, data)?;
        Ok(None)
    }
}

/// The standalone implementation is absent from an embedded-host build.
#[cfg(not(feature = "embedded-host"))]
pub(crate) mod standalone {
    use super::*;
    use std::{sync::Mutex, time::Duration};
    pub struct HostKernelLauncher;
    struct Control {
        identity: KernelProcessIdentity,
        pid: Option<u32>,
        child: Mutex<tokio::process::Child>,
    }
    impl KernelProcessControl for Control {
        fn identity(&self) -> &KernelProcessIdentity {
            &self.identity
        }
        fn diagnostic_pid(&self) -> Option<u32> {
            self.pid
        }
        fn interrupt(&self) -> anyhow::Result<()> {
            Ok(())
        }
        fn terminate_tree(&self) {
            let _ = self
                .child
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .start_kill();
        }
        fn wait(self: Arc<Self>) -> ProcessFuture<KernelProcessExit> {
            Box::pin(async move {
                loop {
                    let status = self
                        .child
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .try_wait()?;
                    if let Some(status) = status {
                        return Ok(KernelProcessExit {
                            code: status.code(),
                            #[cfg(unix)]
                            signal: crate::platform::process::termination_signal(&status),
                            #[cfg(not(unix))]
                            signal: None,
                        });
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
        }
    }
    impl KernelProcessLauncher for HostKernelLauncher {
        fn authorize(&self, _: Option<&str>, _: Option<&Request>) -> anyhow::Result<()> {
            Ok(())
        }
        fn launch(&self, request: KernelLaunchRequest) -> ProcessFuture<KernelProcess> {
            Box::pin(async move {
                let python = request
                    .python
                    .ok_or_else(|| anyhow::anyhow!("Python unresolved"))?;
                let mut command = tokio::process::Command::new(python);
                command
                    .args(["-m", "rlm.repl"])
                    .kill_on_drop(true)
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped());
                crate::platform::process::set_no_window(command.as_std_mut());
                if let Some(cwd) = request.cwd {
                    command.current_dir(cwd);
                }
                command.env_clear().envs(request.env);
                let mut child = command.spawn()?;
                let stdin = child.stdin.take().map(|p| Box::new(p) as KernelWriter);
                let stdout = child.stdout.take().map(|p| Box::new(p) as KernelReader);
                let stderr = child.stderr.take().map(|p| Box::new(p) as KernelReader);
                let control = Arc::new(Control {
                    identity: KernelProcessIdentity {
                        generation: request.generation,
                        nonce: uuid::Uuid::new_v4().to_string(),
                    },
                    pid: child.id(),
                    child: Mutex::new(child),
                });
                Ok(KernelProcess {
                    stdin,
                    stdout,
                    stderr,
                    control,
                })
            })
        }
    }
}
