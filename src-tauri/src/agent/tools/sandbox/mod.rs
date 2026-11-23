//! `run_sandboxed_command`: run one command line inside a Microsoft Execution Container.
//!
//! This is deliberately not a shell tool. Every call needs the user's approval of the exact command
//! line, the command starts with a scrubbed environment (nothing is inherited from the user's
//! session, so API keys in the user's environment cannot reach the model through command output),
//! and the container policy is fixed by the app, not chosen by the model:
//!
//! * **Process container** (default): the workspace is a read-only view, the only writable folder is
//!   a per-call scratch folder that is deleted afterwards, other folders are denied, no network.
//! * **Isolation session** (opt-in): a separate Windows user session. mxc-sdk 1.0 does not accept a
//!   filesystem policy for it and requires an allow-all network policy, so it cannot see the
//!   workspace and its network is unrestricted. The approval card says so.

#[cfg(windows)]
pub mod mxc;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
    time::Duration,
};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use specta::Type;
use tokio_util::sync::CancellationToken;

use super::{
    schema_for, ApprovalPreview, Gate, PermissionLevel, Prepared, PreviewField, Tool, ToolContext, ToolError, ToolSpec,
};
use crate::{security::redact::redact, settings::SandboxBackendChoice};

pub const TOOL_NAME: &str = "run_sandboxed_command";
pub const MAX_COMMAND_CHARS: usize = 2000;
pub const DEFAULT_TIMEOUT_SECS: u64 = 30;
pub const MAX_TIMEOUT_SECS: u64 = 120;
/// Per stream. What is returned to the model is capped; the rest is read and discarded so the
/// process never blocks on a full pipe.
pub const MAX_OUTPUT_BYTES: usize = 32 * 1024;

// ---------------------------------------------------------------------------------------------
// Backend abstraction
// ---------------------------------------------------------------------------------------------

/// Everything a backend needs to run one command. Paths are absolute and already validated.
#[derive(Debug, Clone)]
pub struct SandboxJob {
    /// Analysis-only host enforcement; absent for the existing approved command tool.
    pub limits: Option<SandboxLimits>,
    pub command: String,
    pub backend: SandboxBackendChoice,
    /// Mounted read-only (process container only).
    pub workspace_root: Option<PathBuf>,
    /// Starting directory inside the workspace (process container only).
    pub working_directory: Option<PathBuf>,
    /// Writable and private to this call; the caller deletes it afterwards.
    pub scratch_dir: PathBuf,
    pub timeout: Duration,
    pub max_output_bytes: usize,
}

