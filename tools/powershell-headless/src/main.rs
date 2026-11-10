//! Fixed diagnostic marker only. Not linked to or dispatched by the product.
use mxc_sdk::v1 as mxc;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    mem::size_of,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{
        JobObjects::*,
        Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE},
    },
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const MEMORY: usize = 2 * 1024 * 1024 * 1024;
const PROCESSES: u32 = 8;
#[cfg(feature = "timezone-label-runtime")]
const CANDIDATE: &str = "powershell-corelib-labels";
#[cfg(all(
    feature = "memory-apiset-runtime",
    not(feature = "timezone-label-runtime")
))]
const CANDIDATE: &str = "powershell-corelib-memory";
#[cfg(all(feature = "com-apiset-runtime", not(feature = "memory-apiset-runtime")))]
const CANDIDATE: &str = "powershell-corelib-com";
#[cfg(all(feature = "corelib-runtime", not(feature = "com-apiset-runtime")))]
const CANDIDATE: &str = "powershell-corelib";
#[cfg(not(any(feature = "corelib-runtime", feature = "com-apiset-runtime")))]
const CANDIDATE: &str = "powershell-trace";
struct Limits(HANDLE);
impl Drop for Limits {
    fn drop(&mut self) {
        unsafe {
            let _ = TerminateJobObject(self.0, 1);
            let _ = CloseHandle(self.0);
        }
    }
}
impl Limits {
    fn attach(pid: u32) -> Result<Self> {
        unsafe {
            let job = Self(CreateJobObjectW(None, None)?);
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_JOB_MEMORY
                | JOB_OBJECT_LIMIT_PROCESS_MEMORY
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            info.BasicLimitInformation.ActiveProcessLimit = PROCESSES;
            info.ProcessMemoryLimit = MEMORY;
            info.JobMemoryLimit = MEMORY;
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )?;
            let process = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid)?;
            let result = AssignProcessToJobObject(job.0, process);
            let _ = CloseHandle(process);
            result?;
            Ok(job)
        }
    }
}
fn path(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}
fn request(root: &Path, scratch: &Path, files: Vec<String>) -> mxc::ContainerRequest {
    let mut request = mxc::ContainerRequest::new(format!(
        "\"{}\" -NoLogo -NoProfile -NonInteractive -Mta -Command \"'HELIOS_PRIME_SHELL_OK'\"",
        root.join("pwsh-headless.exe").display()
    ));
    let mut config = mxc::configs::ProcessContainerConfig::default();
    let mut filesystem = mxc::configs::ProcessContainerFilesystem::default();
    let mut directories = std::collections::BTreeSet::from([path(root)]);
    for file in &files {
        let mut parent = Path::new(file).parent();
        while let Some(directory) = parent.filter(|p| p.starts_with(root)) {
            directories.insert(path(directory));
            parent = directory.parent();
        }
    }
    filesystem.enumerate_paths = directories.into_iter().collect();
    config.filesystem = Some(filesystem);
    request.containment = mxc::Containment::ProcessContainer(config);
    request.timeout_ms = Some(60_000);
    request.ui = Some(mxc::UiPolicy {
        disable: true,
        clipboard: mxc::ClipboardPolicy::None,
        allow_input_injection: false,
    });
    request.filesystem = Some(mxc::FilesystemPolicy {
        readonly_paths: files,
        readwrite_paths: vec![path(scratch)],
        denied_paths: vec![],
        clear_policy_on_exit: Some(true),
    });
    request.network = Some(mxc::NetworkPolicy {
        egress: Some(mxc::NetworkEgressPolicy {
            default: Some(mxc::NetworkAction::Deny),
            allow: None,
            deny: None,
        }),
        ingress: Some(mxc::NetworkIngressPolicy {
            default: Some(mxc::NetworkAction::Deny),
            host_loopback: Some(mxc::NetworkAction::Deny),
        }),
        runtime_config: None,
    });
    request.working_directory = Some(path(scratch));
    request.inherit_default_environment = Some(false);
    request.environment = Some(vec![
        ("SystemRoot".into(), r"C:\Windows".into()),
        ("windir".into(), r"C:\Windows".into()),
        ("LOCALAPPDATA".into(), path(scratch)),
        ("TEMP".into(), path(scratch)),
        ("TMP".into(), path(scratch)),
        ("USERPROFILE".into(), path(scratch)),
        ("DOTNET_EnableDiagnostics".into(), "0".into()),
        ("POWERSHELL_TELEMETRY_OPTOUT".into(), "1".into()),
        ("POWERSHELL_UPDATECHECK".into(), "Off".into()),
        (
            "PSModuleAnalysisCachePath".into(),
            path(&scratch.join("module-analysis-cache")),
        ),
        ("HELIOS_HEADLESS_TRACE".into(), "1".into()),
        (
            "HELIOS_HEADLESS_LIMITS_GATE".into(),
            path(&scratch.join(".limits-ready")),
        ),
        ("DOTNET_HOST_TRACE".into(), "1".into()),
        ("DOTNET_HOST_TRACE_VERBOSITY".into(), "4".into()),
    ]);
    #[cfg(feature = "startup-trace")]
    request.environment.as_mut().unwrap().push((
        "DOTNET_STARTUP_HOOKS".into(),
        path(&root.join("HeliosStartupTrace.dll")),
    ));
    request
}
fn verify(root: &Path) -> Result<Vec<String>> {
    #[cfg(not(any(feature = "corelib-runtime", feature = "com-apiset-runtime")))]
    let manifest: serde_json::Value = serde_json::from_str(include_str!(
        "../../../src-tauri/target/dotnet-prime/powershell-trace-sha256.json"
    ))?;
    #[cfg(all(feature = "corelib-runtime", not(feature = "com-apiset-runtime")))]
    let manifest: serde_json::Value = serde_json::from_str(include_str!(
        "../../../src-tauri/target/dotnet-prime/powershell-corelib-sha256.json"
    ))?;
    #[cfg(all(feature = "com-apiset-runtime", not(feature = "memory-apiset-runtime")))]
    let manifest: serde_json::Value = serde_json::from_str(include_str!(
        "../../../src-tauri/target/dotnet-prime/powershell-corelib-com-sha256.json"
    ))?;
    #[cfg(all(
        feature = "memory-apiset-runtime",
        not(feature = "timezone-label-runtime")
    ))]
    let manifest: serde_json::Value = serde_json::from_str(include_str!(
        "../../../src-tauri/target/dotnet-prime/powershell-corelib-memory-sha256.json"
    ))?;
    #[cfg(feature = "timezone-label-runtime")]
    let manifest: serde_json::Value = serde_json::from_str(include_str!(
        "../../../src-tauri/target/dotnet-prime/powershell-corelib-labels-sha256.json"
    ))?;
    let mut files = Vec::new();
    for (name, expected) in manifest.as_object().ok_or("invalid candidate manifest")? {
        if name.contains(['\\', ':'])
            || Path::new(name)
                .components()
                .any(|p| !matches!(p, std::path::Component::Normal(_)))
        {
            return Err("unsafe manifest path".into());
        }
        let full = root.join(name);
        let bytes = fs::read(&full)?;
        if hex::encode(Sha256::digest(bytes)) != expected.as_str().ok_or("invalid hash")? {
            return Err(format!("candidate hash mismatch {name}").into());
        }
        files.push(path(&full));
    }
    #[cfg(feature = "startup-trace")]
    {
        let trace = root.join("HeliosStartupTrace.dll");
        if fs::read(&trace)?
            != include_bytes!(
                "../../../src-tauri/target/dotnet-prime/startup-trace/HeliosStartupTrace.dll"
            )
        {
            return Err("Diagnostic startup hook differs from compiled artifact".into());
        }
        files.push(path(&trace));
    }
    Ok(files)
}
fn capture(stream: Option<Box<dyn Read + Send>>) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut data = Vec::new();
        if let Some(mut stream) = stream {
            let mut chunk = [0u8; 8192];
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        data.extend_from_slice(&chunk[..n]);
                        if data.len() > 1024 * 1024 {
                            data.drain(..data.len() - 1024 * 1024);
                        }
                    }
                }
            }
        }
        let _ = tx.send(data);
    });
    rx
}
fn run() -> Result<()> {
    let work = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../src-tauri/target/dotnet-prime")
        .canonicalize()?;
    let work = PathBuf::from(path(&work).trim_start_matches(r"\\?\"));
    let root = work.join(CANDIDATE);
    let scratch = work.join(format!("strict-scratch-{}", std::process::id()));
    fs::create_dir(&scratch)?;
    let files = verify(&root)?;
    println!(
        "candidate={} exact_readonly_files={} native_job_memory={} native_job_processes={}",
        root.display(),
        files.len(),
        MEMORY,
        PROCESSES
    );
    let mut process = mxc::spawn(
        request(&root, &scratch, files),
        mxc::SpawnOptions::default(),
    )?;
    let limits = match Limits::attach(process.id()) {
        Ok(limits) => limits,
        Err(error) => {
            let _ = process.kill();
            let _ = process.wait();
            return Err(error);
        }
    };
    fs::write(scratch.join(".limits-ready"), b"native-job-attached")?;
    println!(
        "native_job_attached=true pid={} scratch={}",
        process.id(),
        scratch.display()
    );
    drop(process.take_stdin());
    let out = capture(process.take_stdout());
    let err = capture(process.take_stderr());
    let start = Instant::now();
    let mut timed_out = false;
    let code = loop {
        if let Some(code) = process.try_wait()? {
            break code;
        }
        if start.elapsed() > Duration::from_secs(55) {
            timed_out = true;
            let _ = process.kill();
            break -1;
        }
        thread::sleep(Duration::from_millis(20));
    };
    drop(limits);
    let _ = process.kill();
    let _ = process.wait();
    let stdout = out.recv_timeout(Duration::from_secs(3))?;
    let stderr = err.recv_timeout(Duration::from_secs(3))?;
    fs::write(scratch.join("stdout.log"), &stdout)?;
    fs::write(scratch.join("stderr.log"), &stderr)?;
    println!(
        "elapsed_seconds={:.3} timed_out={} exit_code={} stdout={:?}",
        start.elapsed().as_secs_f64(),
        timed_out,
        code,
        String::from_utf8_lossy(&stdout)
    );
    let tail = stderr.len().saturating_sub(10000);
    println!(
        "stderr_tail={}\nlogs={}",
        String::from_utf8_lossy(&stderr[tail..]),
        scratch.display()
    );
    if timed_out || code != 0 || String::from_utf8_lossy(&stdout).trim() != "HELIOS_PRIME_SHELL_OK"
    {
        return Err("strict contained marker did not pass".into());
    }
    Ok(())
}
fn main() {
    if let Err(error) = run() {
        eprintln!("HEADLESS_PROBE_FAILED: {error}");
        std::process::exit(1);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_policy() {
        let req = request(
            Path::new(r"C:\runtime"),
            Path::new(r"C:\scratch"),
            vec![r"C:\runtime\pwsh-headless.exe".into()],
        );
        assert!(req.ui.unwrap().disable);
        assert_eq!(req.inherit_default_environment, Some(false));
        assert_eq!(req.filesystem.unwrap().readwrite_paths, [r"C:\scratch"]);
        let net = req.network.unwrap();
        assert_eq!(net.egress.unwrap().default, Some(mxc::NetworkAction::Deny));
        assert_eq!(
            net.ingress.unwrap().host_loopback,
            Some(mxc::NetworkAction::Deny)
        );
        let mxc::Containment::ProcessContainer(config) = req.containment else {
            panic!("wrong backend")
        };
        assert!(config.capabilities.is_empty());
        assert!(!config.learning_mode);
    }
}
