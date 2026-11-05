//! The Microsoft Execution Containers (mxc-sdk) backend.
//!
//! mxc-sdk's API is blocking, so every run happens on a blocking thread. The process is started
//! with `spawn` rather than `run` so that output can be capped while it is produced (a command
//! printing endlessly must not fill memory) and so cancellation and the time limit can kill it.

use std::{
    io::Read,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use mxc_sdk::v1 as mxc;
use tokio_util::sync::CancellationToken;

use super::{SandboxBackend, SandboxJob, SandboxRun};
use crate::{agent::tools::ToolError, security::redact::redact, settings::SandboxBackendChoice};
mod limits;

/// How often the wait loop looks at the process, the cancel token and the clock.
const POLL: Duration = Duration::from_millis(20);
/// How long to let the output readers finish after the process ended.
const READER_GRACE: Duration = Duration::from_millis(750);
/// How long to wait for a killed process to be reaped.
const KILL_GRACE: Duration = Duration::from_secs(3);
/// The SDK's own limit sits behind ours, so ours always decides first.
const SDK_TIMEOUT_MARGIN_MS: u32 = 10_000;

pub struct MxcBackend {
    process_container: bool,
    isolation_session: bool,
}

impl MxcBackend {
    /// Ask the SDK which backends this host can run. Cheap, but not cached by the SDK, so call it once.
    pub fn detect() -> Self {
        let support = mxc::platform_support();
        let has = |name: &str| support.is_supported && support.available_methods.iter().any(|m| m == name);
        Self { process_container: has("processcontainer"), isolation_session: has("isolation_session") }
    }
}

#[async_trait]
impl SandboxBackend for MxcBackend {
    fn available(&self, choice: SandboxBackendChoice) -> bool {
        match choice {
            SandboxBackendChoice::ProcessContainer => self.process_container,
            SandboxBackendChoice::IsolationSession => self.isolation_session,
        }
    }

    async fn run(&self, job: SandboxJob, cancel: &CancellationToken) -> Result<SandboxRun, ToolError> {
        if !self.available(job.backend) {
            return Err(ToolError::Denied("That sandbox backend is not available on this computer.".into()));
        }
        let cancel = cancel.clone();
        tokio::task::spawn_blocking(move || run_blocking(job, &cancel))
            .await
            .map_err(|e| ToolError::Failed(format!("the sandbox task failed: {e}")))?
    }
}

// ---------------------------------------------------------------------------------------------
// Request construction
// ---------------------------------------------------------------------------------------------

fn lossy(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The environment the command sees. Nothing comes from this process: the user's own variables
/// routinely hold API keys, and command output goes to the model. Windows requires a few names to
/// exist for a process container to start; the values point at the private scratch folder.
fn scrubbed_environment(job: &SandboxJob) -> Vec<(String, String)> {
    let system_root =
        std::env::var("SystemRoot").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| r"C:\Windows".into());
    let scratch = lossy(&job.scratch_dir);
    let mut env = vec![
        ("SystemRoot".to_string(), system_root.clone()),
        ("windir".to_string(), system_root.clone()),
        ("ComSpec".to_string(), format!(r"{system_root}\System32\cmd.exe")),
        ("PATH".to_string(), format!(r"{system_root}\System32;{system_root}")),
        ("PATHEXT".to_string(), ".COM;.EXE;.BAT;.CMD".to_string()),
        ("TEMP".to_string(), scratch.clone()),
        ("TMP".to_string(), scratch.clone()),
        ("LOCALAPPDATA".to_string(), scratch.clone()),
        ("APPDATA".to_string(), scratch.clone()),
        ("USERPROFILE".to_string(), scratch.clone()),
        ("SANDBOX_SCRATCH".to_string(), scratch),
    ];
    if let Some(ws) = &job.workspace_root {
        env.push(("SANDBOX_WORKSPACE".to_string(), lossy(ws)));
    }
    env
}

fn network(action: mxc::NetworkAction) -> mxc::NetworkPolicy {
    mxc::NetworkPolicy {
        egress: Some(mxc::NetworkEgressPolicy { default: Some(action), allow: None, deny: None }),
        ingress: Some(mxc::NetworkIngressPolicy { default: Some(action), host_loopback: Some(action) }),
        runtime_config: None,
    }
}

pub(super) fn build_request(job: &SandboxJob) -> mxc::ContainerRequest {
    let mut req = mxc::ContainerRequest::new(job.command.clone());
    let backstop = u32::try_from(job.timeout.as_millis()).unwrap_or(u32::MAX).saturating_add(SDK_TIMEOUT_MARGIN_MS);
    req.timeout_ms = Some(backstop);
    match job.backend {
        SandboxBackendChoice::ProcessContainer => {
            req.containment = mxc::Containment::Process;
            if let Some(limits) = &job.limits {
                // PSEC1.1 enumeration is list-only. Unsupported hosts reject this request;
                // the SDK explicitly forbids falling back to broad AppContainer DACL grants.
                let mut filesystem = mxc::configs::ProcessContainerFilesystem::default();
                filesystem.enumerate_paths = limits.enumerate_paths.iter().map(|p| lossy(p)).collect();
                let mut config = mxc::configs::ProcessContainerConfig::default();
                config.filesystem = Some(filesystem);
                req.containment = mxc::Containment::ProcessContainer(config);
            }
            req.ui = Some(mxc::UiPolicy {
                disable: true,
                clipboard: mxc::ClipboardPolicy::None,
                allow_input_injection: false,
            });
            req.network = Some(network(mxc::NetworkAction::Deny));
            req.filesystem = Some(mxc::FilesystemPolicy {
                readonly_paths: job
                    .workspace_root
                    .iter()
                    .chain(job.limits.iter().flat_map(|l| l.readonly_paths.iter()))
                    .map(|p| lossy(p))
                    .collect(),
                readwrite_paths: vec![lossy(&job.scratch_dir)],
                denied_paths: Vec::new(),
                clear_policy_on_exit: Some(true),
            });
            req.working_directory = Some(lossy(job.working_directory.as_deref().unwrap_or(&job.scratch_dir)));
            req.environment = Some(scrubbed_environment(job));
            req.inherit_default_environment = Some(false);
        }
        SandboxBackendChoice::IsolationSession => {
            // mxc-sdk 1.0 accepts nothing else here: this backend takes no filesystem, UI or
            // environment policy and insists on an allow-all network policy. The approval card
            // tells the user so.
            req.containment = mxc::Containment::IsolationSession;
            req.network = Some(network(mxc::NetworkAction::Allow));
        }
    }
    req
}

fn map_error(e: &mxc::Error) -> ToolError {
    let mut message = format!("The sandbox could not run the command ({}): {}", e.code, e.message);
    if let Some(fix) = &e.remediation {
        message.push(' ');
        message.push_str(fix);
    }
    ToolError::Failed(redact(&message))
}

// ---------------------------------------------------------------------------------------------
// Output capture
// ---------------------------------------------------------------------------------------------

/// Reads one pipe on its own thread, keeping at most `cap` bytes and discarding the rest.
struct Capture {
    buf: Arc<Mutex<Vec<u8>>>,
    truncated: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
}

impl Capture {
    fn start(stream: Option<Box<dyn Read + Send>>, cap: usize) -> Self {
        let capture = Self {
            buf: Arc::new(Mutex::new(Vec::new())),
            truncated: Arc::new(AtomicBool::new(false)),
            done: Arc::new(AtomicBool::new(stream.is_none())),
        };
        if let Some(mut stream) = stream {
            let (buf, truncated, done) = (capture.buf.clone(), capture.truncated.clone(), capture.done.clone());
            thread::spawn(move || {
                let mut chunk = [0u8; 8192];
                loop {
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let mut kept = buf.lock().unwrap_or_else(|e| e.into_inner());
                            let room = cap.saturating_sub(kept.len());
                            kept.extend_from_slice(&chunk[..n.min(room)]);
                            if n > room {
                                truncated.store(true, Ordering::SeqCst);
                            }
                        }
                    }
                }
                done.store(true, Ordering::SeqCst);
            });
        }
        capture
    }

    fn finish(&self) -> (Vec<u8>, bool) {
        (self.buf.lock().unwrap_or_else(|e| e.into_inner()).clone(), self.truncated.load(Ordering::SeqCst))
    }
}