pub(crate) type GateRelease = Arc<dyn Fn(&Path) -> Result<(), ToolError> + Send + Sync>;
#[derive(Clone)]
pub struct SandboxLimits {
    pub readonly_paths: Vec<PathBuf>,
    pub enumerate_paths: Vec<PathBuf>,
    pub memory_bytes: usize,
    pub scratch_bytes: u64,
    pub scratch_files: usize,
    pub startup_gate: PathBuf,
    pub(crate) release_gate: Option<GateRelease>,
}
impl std::fmt::Debug for SandboxLimits {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SandboxLimits")
            .field("memory_bytes", &self.memory_bytes)
            .field("scratch_bytes", &self.scratch_bytes)
            .finish_non_exhaustive()
    }
}
impl SandboxLimits {
    pub fn analysis(runtime: &crate::analysis::runtime::VerifiedRuntime, scratch: &Path) -> Self {
        Self {
            readonly_paths: runtime.files().to_vec(),
            enumerate_paths: runtime.directories().to_vec(),
            memory_bytes: 2 * 1024 * 1024 * 1024,
            scratch_bytes: 128 * 1024 * 1024,
            scratch_files: 512,
            startup_gate: scratch.join(".limits-ready"),
            release_gate: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SandboxRun {
    /// `None` when the command was stopped for running too long.
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub stdout: Vec<u8>,
    pub stdout_truncated: bool,
    pub stderr: Vec<u8>,
    pub stderr_truncated: bool,
    pub warnings: Vec<String>,
    pub duration: Duration,
}

#[async_trait]
pub trait SandboxBackend: Send + Sync {
    /// Whether this host can run commands with `choice`.
    fn available(&self, choice: SandboxBackendChoice) -> bool;

    /// Run the job to completion. A non-zero exit code is a normal result; `Err` means the sandbox
    /// itself could not run it, or the call was cancelled (the process is stopped in that case).
    async fn run(&self, job: SandboxJob, cancel: &CancellationToken) -> Result<SandboxRun, ToolError>;
}

/// Used where mxc does not exist (non-Windows builds): nothing is available.
pub struct UnavailableBackend;

#[async_trait]
impl SandboxBackend for UnavailableBackend {
    fn available(&self, _choice: SandboxBackendChoice) -> bool {
        false
    }

    async fn run(&self, _job: SandboxJob, _cancel: &CancellationToken) -> Result<SandboxRun, ToolError> {
        Err(ToolError::Denied("Sandboxed commands are not supported on this platform.".into()))
    }
}

/// The real backend for this platform.
pub fn default_backend() -> Arc<dyn SandboxBackend> {
    #[cfg(windows)]
    {
        Arc::new(mxc::MxcBackend::detect())
    }
    #[cfg(not(windows))]
    {
        Arc::new(UnavailableBackend)
    }
}

/// Shared with the Tauri state so Settings can show what this machine supports.
#[derive(Clone)]
pub struct SandboxHandle(pub Arc<dyn SandboxBackend>);

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SandboxStatus {
    pub enabled: bool,
    pub backend: SandboxBackendChoice,
    pub process_container_available: bool,
    pub isolation_session_available: bool,
    /// Whether the assistant is offered the tool right now.
    pub active: bool,
}

impl SandboxStatus {
    pub fn new(backend: &dyn SandboxBackend, prefs: SandboxPrefs) -> Self {
        Self {
            enabled: prefs.enabled,
            backend: prefs.backend,
            process_container_available: backend.available(SandboxBackendChoice::ProcessContainer),
            isolation_session_available: backend.available(SandboxBackendChoice::IsolationSession),
            active: prefs.enabled && backend.available(prefs.backend),
        }
    }
}

/// The user's current sandbox preferences, read on every call so Settings changes apply at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SandboxPrefs {
    pub enabled: bool,
    pub backend: SandboxBackendChoice,
}

pub type PrefsFn = Arc<dyn Fn() -> SandboxPrefs + Send + Sync>;

// ---------------------------------------------------------------------------------------------
// Output decoding
// ---------------------------------------------------------------------------------------------

/// Console programs write the system's OEM code page, not UTF-8. Prefer UTF-8 when the bytes are
/// valid (including a character cut off by the output cap), otherwise decode as the OEM page so
/// messages in the user's language stay readable.
pub fn decode_console(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(e) if e.error_len().is_none() => String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned(),
        Err(_) => decode_oem(bytes),
    }
}

#[cfg(windows)]
fn decode_oem(bytes: &[u8]) -> String {
    use windows::Win32::Globalization::{GetOEMCP, MultiByteToWideChar, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
    // SAFETY: plain calls into the OS conversion routine with slices we own; the second call is
    // given exactly the length the first one reported.
    unsafe {
        let page = GetOEMCP();
        let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
        let needed = MultiByteToWideChar(page, flags, bytes, None);
        if needed <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let mut wide = vec![0u16; needed as usize];
        let written = MultiByteToWideChar(page, flags, bytes, Some(&mut wide));
        if written <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        String::from_utf16_lossy(&wide[..written as usize])
    }
}

#[cfg(not(windows))]
fn decode_oem(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

// ---------------------------------------------------------------------------------------------
// The tool
// ---------------------------------------------------------------------------------------------

pub struct SandboxTool {
    backend: Arc<dyn SandboxBackend>,
    prefs: PrefsFn,
    scratch_root: PathBuf,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Args {
    /// A single-line command line.
    #[schemars(length(max = 2000))]
    command: String,
    /// Folder relative to the workspace root to start in. Defaults to the root.
    #[serde(default)]
    working_directory: Option<String>,
    /// Stop the command after this many seconds. Defaults to 30.
    #[serde(default)]
    #[schemars(range(min = 1, max = 120))]
    timeout_seconds: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct SandboxOutput {
    /// Null when the command was stopped for taking too long.
    exit_code: Option<i32>,
    timed_out: bool,
    stdout: String,
    /// More output was produced than is shown.
    stdout_truncated: bool,
    stderr: String,
    stderr_truncated: bool,
    duration_ms: u64,
    backend: SandboxBackendChoice,
    /// Notes from the sandbox itself, such as policy caveats.
    warnings: Vec<String>,
}

fn spec() -> &'static ToolSpec {
    static SPEC: LazyLock<ToolSpec> = LazyLock::new(|| ToolSpec {
        name: TOOL_NAME,
        description: "Run one command line in a Windows sandbox and get back its exit code and output. \
The command is started directly, not through a shell: for pipes, redirection or built-ins write `cmd /c <command>`. \
In the default sandbox the user's workspace is readable (folder in %SANDBOX_WORKSPACE%) but cannot be changed, \
the only writable folder is a private scratch folder (%SANDBOX_SCRATCH%) that is deleted when the command ends, \
and there is no network. The environment is minimal: nothing is inherited from the user. \
Limits of this sandbox: `cmd /c dir` and PowerShell do not work in it; to list files use the list_directory tool \
(or `cmd /c for %f in (*) do @echo %f`). The user must approve every call. To read or write workspace files, \
use the file tools instead.",
        input_schema: schema_for::<Args>(),
        output_schema: schema_for::<SandboxOutput>(),
        permission: PermissionLevel::Write,
    });
    &SPEC
}

fn validate_command(raw: &str) -> Result<String, ToolError> {
    let command = raw.trim();
    if command.is_empty() {
        return Err(ToolError::InvalidArgs("command must not be empty".into()));
    }
    if command.chars().count() > MAX_COMMAND_CHARS {
        return Err(ToolError::InvalidArgs(format!("command is longer than {MAX_COMMAND_CHARS} characters")));
    }
    if command.chars().any(|c| c.is_control() && c != '\t') {
        return Err(ToolError::InvalidArgs("command must be a single line without control characters".into()));
    }
    Ok(command.to_string())
}

fn clip(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut clipped: String = text.chars().take(max_chars).collect();
        clipped.push('…');
        clipped
    }
}

fn backend_label(choice: SandboxBackendChoice) -> &'static str {
    match choice {
        SandboxBackendChoice::ProcessContainer => "Windows process container",
        SandboxBackendChoice::IsolationSession => "Windows isolation session",
    }
}

fn field(label: &str, value: impl Into<String>) -> PreviewField {
    PreviewField { label: label.into(), value: value.into() }
}

/// Removes the per-call scratch folder when dropped, whatever way the call ends.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            if self.0.exists() {
                tracing::warn!("could not remove sandbox scratch folder: {e}");
            }
        }
    }
}

