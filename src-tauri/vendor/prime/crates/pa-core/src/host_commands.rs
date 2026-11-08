//! Execution-owned host command boundary. Requests carry data, never executable paths,
//! environment values, credentials or permission grants.
use crate::kernel::process::ProcessFuture;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ManagedExecutable {
    Python,
    PowerShell,
    Git,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum ManagedCommand {
    PowerShell {
        command: String,
    },
    Git {
        args: Vec<String>,
    },
    Probe {
        program: ManagedExecutable,
        args: Vec<String>,
    },
    /// Composite file/Git evidence requires the host's separate state-inspection grant.
    GitSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostCommandRequest {
    pub command: ManagedCommand,
    pub cwd: PathBuf,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostCommandOutput {
    pub status: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
    pub output_truncated: bool,
    pub error: Option<String>,
}

pub trait HostCommandRunner: Send + Sync {
    fn run(&self, request: HostCommandRequest) -> ProcessFuture<HostCommandOutput>;
    /// Snapshot/reducer authority is separate from command execution authority.
    /// A missing grant produces no subprocess and no implicit state inspection.
    fn capture_snapshot(
        &self,
        _cwd: &Path,
    ) -> ProcessFuture<Option<crate::autonomous::GitWorktreeSnapshot>> {
        Box::pin(async { Ok(None) })
    }
}

/// Explicit executable probes use the same admission path as arbitrary commands.
pub async fn probe_managed_executable(
    runner: Option<&Arc<dyn HostCommandRunner>>,
    program: ManagedExecutable,
    args: Vec<String>,
    cwd: &Path,
    timeout_ms: u64,
) -> anyhow::Result<HostCommandOutput> {
    let runner =
        runner.ok_or_else(|| anyhow::anyhow!("Embedded Prime requires a host command runner"))?;
    runner
        .run(HostCommandRequest {
            command: ManagedCommand::Probe { program, args },
            cwd: cwd.into(),
            timeout_ms,
        })
        .await
}

#[cfg(all(test, feature = "embedded-host"))]
mod tests {
    use super::*;
    use crate::autonomous::{GateCommandRunner, ShellGateRunner};
    #[tokio::test]
    async fn contained_command_legacy_paths_require_host_injection() {
        let error = ShellGateRunner::new("unused-private")
            .run_gate("must-not-run", 1)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("requires a host command runner"));
        assert!(
            probe_managed_executable(
                None,
                ManagedExecutable::Git,
                vec!["--version".into()],
                Path::new("unused"),
                1
            )
            .await
            .is_err()
        );
        assert!(
            ShellGateRunner::new("unused-private")
                .capture_snapshot()
                .await
                .is_none()
        );
    }
    struct Fixture(std::sync::Mutex<Vec<HostCommandRequest>>);
    impl HostCommandRunner for Fixture {
        fn run(&self, request: HostCommandRequest) -> ProcessFuture<HostCommandOutput> {
            self.0.lock().unwrap().push(request);
            Box::pin(async {
                Ok(HostCommandOutput {
                    status: Some(7),
                    stdout: b"actual partial\0".to_vec(),
                    stderr: b"failure".to_vec(),
                    ..Default::default()
                })
            })
        }
    }
    #[tokio::test]
    async fn contained_command_gate_and_probe_use_same_explicit_runner() {
        let fixture = Arc::new(Fixture(Default::default()));
        let host: Arc<dyn HostCommandRunner> = fixture.clone();
        let result = ShellGateRunner::with_host_runner("private", host.clone())
            .run_gate("Write-Output exact", 50)
            .await
            .unwrap();
        assert_eq!(result.status, Some(7));
        assert_eq!(result.stdout, "actual partial\0");
        let probe = probe_managed_executable(
            Some(&host),
            ManagedExecutable::Python,
            vec!["--version".into()],
            Path::new("private"),
            10,
        )
        .await
        .unwrap();
        assert_eq!(probe.status, Some(7));
        assert_eq!(fixture.0.lock().unwrap().len(), 2);
    }
}
