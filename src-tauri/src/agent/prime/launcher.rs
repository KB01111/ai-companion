//! Persistent MXC process adapter. Owned Jobs, pipes and immutable leases cross every lifecycle path.
use super::PrimeRunContext;
use anyhow::{bail, Context, Result};
use mxc_sdk::v1 as mxc;
use pa_core::kernel::{process::*, protocol::Request};
use std::{
    io::{Read, Write},
    mem::size_of,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;
use windows::Win32::{
    Foundation::{CloseHandle, FILETIME, HANDLE, WAIT_OBJECT_0},
    System::{
        JobObjects::*,
        Threading::{
            GetProcessTimes, OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
            PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
        },
    },
};

const MEMORY_BYTES: usize = 2 * 1024 * 1024 * 1024;
const MAX_PROCESSES: u32 = 8;
const PIPE_BYTES: usize = 64 * 1024;
const POLL: Duration = Duration::from_millis(10);
const CLEANUP: Duration = Duration::from_secs(2);
const MAX_RETAINED_PROCESS_HANDLES: usize = 256;

#[repr(C)]
struct JobProcessIds {
    assigned: u32,
    count: u32,
    ids: [usize; MAX_PROCESSES as usize],
}
struct ProcessWitness {
    pid: u32,
    created: u64,
    handle: HANDLE,
}
impl Drop for ProcessWitness {
    fn drop(&mut self) {
        // SAFETY: `self.handle` is an owned Win32 process handle opened exclusively for this witness and closed once on drop.
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}
#[derive(Default)]
struct ProcessInventory {
    witnesses: Vec<ProcessWitness>,
    error: Option<String>,
}

#[cfg(all(test, feature = "prime-runtime-mxc-tests"))]
static QUALIFICATION_CONTROLS: std::sync::Mutex<Vec<std::sync::Weak<Control>>> = std::sync::Mutex::new(Vec::new());

#[cfg(all(test, feature = "prime-runtime-mxc-tests"))]
pub(crate) struct QualificationJob(HANDLE, std::sync::Weak<Control>);
#[cfg(all(test, feature = "prime-runtime-mxc-tests"))]
impl QualificationJob {
    pub(super) fn before_terminate(&self, hook: impl FnOnce() + Send + 'static) -> Result<()> {
        let control = self.1.upgrade().context("qualification process control was released")?;
        *control.job.before_terminate.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(hook));
        Ok(())
    }
    pub(crate) fn owns(&self, process: HANDLE) -> Result<bool> {
        let mut owned = Default::default();
        // SAFETY: `self.0` is a live duplicated Job handle owned by `self`, and `process` is a valid caller-supplied process handle.
        unsafe { IsProcessInJob(process, Some(self.0), &mut owned)? };
        Ok(owned.as_bool())
    }
    pub(crate) fn describe(&self) -> Result<String> {
        let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        let mut ids = JobProcessIds { assigned: 0, count: 0, ids: [0; MAX_PROCESSES as usize] };
        // SAFETY: `self.0` is a live owned Job handle and both output buffers have exact Win32 sizes.
        unsafe {
            QueryInformationJobObject(
                Some(self.0),
                JobObjectBasicAccountingInformation,
                &mut accounting as *mut _ as *mut _,
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                None,
            )?;
            QueryInformationJobObject(
                Some(self.0),
                JobObjectBasicProcessIdList,
                &mut ids as *mut _ as *mut _,
                size_of::<JobProcessIds>() as u32,
                None,
            )?;
        }
        Ok(format!(
            "active={} total={} assigned={} pids={:?}",
            accounting.ActiveProcesses,
            accounting.TotalProcesses,
            ids.assigned,
            &ids.ids[..(ids.count as usize).min(ids.ids.len())]
        ))
    }
}
#[cfg(all(test, feature = "prime-runtime-mxc-tests"))]
impl Drop for QualificationJob {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a duplicated Job handle owned exclusively by `QualificationJob` and closed once on drop.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
#[cfg(all(test, feature = "prime-runtime-mxc-tests"))]
pub(super) fn qualification_job(scope: uuid::Uuid) -> Result<QualificationJob> {
    let controls = QUALIFICATION_CONTROLS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let control = controls
        .iter()
        .filter_map(std::sync::Weak::upgrade)
        .find(|control| control.context.scope_id() == scope)
        .context("qualification scope has no live process control")?;
    duplicate_qualification_job(control)
}
#[cfg(all(test, feature = "prime-runtime-mxc-tests"))]
pub(crate) fn qualification_job_for_process(process: HANDLE) -> Result<QualificationJob> {
    let controls = QUALIFICATION_CONTROLS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for control in controls.iter().filter_map(std::sync::Weak::upgrade) {
        let mut owned = Default::default();
        // SAFETY: `control` is held via strong `Arc`, keeping `control.job.job` open across the query.
        unsafe {
            IsProcessInJob(process, Some(control.job.job), &mut owned)?;
        }
        if owned.as_bool() {
            return duplicate_qualification_job(control);
        }
    }
    bail!("Observed process is outside every owned qualification Job")
}
#[cfg(all(test, feature = "prime-runtime-mxc-tests"))]
fn duplicate_qualification_job(control: Arc<Control>) -> Result<QualificationJob> {
    use windows::Win32::{
        Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS},
        System::Threading::GetCurrentProcess,
    };
    let mut duplicate = HANDLE::default();
    // SAFETY: `GetCurrentProcess()` returns a valid pseudo-handle and `control` keeps `control.job.job` live during duplication.
    unsafe {
        let host = GetCurrentProcess();
        DuplicateHandle(host, control.job.job, host, &mut duplicate, 0, false, DUPLICATE_SAME_ACCESS)?;
    }
    Ok(QualificationJob(duplicate, Arc::downgrade(&control)))
}

pub(crate) struct MxcKernelLauncher {
    context: Arc<PrimeRunContext>,
    #[cfg(test)]
    startup_hook: Option<Arc<dyn Fn() + Send + Sync>>,
}
impl MxcKernelLauncher {
    pub(crate) fn new(context: Arc<PrimeRunContext>) -> Self {
        Self {
            context,
            #[cfg(test)]
            startup_hook: None,
        }
    }
}
impl KernelProcessLauncher for MxcKernelLauncher {
    fn authorize(&self, session_id: Option<&str>, request: Option<&Request>) -> Result<()> {
        self.context.check(session_id, request)
    }
    fn launch(&self, request: KernelLaunchRequest) -> ProcessFuture<KernelProcess> {
        let context = self.context.clone();
        #[cfg(test)]
        let startup_hook = self.startup_hook.clone();
        Box::pin(async move {
            context.check(request.session_id.as_deref(), None)?;
            if request.signal.as_ref().is_some_and(|signal| signal.is_aborted()) {
                bail!("Prime startup aborted before launch");
            }
            if request.cwd.as_deref().is_some_and(|cwd| dunce::canonicalize(cwd).ok().as_deref() != Some(context.cwd()))
            {
                bail!("Prime kernel cwd differs from the immutable host lease");
            }
            if request.python.as_deref().is_some_and(|python| python != context.assets().file("python.exe")) {
                bail!("Prime cannot select an ambient interpreter");
            }
            if let Some(snapshot) = &request.snapshot {
                context.check_state_path(&snapshot.path)?;
                context.check_state_path(&snapshot.manifest_path)?;
            }
            let runtime = tokio::runtime::Handle::current();
            let starting = context.reserve_start()?;
            tokio::task::spawn_blocking(move || {
                let _starting = starting;
                #[cfg(test)]
                if let Some(hook) = startup_hook {
                    hook();
                }
                spawn(context, request, runtime)
            })
            .await
            .context("Prime contained process launch task failed")?
        })
    }
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
// Windows paths cannot contain double quotes; reject unusual control input before composing argv.
fn quoted(path: &Path) -> Result<String> {
    let path = text(path);
    if path.is_empty() || path.contains('"') || path.chars().any(char::is_control) {
        bail!("Prime asset path cannot be represented safely");
    }
    Ok(format!("\"{path}\""))
}
fn build_request(context: &PrimeRunContext) -> Result<mxc::ContainerRequest> {
    let assets = context.assets();
    let mut request = mxc::ContainerRequest::new(format!(
        "{} -I -B {}",
        quoted(&assets.file("python.exe"))?,
        quoted(&assets.file("helios_kernel.py"))?
    ));
    let mut filesystem = mxc::configs::ProcessContainerFilesystem::default();
    filesystem.enumerate_paths = assets.directories().iter().map(|p| text(p)).collect();
    filesystem.enumerate_paths.extend(context.preparation_directories().iter().map(|path| text(path)));
    let mut config = mxc::configs::ProcessContainerConfig::default();
    config.learning_mode = false;
    config.capabilities.clear();
    config.filesystem = Some(filesystem);
    request.containment = mxc::Containment::ProcessContainer(config);
    request.ui =
        Some(mxc::UiPolicy { disable: true, clipboard: mxc::ClipboardPolicy::None, allow_input_injection: false });
    request.network = Some(mxc::NetworkPolicy {
        egress: Some(mxc::NetworkEgressPolicy { default: Some(mxc::NetworkAction::Deny), allow: None, deny: None }),
        ingress: Some(mxc::NetworkIngressPolicy {
            default: Some(mxc::NetworkAction::Deny),
            host_loopback: Some(mxc::NetworkAction::Deny),
        }),
        runtime_config: None,
    });
    request.filesystem = Some(mxc::FilesystemPolicy {
        readonly_paths: assets
            .files()
            .iter()
            .map(|p| text(p))
            .chain(context.preparation_source().map(text))
            .chain(context.preparation_files().iter().map(|path| text(path)))
            .collect(),
        readwrite_paths: context.writable().iter().map(|p| text(p)).collect(),
        denied_paths: vec![],
        clear_policy_on_exit: Some(true),
    });
    request.working_directory = Some(text(context.cwd()));
    request.inherit_default_environment = Some(false);
    let scratch = text(context.scratch());
    let executable_path = std::env::join_paths([assets.root().to_path_buf(), assets.file("git/bin")])
        .context("Prime managed executable paths cannot be represented safely")?;
    // Exact allowlist. No provider/Git/Python/PATH values are inherited from the host or request.
    request.environment = Some(vec![
        ("SystemRoot".into(), r"C:\Windows".into()),
        ("windir".into(), r"C:\Windows".into()),
        ("PATH".into(), executable_path.to_string_lossy().into_owned()),
        // PowerShell adds .CPL to an absent PATHEXT, which would exclude .EXE.
        // Only native executables belong in this contained command search path.
        ("PATHEXT".into(), ".EXE".into()),
        ("LOCALAPPDATA".into(), scratch.clone()),
        ("APPDATA".into(), scratch.clone()),
        ("TEMP".into(), scratch.clone()),
        ("TMP".into(), scratch.clone()),
        ("HOME".into(), scratch.clone()),
        ("USERPROFILE".into(), scratch.clone()),
        ("DOTNET_EnableDiagnostics".into(), "0".into()),
        ("POWERSHELL_TELEMETRY_OPTOUT".into(), "1".into()),
        ("POWERSHELL_UPDATECHECK".into(), "Off".into()),
        ("PSModuleAnalysisCachePath".into(), text(&context.scratch().join("module-analysis-cache"))),
        ("OPENSSL_MODULES".into(), text(&assets.file("openssl-modules"))),
        ("PRIME_AGENT_BASH_SHELL".into(), text(&assets.file("powershell/pwsh-headless.exe"))),
        ("HELIOS_PRIME_NATIVE_POWERSHELL".into(), "1".into()),
        ("HELIOS_PRIME_KERNEL_PYTHON".into(), text(&assets.file("python.exe"))),
        ("NoDefaultCurrentDirectoryInExePath".into(), "1".into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), text(&assets.file("git/helios-empty.gitconfig"))),
        ("GIT_EXEC_PATH".into(), text(&assets.file("git/bin"))),
        ("GIT_TEMPLATE_DIR".into(), text(&assets.file("git/share/git-core/templates"))),
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
        ("RLM_SESSION_ID".into(), context.scope_id().to_string()),
        ("RLM_SESSION_DIR".into(), scratch.clone()),
        ("RLM_HARNESS_STATE_DIR".into(), scratch),
    ]);
    Ok(request)
}

struct NativeJob {
    job: HANDLE,
    process: HANDLE,
    members: Mutex<ProcessInventory>,
    #[cfg(all(test, feature = "prime-runtime-mxc-tests"))]
    before_terminate: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}
// SAFETY: unnamed, noninherited owned handles; Windows Job/Process APIs are thread-safe. No
// concurrent operation closes them; lifetime is governed by the containing Arc<Control>.
unsafe impl Send for NativeJob {}
unsafe impl Sync for NativeJob {}
impl NativeJob {
    fn attach(process: &mut mxc::MxcProcess) -> Result<Self> {
        // Acquire native process identity once while the trusted bootstrap is held at stdin.
        // Recheck the SDK's owned process handle after opening; PID reuse can never authorize
        // attaching an unrelated process. All later control uses retained handles, never PID.
        // SAFETY: creates an unnamed owned Job and opens the live child process handle; if any
        // subsequent call fails, `owned`'s `Drop` closes whichever handles were populated.
        unsafe {
            let mut owned = Self {
                job: CreateJobObjectW(None, None)?,
                process: HANDLE::default(),
                members: Mutex::new(ProcessInventory::default()),
                #[cfg(all(test, feature = "prime-runtime-mxc-tests"))]
                before_terminate: Mutex::new(None),
            };
            let handle = OpenProcess(
                PROCESS_SET_QUOTA | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                process.id(),
            )?;
            owned.process = handle;
            if process.try_wait()?.is_some() {
                bail!("Prime exited before native Job ownership was established");
            }
            let job = owned.job;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_JOB_MEMORY
                | JOB_OBJECT_LIMIT_PROCESS_MEMORY
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            info.BasicLimitInformation.ActiveProcessLimit = MAX_PROCESSES;
            info.ProcessMemoryLimit = MEMORY_BYTES;
            info.JobMemoryLimit = MEMORY_BYTES;
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )?;
            AssignProcessToJobObject(job, handle)?;
            owned.observe_members()?;
            Ok(owned)
        }
    }
    fn kill(&self) {
        let mut members = self.members.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // A final inventory needs a creation fence: an existing parent cannot admit a
        // new process when the Job limit is one. Preserve every other owned limit.
        if let Err(error) = self.fence_new_members() {
            members.error.get_or_insert_with(|| error.to_string());
        }
        // Capture owned object identities BEFORE requesting termination: Windows may remove
        // members from the Job PID list before their process handles become signaled.
        if let Err(error) = self.capture_members(&mut members) {
            members.error.get_or_insert_with(|| error.to_string());
        }
        #[cfg(all(test, feature = "prime-runtime-mxc-tests"))]
        if let Some(hook) = self.before_terminate.lock().unwrap().take() {
            hook();
        }
        // SAFETY: `self.job` is a live owned Job handle valid for the lifetime of `NativeJob`.
        unsafe {
            let _ = TerminateJobObject(self.job, 1);
        }
    }
    fn fence_new_members(&self) -> Result<()> {
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // SAFETY: a live owned Job handle and correctly sized information structure.
        unsafe {
            QueryInformationJobObject(
                Some(self.job),
                JobObjectExtendedLimitInformation,
                &mut limits as *mut _ as *mut _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                None,
            )?;
            limits.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            limits.BasicLimitInformation.ActiveProcessLimit = 1;
            SetInformationJobObject(
                self.job,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )?;
        }
        Ok(())
    }
    fn capture_members(&self, members: &mut ProcessInventory) -> Result<()> {
        // SAFETY: every witness owns a live Win32 process handle with `PROCESS_SYNCHRONIZE`.
        members.witnesses.retain(|member| unsafe { WaitForSingleObject(member.handle, 0) != WAIT_OBJECT_0 });
        let mut ids = JobProcessIds { assigned: 0, count: 0, ids: [0; MAX_PROCESSES as usize] };
        // SAFETY: `self.job` is a live owned Job handle and `ids` is a `#[repr(C)]` buffer sized for `MAX_PROCESSES`.
        unsafe {
            QueryInformationJobObject(
                Some(self.job),
                JobObjectBasicProcessIdList,
                &mut ids as *mut _ as *mut _,
                size_of::<JobProcessIds>() as u32,
                None,
            )?;
        }
        if ids.count as usize > ids.ids.len() {
            bail!("Prime Job exceeded the bounded member inventory");
        }
        for pid in &ids.ids[..ids.count as usize] {
            let pid = u32::try_from(*pid).context("Prime Job returned an invalid process identity")?;
            // SAFETY: `OpenProcess` is safe to invoke with a numeric PID; ownership is transferred to `ProcessWitness` below.
            let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid) };
            let handle = match handle {
                Ok(handle) => handle,
                // A natural, already-completed child can disappear between listing and open.
                // It is historical accounting, not an unresolved active process handle.
                Err(error) if error.code().0 as u32 == 0x80070057 => continue,
                Err(error) => return Err(error.into()),
            };
            let mut witness = ProcessWitness { pid, created: 0, handle };
            let mut owned = Default::default();
            let (mut created, mut exited, mut kernel, mut user) =
                (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
            // SAFETY: `handle` is owned by `witness` and `self.job` is live; output pointers are valid stack locals.
            unsafe {
                IsProcessInJob(handle, Some(self.job), &mut owned)?;
                GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user)?;
            }
            if !owned.as_bool() {
                continue; // The listed PID was recycled outside this owned Job; it grants no authority.
            }
            witness.created = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
            if !members.witnesses.iter().any(|member| member.pid == pid && member.created == witness.created) {
                if members.witnesses.len() >= MAX_RETAINED_PROCESS_HANDLES {
                    bail!("Prime reached its bounded pending process-handle inventory");
                }
                members.witnesses.push(witness);
            }
        }
        Ok(())
    }
    fn observe_members(&self) -> Result<()> {
        let mut members = self.members.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Err(error) = self.capture_members(&mut members) {
            members.error.get_or_insert_with(|| error.to_string());
            return Err(error);
        }
        Ok(())
    }
    fn exited(&self) -> bool {
        // SAFETY: `self.process` is an owned Win32 process handle opened with `PROCESS_SYNCHRONIZE`.
        unsafe { WaitForSingleObject(self.process, 0) == WAIT_OBJECT_0 }
    }
    fn drained(&self) -> Result<bool> {
        let _ = self.observe_members();
        let members = self.members.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: live owned Job handle and correctly sized writable accounting structure.
        unsafe {
            QueryInformationJobObject(
                Some(self.job),
                JobObjectBasicAccountingInformation,
                &mut accounting as *mut _ as *mut _,
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                None,
            )?;
        }
        if self.exited() && accounting.ActiveProcesses == 0 && members.witnesses.is_empty() {
            if let Some(error) = &members.error {
                tracing::warn!("Prime job drained after earlier member-observation error: {error}");
            }
            return Ok(true);
        }
        if let Some(error) = &members.error {
            bail!("Prime could not retain complete active-member ownership: {error}");
        }
        Ok(false)
    }
}
impl Drop for NativeJob {
    fn drop(&mut self) {
        self.kill();
        // SAFETY: `self.process` and `self.job` are owned exclusively by `NativeJob` and closed once on drop.
        unsafe {
            let _ = CloseHandle(self.process);
            let _ = CloseHandle(self.job);
        }
    }
}