fn wait_until(deadline: Instant, mut condition: impl FnMut() -> bool) -> bool {
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    condition()
}

// ---------------------------------------------------------------------------------------------
// Running
// ---------------------------------------------------------------------------------------------

fn run_blocking(job: SandboxJob, cancel: &CancellationToken) -> Result<SandboxRun, ToolError> {
    let started = Instant::now();
    let mut process = mxc::spawn(build_request(&job), mxc::SpawnOptions::default()).map_err(|e| map_error(&e))?;
    if job.limits.is_some() && started.elapsed() >= job.timeout {
        let _ = process.kill();
        let _ = process.wait();
        return Ok(SandboxRun { timed_out: true, duration: started.elapsed(), ..Default::default() });
    }

    let _limits = if let Some(limits) = &job.limits {
        let attach = (|| {
            if job.backend != SandboxBackendChoice::ProcessContainer
                || limits.startup_gate != job.scratch_dir.join(".limits-ready")
            {
                return Err(ToolError::Denied("Analysis requires a bounded process container.".into()));
            }
            let lease = limits::ProcessLimits::attach(process.id(), limits.memory_bytes)?;
            if cancel.is_cancelled() {
                return Err(ToolError::Cancelled);
            }
            if let Some(release) = &limits.release_gate {
                release(&limits.startup_gate)?;
            } else {
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&limits.startup_gate)
                    .map_err(|_| ToolError::Failed("Could not release the analysis startup gate.".into()))?;
            }
            // Cancellation after gate creation is still linked to the same process lease/wait loop.
            Ok(lease)
        })();
        match attach {
            Ok(lease) => Some(lease),
            Err(error) => {
                let _ = process.kill();
                let _ = process.wait();
                return Err(error);
            }
        }
    } else {
        None
    };

    // Closing stdin up front means a command that reads it sees end-of-file instead of waiting.
    drop(process.take_stdin());
    let stdout_closer = process.stdout_closer();
    let stderr_closer = process.stderr_closer();
    let stdout = Capture::start(process.take_stdout(), job.max_output_bytes);
    let stderr = Capture::start(process.take_stderr(), job.max_output_bytes);

    let deadline = started + job.timeout;
    let mut timed_out = false;
    let exit_code = loop {
        if cancel.is_cancelled() {
            let _ = process.kill();
            if job.limits.is_some() {
                let _ = process.wait();
                return Err(ToolError::Cancelled);
            }
            wait_until(Instant::now() + KILL_GRACE, || matches!(process.try_wait(), Ok(Some(_)) | Err(_)));
            return Err(ToolError::Cancelled);
        }
        match process.try_wait() {
            Ok(Some(code)) => break Some(code),
            Ok(None) => {}
            Err(e) => {
                let _ = process.kill();
                if job.limits.is_some() {
                    let _ = process.wait();
                }
                return Err(ToolError::Failed(redact(&format!("could not wait for the command: {e}"))));
            }
        }
        if let Some(limits) = &job.limits {
            if let Err(error) = limits::scratch_usage(&job.scratch_dir, limits.scratch_bytes, limits.scratch_files) {
                let _ = process.kill();
                let _ = process.wait();
                return Err(error);
            }
        }
        if Instant::now() >= deadline {
            timed_out = true;
            let _ = process.kill();
            if job.limits.is_some() {
                let _ = process.wait();
                break None;
            }
            wait_until(Instant::now() + KILL_GRACE, || matches!(process.try_wait(), Ok(Some(_)) | Err(_)));
            break None;
        }
        thread::sleep(POLL);
    };

    // A grandchild that outlives the command can keep a pipe open; closing ours unblocks the readers.
    let grace = Instant::now() + READER_GRACE;
    let both_done = wait_until(grace, || stdout.done.load(Ordering::SeqCst) && stderr.done.load(Ordering::SeqCst));
    if !both_done {
        for closer in [&stdout_closer, &stderr_closer].into_iter().flatten() {
            closer.close();
        }
        wait_until(Instant::now() + READER_GRACE, || {
            stdout.done.load(Ordering::SeqCst) && stderr.done.load(Ordering::SeqCst)
        });
    }

    let warnings = process.warnings();
    drop(process);
    let (stdout, stdout_truncated) = stdout.finish();
    let (stderr, stderr_truncated) = stderr.finish();
    Ok(SandboxRun {
        exit_code,
        timed_out,
        stdout,
        stdout_truncated,
        stderr,
        stderr_truncated,
        warnings,
        duration: started.elapsed(),
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    #[test]
    fn analysis_request_grants_exact_files_and_enumerates_without_broad_directory_reads() {
        let mut job = job(SandboxBackendChoice::ProcessContainer);
        job.limits = Some(crate::agent::tools::sandbox::SandboxLimits {
            readonly_paths: vec![PathBuf::from(r"C:\runtime\python.exe")],
            enumerate_paths: vec![PathBuf::from(r"C:\runtime")],
            memory_bytes: 2 * 1024 * 1024 * 1024,
            scratch_bytes: 128 * 1024 * 1024,
            scratch_files: 512,
            startup_gate: job.scratch_dir.join(".limits-ready"),
            release_gate: None,
        });
        let request = build_request(&job);
        assert_eq!(request.filesystem.unwrap().readonly_paths, vec![r"C:\ws", r"C:\runtime\python.exe"]);
        let mxc::Containment::ProcessContainer(config) = request.containment else {
            panic!("advanced policy must never fall back to generic process containment")
        };
        assert_eq!(config.filesystem.unwrap().enumerate_paths, vec![r"C:\runtime"]);
        assert!(!config.learning_mode);
        assert!(config.capture_denials.is_none());
        assert!(config.capabilities.is_empty());
        assert!(request.ui.unwrap().disable);
        assert_eq!(request.network.unwrap().egress.unwrap().default, Some(mxc::NetworkAction::Deny));
    }

    fn job(backend: SandboxBackendChoice) -> SandboxJob {
        SandboxJob {
            limits: None,
            command: "cmd /c dir".into(),
            backend,
            workspace_root: Some(PathBuf::from(r"C:\ws")),
            working_directory: Some(PathBuf::from(r"C:\ws\sub")),
            scratch_dir: PathBuf::from(r"C:\scratch\run-1"),
            timeout: Duration::from_secs(30),
            max_output_bytes: 1024,
        }
    }

    #[test]
    fn the_environment_carries_no_variables_from_this_process() {
        // SAFETY of the test, not of the crate: nothing else reads this name.
        std::env::set_var("AI_COMPANION_TEST_CANARY", "super-secret");
        let env = scrubbed_environment(&job(SandboxBackendChoice::ProcessContainer));
        assert!(env.iter().all(|(k, v)| k != "AI_COMPANION_TEST_CANARY" && !v.contains("super-secret")));
        let names: Vec<_> = env.iter().map(|(k, _)| k.as_str()).collect();
        // Windows will not start a process container without this one.
        assert!(names.contains(&"LOCALAPPDATA"));
        assert!(names.contains(&"SANDBOX_SCRATCH") && names.contains(&"SANDBOX_WORKSPACE"));
        std::env::remove_var("AI_COMPANION_TEST_CANARY");
    }

    #[test]
    fn the_process_container_request_is_read_only_scratch_only_and_offline() {
        let req = build_request(&job(SandboxBackendChoice::ProcessContainer));
        let fs = req.filesystem.expect("a filesystem policy");
        assert_eq!(fs.readonly_paths, vec![r"C:\ws".to_string()]);
        assert_eq!(fs.readwrite_paths, vec![r"C:\scratch\run-1".to_string()]);
        let net = req.network.expect("a network policy");
        assert_eq!(net.egress.unwrap().default, Some(mxc::NetworkAction::Deny));
        let ingress = net.ingress.unwrap();
        assert_eq!(ingress.default, Some(mxc::NetworkAction::Deny));
        assert_eq!(ingress.host_loopback, Some(mxc::NetworkAction::Deny));
        assert_eq!(req.inherit_default_environment, Some(false));
        assert_eq!(req.working_directory.as_deref(), Some(r"C:\ws\sub"));
        assert!(req.ui.unwrap().disable);
        assert_eq!(req.containment, mxc::Containment::Process);
        // The SDK's own limit must not fire before ours.
        assert!(req.timeout_ms.unwrap() > 30_000);
    }

    #[test]
    fn the_isolation_session_request_matches_what_the_sdk_demands() {
        let req = build_request(&job(SandboxBackendChoice::IsolationSession));
        assert_eq!(req.containment, mxc::Containment::IsolationSession);
        assert!(req.filesystem.is_none(), "the SDK rejects a filesystem policy for this backend");
        assert!(req.environment.is_none(), "the SDK rejects a custom environment for this backend");
        assert!(req.ui.is_none(), "the SDK rejects a UI policy for this backend");
        assert_eq!(req.network.unwrap().egress.unwrap().default, Some(mxc::NetworkAction::Allow));
    }
}