/// Scratch folders younger than this may belong to a run that is still going, so the startup
/// purge, which now runs after the UI is live, leaves them alone.
const STALE_SCRATCH_AGE: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Delete scratch folders left behind by an earlier run that was killed mid-command.
pub fn purge_stale_scratch(root: &Path) {
    purge_scratch_older_than(root, STALE_SCRATCH_AGE);
}

fn purge_scratch_older_than(root: &Path, min_age: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with("run-") {
            continue;
        }
        let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        // Unknown age: keep it; the next launch retries.
        if age.is_some_and(|age| age >= min_age) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

impl SandboxTool {
    pub fn new(backend: Arc<dyn SandboxBackend>, prefs: PrefsFn, scratch_root: PathBuf) -> Self {
        Self { backend, prefs, scratch_root }
    }

    fn ready(&self) -> Result<SandboxPrefs, ToolError> {
        let prefs = (self.prefs)();
        if !prefs.enabled {
            return Err(ToolError::Denied("Sandboxed commands are turned off in Settings.".into()));
        }
        if !self.backend.available(prefs.backend) {
            return Err(ToolError::Denied(format!(
                "The {} is not available on this computer.",
                backend_label(prefs.backend).to_lowercase()
            )));
        }
        Ok(prefs)
    }

    fn preview(
        backend: SandboxBackendChoice,
        command: &str,
        relative_cwd: Option<&str>,
        timeout_secs: u64,
    ) -> ApprovalPreview {
        let mut params = vec![field("Command", command), field("Sandbox", backend_label(backend))];
        let effect = match backend {
            SandboxBackendChoice::ProcessContainer => {
                params.push(field("Starts in", relative_cwd.unwrap_or(".")));
                params.push(field("Workspace", "Read-only"));
                params.push(field("Can write to", "A private scratch folder, deleted afterwards"));
                params.push(field("Network", "Blocked"));
                params.push(field("Environment", "Minimal; nothing inherited from you"));
                "Runs this command in a Windows process container. It can read the workspace but cannot change it, \
cannot use the network and cannot read other folders. Review the command: it is run exactly as shown."
            }
            SandboxBackendChoice::IsolationSession => {
                params.push(field("Workspace", "Not accessible"));
                params.push(field("Network", "Unrestricted (this sandbox cannot limit it)"));
                params.push(field("Environment", "The isolated session's own"));
                "Runs this command in a separate Windows user session. It cannot see the workspace, but unlike the \
default sandbox its network access is not restricted. Review the command: it is run exactly as shown."
            }
        };
        params.push(field("Time limit", format!("{timeout_secs} s")));
        ApprovalPreview {
            action: "Run sandboxed command".into(),
            target: clip(command, 200),
            params,
            effect: effect.into(),
            diff: None,
        }
    }
}

#[async_trait]
impl Tool for SandboxTool {
    fn spec(&self) -> &ToolSpec {
        spec()
    }

    fn available(&self) -> bool {
        self.ready().is_ok()
    }

    async fn prepare(&self, args: &Value, ctx: &ToolContext) -> Result<Prepared, ToolError> {
        let a: Args = serde_json::from_value(args.clone()).map_err(|e| ToolError::InvalidArgs(e.to_string()))?;
        let prefs = self.ready()?;
        let command = validate_command(&a.command)?;
        let timeout_secs = a.timeout_seconds.unwrap_or(DEFAULT_TIMEOUT_SECS);
        if !(1..=MAX_TIMEOUT_SECS).contains(&timeout_secs) {
            return Err(ToolError::InvalidArgs(format!("timeoutSeconds must be between 1 and {MAX_TIMEOUT_SECS}")));
        }

        let (workspace_root, working_directory, relative_cwd) = match prefs.backend {
            SandboxBackendChoice::ProcessContainer => {
                let ws = ctx.workspace()?;
                let cwd = ws.resolve_existing(a.working_directory.as_deref().unwrap_or("."))?;
                if !cwd.is_dir() {
                    return Err(ToolError::InvalidArgs("workingDirectory is not a folder".into()));
                }
                let relative = ws.display(&cwd);
                (Some(ws.root().to_path_buf()), Some(cwd), Some(relative))
            }
            SandboxBackendChoice::IsolationSession => {
                if a.working_directory.is_some() {
                    return Err(ToolError::InvalidArgs(
                        "workingDirectory is not supported: the isolation session cannot see the workspace".into(),
                    ));
                }
                (None, None, None)
            }
        };

        let preview = Self::preview(prefs.backend, &command, relative_cwd.as_deref(), timeout_secs);
        Ok(Prepared {
            audit_summary: redact(&format!("sandbox ({}): {}", backend_label(prefs.backend), clip(&command, 120))),
            params: json!({
                "command": command,
                "backend": prefs.backend,
                "workspaceRoot": workspace_root.map(|p| p.to_string_lossy().into_owned()),
                "workingDirectory": working_directory.map(|p| p.to_string_lossy().into_owned()),
                "relativeWorkingDirectory": relative_cwd,
                "timeoutSecs": timeout_secs,
            }),
            gate: Gate::RequireApproval(preview),
        })
    }

    async fn execute(&self, params: &Value, ctx: &ToolContext, cancel: &CancellationToken) -> Result<Value, ToolError> {
        if cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        // The user approved a specific backend; honour it, but only if it is still allowed.
        let approved: SandboxBackendChoice = serde_json::from_value(params["backend"].clone())
            .map_err(|_| ToolError::Failed("the approved parameters are malformed".into()))?;
        let prefs = self.ready()?;
        if prefs.backend != approved {
            return Err(ToolError::Denied("The sandbox setting changed after you approved this command.".into()));
        }
        let command =
            params["command"].as_str().ok_or_else(|| ToolError::Failed("missing command".into()))?.to_string();
        let timeout =
            Duration::from_secs(params["timeoutSecs"].as_u64().unwrap_or(DEFAULT_TIMEOUT_SECS).min(MAX_TIMEOUT_SECS));

        // Re-resolve against the live workspace: it may have changed while the user was deciding.
        let (workspace_root, working_directory) = match approved {
            SandboxBackendChoice::ProcessContainer => {
                let ws = ctx.workspace()?;
                let approved_root = params["workspaceRoot"].as_str().map(PathBuf::from);
                if approved_root.as_deref() != Some(ws.root()) {
                    return Err(ToolError::Denied("The workspace changed after you approved this command.".into()));
                }
                let relative = params["relativeWorkingDirectory"].as_str().unwrap_or(".");
                let cwd = ws.resolve_existing(relative)?;
                if params["workingDirectory"].as_str().map(PathBuf::from).as_deref() != Some(cwd.as_path()) {
                    return Err(ToolError::Denied(
                        "The working directory changed after you approved this command.".into(),
                    ));
                }
                (Some(ws.root().to_path_buf()), Some(cwd))
            }
            SandboxBackendChoice::IsolationSession => (None, None),
        };

        tokio::fs::create_dir_all(&self.scratch_root)
            .await
            .map_err(|e| ToolError::Failed(format!("cannot prepare the scratch folder: {e}")))?;
        let scratch_dir = self.scratch_root.join(format!("run-{}", uuid::Uuid::new_v4().simple()));
        tokio::fs::create_dir(&scratch_dir)
            .await
            .map_err(|e| ToolError::Failed(format!("cannot create the scratch folder: {e}")))?;
        let _scratch = Scratch(scratch_dir.clone());

        let run = self
            .backend
            .run(
                SandboxJob {
                    limits: None,
                    command,
                    backend: approved,
                    workspace_root,
                    working_directory,
                    scratch_dir,
                    timeout,
                    max_output_bytes: MAX_OUTPUT_BYTES,
                },
                cancel,
            )
            .await?;

        // Output comes from software the model chose to run; keep key-shaped strings out of it.
        let stdout = redact(&decode_console(&run.stdout));
        let stderr = redact(&decode_console(&run.stderr));
        let output = SandboxOutput {
            exit_code: run.exit_code,
            timed_out: run.timed_out,
            stdout,
            stdout_truncated: run.stdout_truncated,
            stderr,
            stderr_truncated: run.stderr_truncated,
            duration_ms: u64::try_from(run.duration.as_millis()).unwrap_or(u64::MAX),
            backend: approved,
            warnings: run.warnings.iter().map(|w| redact(w)).collect(),
        };
        Ok(serde_json::to_value(output).expect("tool output is always serialisable"))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::{agent::tools::hash_params, security::paths::Workspace};

    /// Records the job it was given and answers with a canned run.
    struct FakeBackend {
        process_container: bool,
        isolation_session: bool,
        seen: Mutex<Vec<SandboxJob>>,
        scratch_existed_during_run: Mutex<Option<bool>>,
        run: SandboxRun,
    }

    impl FakeBackend {
        fn new(run: SandboxRun) -> Arc<Self> {
            Arc::new(Self {
                process_container: true,
                isolation_session: true,
                seen: Mutex::new(Vec::new()),
                scratch_existed_during_run: Mutex::new(None),
                run,
            })
        }
    }

    #[async_trait]
    impl SandboxBackend for FakeBackend {
        fn available(&self, choice: SandboxBackendChoice) -> bool {
            match choice {
                SandboxBackendChoice::ProcessContainer => self.process_container,
                SandboxBackendChoice::IsolationSession => self.isolation_session,
            }
        }

        async fn run(&self, job: SandboxJob, _cancel: &CancellationToken) -> Result<SandboxRun, ToolError> {
            *self.scratch_existed_during_run.lock().unwrap() = Some(job.scratch_dir.is_dir());
            self.seen.lock().unwrap().push(job);
            Ok(self.run.clone())
        }
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        ws_root: PathBuf,
        scratch_root: PathBuf,
        ctx: ToolContext,
        prefs: Arc<Mutex<SandboxPrefs>>,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let ws_root = dir.path().join("ws");
        std::fs::create_dir_all(ws_root.join("sub")).unwrap();
        let ws = Workspace::open(&ws_root).unwrap();
        Fixture {
            scratch_root: dir.path().join("scratch"),
            ws_root: ws.root().to_path_buf(),
            ctx: ToolContext { workspace: Some(ws) },
            prefs: Arc::new(Mutex::new(SandboxPrefs {
                enabled: true,
                backend: SandboxBackendChoice::ProcessContainer,
            })),
            _dir: dir,
        }
    }

    fn tool(fx: &Fixture, backend: Arc<FakeBackend>) -> SandboxTool {
        let prefs = fx.prefs.clone();
        SandboxTool::new(backend, Arc::new(move || *prefs.lock().unwrap()), fx.scratch_root.clone())
    }

    fn ok_run() -> SandboxRun {
        SandboxRun {
            exit_code: Some(0),
            stdout: b"hello".to_vec(),
            duration: Duration::from_millis(12),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn every_call_needs_approval_and_shows_the_policy() {
        let fx = fixture();
        let t = tool(&fx, FakeBackend::new(ok_run()));
        assert_eq!(t.spec().permission, PermissionLevel::Write);
        let p = t.prepare(&json!({ "command": "cmd /c dir", "workingDirectory": "sub" }), &fx.ctx).await.unwrap();
        let Gate::RequireApproval(preview) = &p.gate else { panic!("sandboxed commands must be gated") };
        let text = format!("{preview:?}");
        assert!(text.contains("cmd /c dir"), "{text}");
        assert!(text.contains("Read-only") && text.contains("Blocked"), "{text}");
        assert_eq!(p.params["relativeWorkingDirectory"], "sub");
        assert_eq!(p.params["timeoutSecs"], DEFAULT_TIMEOUT_SECS);
    }

    #[tokio::test]
    async fn the_isolation_session_preview_says_the_network_is_open_and_the_workspace_is_hidden() {
        let fx = fixture();
        fx.prefs.lock().unwrap().backend = SandboxBackendChoice::IsolationSession;
        let t = tool(&fx, FakeBackend::new(ok_run()));
        let p = t.prepare(&json!({ "command": "whoami" }), &fx.ctx).await.unwrap();
        let Gate::RequireApproval(preview) = &p.gate else { panic!("must be gated") };
        let text = format!("{preview:?}");
        assert!(text.contains("Unrestricted") && text.contains("Not accessible"), "{text}");
        // No workspace is needed, and a working directory makes no sense there.
        let no_ws = ToolContext { workspace: None };
        assert!(t.prepare(&json!({ "command": "whoami" }), &no_ws).await.is_ok());
        let err = t.prepare(&json!({ "command": "whoami", "workingDirectory": "sub" }), &fx.ctx).await.err().unwrap();
        assert!(matches!(err, ToolError::InvalidArgs(_)));
    }

    #[tokio::test]
    async fn bad_arguments_are_rejected_before_anything_can_be_approved() {
        let fx = fixture();
        let t = tool(&fx, FakeBackend::new(ok_run()));
        let long = "x".repeat(MAX_COMMAND_CHARS + 1);
        for args in [
            json!({}),
            json!({ "command": "   " }),
            json!({ "command": long }),
            json!({ "command": "echo a\necho b" }),
            json!({ "command": "echo \u{0}" }),
            json!({ "command": "dir", "timeoutSeconds": 0 }),
            json!({ "command": "dir", "timeoutSeconds": MAX_TIMEOUT_SECS + 1 }),
            json!({ "command": "dir", "network": true }),
        ] {
            let err = t.prepare(&args, &fx.ctx).await.err().unwrap_or_else(|| panic!("accepted {args}"));
            assert!(matches!(err, ToolError::InvalidArgs(_)), "{args}: {err:?}");
        }
    }

    #[tokio::test]
    async fn the_working_directory_cannot_leave_the_workspace() {
        let fx = fixture();
        let t = tool(&fx, FakeBackend::new(ok_run()));
        for dir in ["..", "../..", "sub/../..", "C:\\Windows", "\\\\server\\share"] {
            assert!(t.prepare(&json!({ "command": "dir", "workingDirectory": dir }), &fx.ctx).await.is_err(), "{dir}");
        }
        assert!(t.prepare(&json!({ "command": "dir" }), &ToolContext { workspace: None }).await.is_err());
    }

    #[tokio::test]
    async fn the_approval_hash_covers_the_command_the_limit_and_the_folder() {
        let fx = fixture();
        let t = tool(&fx, FakeBackend::new(ok_run()));
        let hash = |args: Value| {
            let t = &t;
            let ctx = &fx.ctx;
            async move { hash_params(&t.prepare(&args, ctx).await.unwrap().params) }
        };
        let base = hash(json!({ "command": "cmd /c dir" })).await;
        assert_eq!(base, hash(json!({ "command": "  cmd /c dir  " })).await, "whitespace is normalised");
        assert_ne!(base, hash(json!({ "command": "cmd /c dir /s" })).await);
        assert_ne!(base, hash(json!({ "command": "cmd /c dir", "timeoutSeconds": 60 })).await);
        assert_ne!(base, hash(json!({ "command": "cmd /c dir", "workingDirectory": "sub" })).await);
    }

    #[tokio::test]
    async fn execute_hands_the_backend_a_locked_down_job_and_cleans_up() {
        let fx = fixture();
        let backend = FakeBackend::new(ok_run());
        let t = tool(&fx, backend.clone());
        let p = t
            .prepare(&json!({ "command": "cmd /c dir", "workingDirectory": "sub", "timeoutSeconds": 5 }), &fx.ctx)
            .await
            .unwrap();
        let out = t.execute(&p.params, &fx.ctx, &CancellationToken::new()).await.unwrap();

        let seen = backend.seen.lock().unwrap();
        let job = &seen[0];
        assert_eq!(job.command, "cmd /c dir");
        assert_eq!(job.backend, SandboxBackendChoice::ProcessContainer);
        assert_eq!(job.workspace_root.as_deref(), Some(fx.ws_root.as_path()));
        assert_eq!(job.working_directory.as_deref(), Some(fx.ws_root.join("sub").as_path()));
        assert_eq!(job.timeout, Duration::from_secs(5));
        assert!(job.scratch_dir.starts_with(&fx.scratch_root));
        assert!(!job.scratch_dir.starts_with(&fx.ws_root), "scratch must not live in the workspace");
        assert_eq!(*backend.scratch_existed_during_run.lock().unwrap(), Some(true));
        assert!(!job.scratch_dir.exists(), "the scratch folder is deleted after the call");

        assert_eq!(out["exitCode"], 0);
        assert_eq!(out["stdout"], "hello");
        assert_eq!(out["backend"], "processContainer");
    }

    #[tokio::test]
    async fn output_is_redacted_and_truncation_is_reported() {
        let fx = fixture();
        let run = SandboxRun {
            exit_code: Some(1),
            stdout: b"token sk-abcdefghijklmnopqrstuvwxyz0123456789 here".to_vec(),
            stdout_truncated: true,
            stderr: "fel: åtkomst nekad".as_bytes().to_vec(),
            warnings: vec!["note".into()],
            ..Default::default()
        };
        let t = tool(&fx, FakeBackend::new(run));
        let p = t.prepare(&json!({ "command": "x" }), &fx.ctx).await.unwrap();
        let out = t.execute(&p.params, &fx.ctx, &CancellationToken::new()).await.unwrap();
        assert!(!out["stdout"].as_str().unwrap().contains("sk-abcdefghij"), "{out}");
        assert_eq!(out["stdoutTruncated"], true);
        assert_eq!(out["stderr"], "fel: åtkomst nekad");
        assert_eq!(out["exitCode"], 1, "a failing command is a normal result the model can read");
        assert_eq!(out["warnings"][0], "note");
    }

    #[tokio::test]
    async fn a_timeout_is_a_result_not_an_error() {
        let fx = fixture();
        let run = SandboxRun { exit_code: None, timed_out: true, ..Default::default() };
        let t = tool(&fx, FakeBackend::new(run));
        let p = t.prepare(&json!({ "command": "x" }), &fx.ctx).await.unwrap();
        let out = t.execute(&p.params, &fx.ctx, &CancellationToken::new()).await.unwrap();
        assert_eq!(out["timedOut"], true);
        assert!(out["exitCode"].is_null());
    }

    #[tokio::test]
    async fn settings_changes_after_approval_are_honoured() {
        let fx = fixture();
        let backend = FakeBackend::new(ok_run());
        let t = tool(&fx, backend.clone());
        let p = t.prepare(&json!({ "command": "x" }), &fx.ctx).await.unwrap();

        fx.prefs.lock().unwrap().backend = SandboxBackendChoice::IsolationSession;
        assert!(matches!(t.execute(&p.params, &fx.ctx, &CancellationToken::new()).await, Err(ToolError::Denied(_))));

        fx.prefs.lock().unwrap().backend = SandboxBackendChoice::ProcessContainer;
        fx.prefs.lock().unwrap().enabled = false;
        assert!(matches!(t.execute(&p.params, &fx.ctx, &CancellationToken::new()).await, Err(ToolError::Denied(_))));
        assert!(backend.seen.lock().unwrap().is_empty(), "nothing may run once it is disallowed");
    }

    #[tokio::test]
    async fn a_different_workspace_or_replaced_folder_invalidates_the_approval() {
        let fx = fixture();
        let backend = FakeBackend::new(ok_run());
        let t = tool(&fx, backend.clone());
        let p = t.prepare(&json!({ "command": "x", "workingDirectory": "sub" }), &fx.ctx).await.unwrap();

        let other = tempfile::tempdir().unwrap();
        std::fs::create_dir(other.path().join("sub")).unwrap();
        let ctx = ToolContext { workspace: Some(Workspace::open(other.path()).unwrap()) };
        assert!(matches!(t.execute(&p.params, &ctx, &CancellationToken::new()).await, Err(ToolError::Denied(_))));

        std::fs::remove_dir_all(fx.ws_root.join("sub")).unwrap();
        assert!(t.execute(&p.params, &fx.ctx, &CancellationToken::new()).await.is_err());
        assert!(backend.seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_cancelled_call_never_starts() {
        let fx = fixture();
        let backend = FakeBackend::new(ok_run());
        let t = tool(&fx, backend.clone());
        let p = t.prepare(&json!({ "command": "x" }), &fx.ctx).await.unwrap();
        let cancel = CancellationToken::new();
        cancel.cancel();
        assert!(matches!(t.execute(&p.params, &fx.ctx, &cancel).await, Err(ToolError::Cancelled)));
        assert!(backend.seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_tool_is_hidden_from_the_model_when_disabled_or_unsupported() {
        let fx = fixture();
        let t = tool(&fx, FakeBackend::new(ok_run()));
        assert!(t.available());
        fx.prefs.lock().unwrap().enabled = false;
        assert!(!t.available());
        assert!(matches!(t.prepare(&json!({ "command": "x" }), &fx.ctx).await, Err(ToolError::Denied(_))));

        fx.prefs.lock().unwrap().enabled = true;
        let unsupported = SandboxTool::new(
            Arc::new(UnavailableBackend),
            {
                let prefs = fx.prefs.clone();
                Arc::new(move || *prefs.lock().unwrap())
            },
            fx.scratch_root.clone(),
        );
        assert!(!unsupported.available());
    }

    #[test]
    fn status_reports_what_the_host_supports() {
        let backend = FakeBackend::new(ok_run());
        let status = SandboxStatus::new(
            &*backend,
            SandboxPrefs { enabled: true, backend: SandboxBackendChoice::IsolationSession },
        );
        assert!(status.active && status.process_container_available && status.isolation_session_available);
        let status = SandboxStatus::new(
            &UnavailableBackend,
            SandboxPrefs { enabled: true, backend: SandboxBackendChoice::ProcessContainer },
        );
        assert!(!status.active);
    }

    #[test]
    fn stale_scratch_folders_are_purged_but_other_files_are_not() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("run-abc").join("deep")).unwrap();
        std::fs::write(dir.path().join("keep.txt"), "x").unwrap();
        purge_scratch_older_than(dir.path(), std::time::Duration::ZERO);
        assert!(!dir.path().join("run-abc").exists());
        assert!(dir.path().join("keep.txt").exists());
    }

    #[test]
    fn fresh_scratch_folders_of_a_possibly_live_run_survive_the_purge() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("run-live")).unwrap();
        purge_stale_scratch(dir.path());
        assert!(dir.path().join("run-live").exists());
    }

    #[test]
    fn console_output_decoding() {
        assert_eq!(decode_console("plain ä".as_bytes()), "plain ä");
        // A multi-byte character cut in half by the output cap is dropped, not turned into mojibake.
        let cut = &"abc€".as_bytes()[..5];
        assert_eq!(decode_console(cut), "abc");
        // Bytes that are not UTF-8 are decoded with the OEM page instead of failing.
        let decoded = decode_console(&[b'o', b'k', 0x84]);
        assert!(decoded.starts_with("ok") && decoded.chars().count() == 3, "{decoded:?}");
    }
}