struct Control {
    identity: KernelProcessIdentity,
    pid: u32,
    job: NativeJob,
    context: Arc<PrimeRunContext>,
    stop: CancellationToken,
    input_stop: CancellationToken,
    exit: tokio::sync::watch::Receiver<Option<std::result::Result<KernelProcessExit, String>>>,
    closers: Vec<mxc::StreamCloser>,
    readers_done: AtomicUsize,
    stopped: AtomicBool,
}
impl KernelProcessControl for Control {
    fn identity(&self) -> &KernelProcessIdentity {
        &self.identity
    }
    fn diagnostic_pid(&self) -> Option<u32> {
        Some(self.pid)
    }
    fn interrupt(&self) -> Result<()> {
        self.context.check(None, None)
    }
    fn terminate_tree(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.stop.cancel();
        self.input_stop.cancel();
        self.job.kill();
        for closer in &self.closers {
            closer.close();
        }
    }
    fn wait(self: Arc<Self>) -> ProcessFuture<KernelProcessExit> {
        Box::pin(async move {
            let mut exit = self.exit.clone();
            loop {
                if let Some(result) = exit.borrow().clone() {
                    return result.map_err(anyhow::Error::msg);
                }
                if exit.changed().await.is_err() {
                    bail!("Prime process supervisor lost its owned exit state");
                }
            }
        })
    }
}
impl Drop for Control {
    fn drop(&mut self) {
        self.terminate_tree();
    }
}

