//! Locations and result shapes for the kernel's persisted user namespace, revived on session
//! resume. Snapshotting is best-effort and per-variable: a single unpicklable object is skipped and
//! reported, never aborting the whole snapshot.

use std::path::{Path, PathBuf};

/// Host state requests never inherit the standalone 256 MiB snapshot allowance.
pub const HOST_STATE_MAX_BYTES: u64 = 8 * 1024 * 1024;
/// Absolute deadline includes queueing and, for startup restoration, the entire boot.
pub const HOST_STATE_MAX_DURATION: std::time::Duration = std::time::Duration::from_secs(60);

/// One non-replayable state operation supplied inside an approved host call.
/// This is deliberately neither Clone nor deserializable. The host's receipt must bind the
/// exact request, reject replay and carry no arbitrary host-tool/model operations. Paths are
/// still checked by the mandatory launcher against its immutable private-directory authority.
pub struct HostStateOperation {
    pub(crate) request: crate::kernel::protocol::Request,
    pub(crate) receipt: std::sync::Arc<dyn crate::kernel::process::KernelExecutionReceipt>,
    pub(crate) signal: crate::kernel::cancellation::AbortSignal,
    pub(crate) deadline: tokio::time::Instant,
}
impl HostStateOperation {
    pub fn new(
        request: crate::kernel::protocol::Request,
        receipt: std::sync::Arc<dyn crate::kernel::process::KernelExecutionReceipt>,
        signal: crate::kernel::cancellation::AbortSignal,
        deadline: tokio::time::Instant,
    ) -> anyhow::Result<Self> {
        use crate::kernel::protocol::Request;
        let (path, manifest, max_bytes, max_variable_bytes) = match &request {
            Request::Snapshot { path, manifest_path, max_bytes, max_variable_bytes, prune_oversized: false } =>
                (path, Some(manifest_path), *max_bytes, *max_variable_bytes),
            Request::Restore { path, max_bytes, max_variable_bytes } => (path, None, *max_bytes, *max_variable_bytes),
            _ => anyhow::bail!("Host state admission requires a non-pruning snapshot or restore request"),
        };
        anyhow::ensure!(max_bytes > 0 && max_bytes <= HOST_STATE_MAX_BYTES
            && max_variable_bytes > 0 && max_variable_bytes <= max_bytes, "Host state byte limits exceed 8 MiB");
        for path in std::iter::once(path).chain(manifest) {
            anyhow::ensure!(!path.is_empty() && path.len() <= 32767 && !path.chars().any(char::is_control)
                && Path::new(path).is_absolute()
                && !Path::new(path).components().any(|part| matches!(part, std::path::Component::ParentDir | std::path::Component::CurDir)),
                "Host state paths must be normalized absolute private paths");
        }
        anyhow::ensure!(manifest.is_none_or(|manifest| !path.eq_ignore_ascii_case(manifest)),
            "Host snapshot payload and manifest must have distinct paths");
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        anyhow::ensure!(!remaining.is_zero() && remaining <= HOST_STATE_MAX_DURATION,
            "Host state requires a current deadline no more than 60 seconds away");
        let operation = Self {
            request, receipt,
            // Dropping a startup waiter cancels only this operation, never its source token.
            signal: crate::kernel::cancellation::AbortSignal::from_token(signal.token().child_token()),
            deadline,
        };
        operation.check()?;
        Ok(operation)
    }
    #[must_use]
    pub fn request(&self) -> &crate::kernel::protocol::Request { &self.request }
    #[must_use]
    pub fn signal(&self) -> &crate::kernel::cancellation::AbortSignal { &self.signal }
    #[must_use]
    pub fn deadline(&self) -> tokio::time::Instant { self.deadline }
    pub(crate) fn check(&self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.signal.is_aborted(), "Host state execution was cancelled");
        anyhow::ensure!(tokio::time::Instant::now() < self.deadline, "Host state execution deadline expired");
        self.receipt.validate(&self.request)
    }
}

/// Default ceiling on a snapshot payload. Over-cap variables are skipped + reported.
pub const DEFAULT_SNAPSHOT_MAX_BYTES: u64 = 256 * 1024 * 1024;
/// Default ceiling for one serialized variable.
pub const DEFAULT_SNAPSHOT_MAX_VARIABLE_BYTES: u64 = 16 * 1024 * 1024;

const KERNEL_STATE_BASENAME: &str = "kernel-state";

/// One name that could not be serialized, with a short reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotSkip {
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnapshotResult {
    /// Top-level names successfully serialized into the payload.
    pub saved: Vec<String>,
    /// Names that could not be serialized, with a short reason.
    pub skipped: Vec<SnapshotSkip>,
    /// Oversized live variables removed by an explicit compaction snapshot.
    pub pruned: Option<Vec<String>>,
    /// Payload size on disk, in bytes.
    pub bytes: u64,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestoreResult {
    /// Names successfully revived into the kernel namespace.
    pub restored: Vec<String>,
    /// Names present in the snapshot that failed to revive, with a short reason.
    pub failed: Vec<SnapshotSkip>,
    pub path: PathBuf,
}

/// Absolute path to the dill payload within a session's artifact directory.
pub fn snapshot_path_in(artifact_dir: impl AsRef<Path>) -> PathBuf {
    artifact_dir
        .as_ref()
        .join(format!("{KERNEL_STATE_BASENAME}.dill"))
}

/// Absolute path to the JSON manifest within a session's artifact directory.
pub fn manifest_path_in(artifact_dir: impl AsRef<Path>) -> PathBuf {
    artifact_dir
        .as_ref()
        .join(format!("{KERNEL_STATE_BASENAME}.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_match_ts_layout() {
        assert_eq!(
            snapshot_path_in("/tmp/art"),
            PathBuf::from("/tmp/art/kernel-state.dill")
        );
        assert_eq!(
            manifest_path_in("/tmp/art"),
            PathBuf::from("/tmp/art/kernel-state.json")
        );
    }
}