// An SDK process also needs a kill guard until Control takes ownership. Errors during attach or
// pipe acquisition must never leave the trusted bootstrap waiting outside host limits.
struct PendingProcess(Option<mxc::MxcProcess>);
impl Drop for PendingProcess {
    fn drop(&mut self) {
        if let Some(process) = &mut self.0 {
            let _ = process.kill();
            let deadline = Instant::now() + CLEANUP;
            while Instant::now() < deadline {
                if !matches!(process.try_wait(), Ok(None)) {
                    break;
                }
                thread::sleep(POLL);
            }
        }
    }
}

fn spawn(
    context: Arc<PrimeRunContext>,
    request: KernelLaunchRequest,
    runtime: tokio::runtime::Handle,
) -> Result<KernelProcess> {
    context.check(request.session_id.as_deref(), None)?;
    let mut pending = PendingProcess(Some(
        mxc::spawn(build_request(&context)?, mxc::SpawnOptions::default())
            .map_err(|e| anyhow::anyhow!("Prime contained runtime setup failed ({}): {}", e.code, e.message))?,
    ));
    let process = pending.0.as_mut().unwrap();
    let job = NativeJob::attach(process).context(
        "This Windows host could not enforce Prime's native Job limits; execution stopped before model code",
    )?;
    let closers = vec![
        process.stdout_closer().context("Prime stdout cancellation handle missing")?,
        process.stderr_closer().context("Prime stderr cancellation handle missing")?,
    ];
    let mut stdin = process.take_stdin().context("Prime stdin missing")?;
    let stdout = process.take_stdout().context("Prime stdout missing")?;
    let stderr = process.take_stderr().context("Prime stderr missing")?;
    let (exit_tx, exit) = tokio::sync::watch::channel(None);
    let control = Arc::new(Control {
        identity: KernelProcessIdentity { generation: request.generation, nonce: uuid::Uuid::new_v4().to_string() },
        pid: process.id(),
        job,
        context: context.clone(),
        stop: CancellationToken::new(),
        input_stop: CancellationToken::new(),
        exit,
        closers,
        readers_done: AtomicUsize::new(0),
        stopped: AtomicBool::new(false),
    });
    context.register(control.clone(), control.exit.clone())?;
    #[cfg(all(test, feature = "prime-runtime-mxc-tests"))]
    QUALIFICATION_CONTROLS.lock().unwrap().push(Arc::downgrade(&control));
    context.check(request.session_id.as_deref(), None)?;
    if request.signal.as_ref().is_some_and(|signal| signal.is_aborted()) {
        bail!("Prime startup cancelled at the native Job gate");
    }
    // The byte cannot be forged by files in the writable scratch namespace.
    stdin.write_all(b"!")?;
    stdin.flush()?;
    let input = input_bridge(stdin, control.clone(), runtime.clone());
    let output = output_bridge(stdout, control.clone(), runtime.clone());
    let errors = output_bridge(stderr, control.clone(), runtime);
    let mut process = pending;
    let supervisor = control.clone();
    let supervised = thread::Builder::new().name("prime-process-supervisor".into()).spawn(move || {
        let mut error = None;
        let exit = loop {
            if let Err(reason) = supervisor.job.observe_members() {
                error.get_or_insert_with(|| format!("Prime Job member observation failed: {reason}"));
                supervisor.terminate_tree();
            }
            // The manager owns cancellation of the startup wait, including the handshake.
            // Its caller's token can retire after readiness without ending this run's kernel.
            if context.cancel().is_cancelled() {
                supervisor.terminate_tree();
            }
            match process.0.as_mut().unwrap().try_wait() {
                Ok(Some(code)) => break KernelProcessExit { code: Some(code), signal: None },
                Ok(None) => {}
                Err(reason) => {
                    error = Some(format!("Prime owned process wait failed: {reason}"));
                    supervisor.terminate_tree();
                    break KernelProcessExit { code: None, signal: None };
                }
            }
            thread::sleep(POLL);
        };
        // Natural exit still drains the final protocol/stderr bytes. Kill every descendant
        // first, cancel the input pump, then reserve the closer backstop for the drain bound.
        supervisor.job.kill();
        supervisor.input_stop.cancel();
        let deadline = Instant::now() + CLEANUP;
        while Instant::now() < deadline
            && (!supervisor.job.drained().unwrap_or(false) || supervisor.readers_done.load(Ordering::SeqCst) != 3)
        {
            thread::sleep(POLL);
        }
        if !supervisor.job.drained().unwrap_or(false) || supervisor.readers_done.load(Ordering::SeqCst) != 3 {
            supervisor.terminate_tree();
            let deadline = Instant::now() + Duration::from_millis(500);
            while Instant::now() < deadline
                && (!supervisor.job.drained().unwrap_or(false) || supervisor.readers_done.load(Ordering::SeqCst) != 3)
            {
                thread::sleep(POLL);
            }
            if !supervisor.job.drained().unwrap_or(false) || supervisor.readers_done.load(Ordering::SeqCst) != 3 {
                error = Some("Prime whole-Job/pipe cleanup exceeded the host bound".into());
            }
        }
        // Asset/directory leases remain retained by supervisor/context until cleanup finishes.
        let _ = exit_tx.send(Some(match error {
            Some(error) => Err(error),
            None => Ok(exit),
        }));
        // A failed deadline is reported promptly, but is never permission to release immutable
        // asset leases while an independent-stdio descendant may still execute. Retain owned
        // handles/context and keep terminating until the Job's accounting proves quiescence.
        while !supervisor.job.drained().unwrap_or(false) {
            supervisor.job.kill();
            thread::sleep(Duration::from_millis(50));
        }
    });
    if let Err(error) = supervised {
        control.terminate_tree();
        return Err(error.into());
    }
    Ok(KernelProcess {
        stdin: Some(Box::new(input)),
        stdout: Some(Box::new(output)),
        stderr: Some(Box::new(errors)),
        control,
    })
}

struct BridgeDone(Arc<Control>);
impl Drop for BridgeDone {
    fn drop(&mut self) {
        self.0.readers_done.fetch_add(1, Ordering::SeqCst);
    }
}
fn input_bridge(
    mut pipe: Box<dyn Write + Send>,
    control: Arc<Control>,
    runtime: tokio::runtime::Handle,
) -> tokio::io::DuplexStream {
    let (client, mut worker) = tokio::io::duplex(PIPE_BYTES);
    thread::spawn(move || {
        let _done = BridgeDone(control.clone());
        let mut chunk = [0u8; 8192];
        loop {
            let read = runtime.block_on(async { tokio::select! { biased; _ = control.input_stop.cancelled() => Ok(0), read = worker.read(&mut chunk) => read } });
            match read {
                Ok(0) | Err(_) => {
                    if !control.input_stop.is_cancelled() {
                        control.terminate_tree();
                    }
                    break;
                }
                Ok(n) => {
                    if pipe.write_all(&chunk[..n]).and_then(|_| pipe.flush()).is_err() {
                        control.terminate_tree();
                        break;
                    }
                }
            }
        }
    });
    client
}
fn output_bridge(
    mut pipe: Box<dyn Read + Send>,
    control: Arc<Control>,
    runtime: tokio::runtime::Handle,
) -> tokio::io::DuplexStream {
    let (client, mut worker) = tokio::io::duplex(PIPE_BYTES);
    thread::spawn(move || {
        let _done = BridgeDone(control.clone());
        let mut chunk = [0u8; 8192];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let wrote = runtime.block_on(async { tokio::select! { biased; _ = control.stop.cancelled() => Ok(()), wrote = worker.write_all(&chunk[..n]) => wrote } });
                    if wrote.is_err() || control.stop.is_cancelled() {
                        break;
                    }
                }
            }
        }
    });
    client
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn prime_run_drain_waits_for_queued_root_and_child_startup() {
        for (nested, abandoned) in [(false, false), (true, false), (false, true), (true, true)] {
            let (_assets, scratch, root, _authority) =
                super::super::host_tests::owner(super::super::host::ExecutionBudget::new("budget".into(), 1), false);
            let context = if nested {
                let path = scratch.path().join("pending-child");
                std::fs::create_dir(&path).unwrap();
                root.child_session("pending-child".into(), &path).unwrap()
            } else {
                root.clone()
            };
            let (entered, ready) = tokio::sync::oneshot::channel();
            let entered = Mutex::new(Some(entered));
            let (release, released) = std::sync::mpsc::channel();
            let released = Mutex::new(released);
            let launcher = MxcKernelLauncher {
                context: context.clone(),
                startup_hook: Some(Arc::new(move || {
                    if let Some(entered) = entered.lock().unwrap().take() {
                        let _ = entered.send(());
                    }
                    let _ = released.lock().unwrap().recv();
                })),
            };
            let launch = tokio::spawn(launcher.launch(KernelLaunchRequest {
                generation: 1,
                session_id: Some(context.identity().prime_session_id.clone()),
                python: None,
                cwd: None,
                env: Default::default(),
                snapshot: None,
                signal: None,
            }));
            tokio::time::timeout(Duration::from_secs(2), ready).await.unwrap().unwrap();
            if abandoned {
                launch.abort();
            }
            let owner = root.clone();
            let drained = tokio::spawn(async move { owner.revoke_and_drain().await });
            while !root.cancel().is_cancelled() {
                tokio::task::yield_now().await;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            let finished_before_startup = drained.is_finished();
            release.send(()).unwrap();
            let result = launch.await;
            if abandoned {
                assert!(result.is_err(), "the async launch caller must be gone while blocking startup settles");
            } else {
                assert!(result.unwrap().is_err(), "revoked startup must never reach MXC model code");
            }
            drained.await.unwrap().unwrap();
            assert!(
                !finished_before_startup,
                "run drain must account for a contained startup still in flight (nested={nested}, abandoned={abandoned})"
            );
        }
    }
    #[test]
    fn prime_policy_is_exact_readonly_private_writes_offline_and_never_inherits_credentials() {
        let (root, manifest) = super::super::assets::tests::fixture();
        let assets =
            super::super::VerifiedPrimeAssets::verify(root.path(), manifest, &CancellationToken::new()).unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let context = PrimeRunContext::from_host_authorization(
            super::super::authority::tests::identity(),
            assets.clone(),
            scratch.path(),
            None,
            None,
            CancellationToken::new(),
        )
        .unwrap();
        let request = build_request(&context).unwrap();
        assert_eq!(request.inherit_default_environment, Some(false));
        assert!(request.ui.unwrap().disable);
        assert_eq!(request.filesystem.as_ref().unwrap().readonly_paths.len(), assets.files().len());
        assert_eq!(request.filesystem.unwrap().readwrite_paths, vec![text(context.scratch())]);
        let environment = request.environment.unwrap();
        let executable_path = &environment.iter().find(|(name, _)| name == "PATH").unwrap().1;
        assert_eq!(
            std::env::split_paths(executable_path).collect::<Vec<_>>(),
            vec![assets.root().to_path_buf(), assets.file("git/bin")]
        );
        assert!(environment.iter().any(|(name, value)| name == "PATHEXT" && value == ".EXE"));
        assert!(!environment
            .iter()
            .any(|(name, _)| name.contains("KEY") || name.contains("TOKEN") || name == "PYTHONPATH"));
        let network = request.network.unwrap();
        assert_eq!(network.egress.unwrap().default, Some(mxc::NetworkAction::Deny));
        let ingress = network.ingress.unwrap();
        assert_eq!(ingress.default, Some(mxc::NetworkAction::Deny));
        assert_eq!(ingress.host_loopback, Some(mxc::NetworkAction::Deny));
        let mxc::Containment::ProcessContainer(config) = request.containment else {
            panic!("process container required")
        };
        assert!(!config.learning_mode && config.capabilities.is_empty());
        assert_eq!(MEMORY_BYTES, 2 * 1024 * 1024 * 1024);
        assert_eq!(MAX_PROCESSES, 8);
    }
}
