//! Qualification-only executable. Never linked by or dispatched from the product.
mod assets;
mod protocol;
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
fn path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
fn request(root: &Path, scratch: &Path, files: Vec<String>) -> mxc::ContainerRequest {
    let bootstrap = if cfg!(feature = "kernel-protocol") {
        "kernel-probe.py"
    } else {
        "probe.py"
    };
    let mut req = mxc::ContainerRequest::new(format!(
        "\"{}\" -I -B \"{}\" \"{}\"",
        root.join("python.exe").display(),
        root.join(bootstrap).display(),
        scratch.display()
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
    req.containment = mxc::Containment::ProcessContainer(config);
    req.timeout_ms = Some(60_000);
    req.ui = Some(mxc::UiPolicy {
        disable: true,
        clipboard: mxc::ClipboardPolicy::None,
        allow_input_injection: false,
    });
    req.filesystem = Some(mxc::FilesystemPolicy {
        readonly_paths: files,
        readwrite_paths: vec![path(scratch)],
        denied_paths: vec![],
        clear_policy_on_exit: Some(true),
    });
    req.network = Some(mxc::NetworkPolicy {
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
    req.working_directory = Some(path(scratch));
    req.inherit_default_environment = Some(false);
    req.environment = Some(vec![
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
    ]);
    req.environment.as_mut().unwrap().push((
        "OPENSSL_MODULES".into(),
        path(&root.join("openssl-modules")),
    ));
    req.environment.as_mut().unwrap().extend([
        (
            "PRIME_AGENT_BASH_SHELL".into(),
            path(&root.join("powershell/pwsh-headless.exe")),
        ),
        ("HELIOS_PRIME_NATIVE_POWERSHELL".into(), "1".into()),
        (
            "HELIOS_PRIME_KERNEL_PYTHON".into(),
            path(&root.join("python.exe")),
        ),
        ("NoDefaultCurrentDirectoryInExePath".into(), "1".into()),
        ("HOME".into(), path(scratch)),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        (
            "GIT_CONFIG_GLOBAL".into(),
            path(&scratch.join("no-global-gitconfig")),
        ),
        ("GIT_EXEC_PATH".into(), path(&root.join("git/bin"))),
        (
            "GIT_TEMPLATE_DIR".into(),
            path(&root.join("git/share/git-core/templates")),
        ),
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
    ]);
    req
}
fn verify(root: &Path) -> Result<(Vec<String>, assets::AssetLocks)> {
    let mut leases = assets::AssetLocks::new(root)?;
    let mut manifest: serde_json::Value = serde_json::from_str(include_str!(
        "../../../src-tauri/analysis-runtime.lock.json"
    ))?;
    manifest["files"]
        .as_object_mut()
        .ok_or("invalid core manifest")?
        .retain(|name, _| !name.contains('/') && name != "bootstrap.py");
    if cfg!(feature = "source-runtime") {
        let candidate: serde_json::Value =
            serde_json::from_str(include_str!("../candidate-runtime.lock.json"))?;
        for (name, expected) in candidate["files"]
            .as_object()
            .ok_or("invalid candidate lock")?
        {
            manifest["files"][name] = expected.clone();
        }
    }
    let files = manifest["files"].as_object().ok_or("invalid manifest")?;
    let mut paths = Vec::new();
    for (name, expected) in files {
        if name.contains(['\\', ':'])
            || Path::new(name)
                .components()
                .any(|part| !matches!(part, std::path::Component::Normal(_)))
        {
            return Err("unsafe manifest name".into());
        }
        let full = root.join(name);
        let bytes = leases.read(&full)?;
        if bytes.len() as u64 != expected["size"].as_u64().ok_or("missing asset size")? {
            return Err(format!("runtime size mismatch: {name}").into());
        }
        if hex::encode(Sha256::digest(&bytes))
            != expected["sha256"].as_str().ok_or("missing hash")?
        {
            return Err(format!("runtime hash mismatch: {name}").into());
        }
        paths.push(path(&full));
    }
    if leases.read(&root.join("probe.py"))? != include_bytes!("../bootstrap.py") {
        return Err("bootstrap differs from compiled trusted probe".into());
    }
    paths.push(path(&root.join("probe.py")));
    if cfg!(feature = "kernel-protocol") {
        if leases.read(&root.join("kernel-probe.py"))? != include_bytes!("../kernel_bootstrap.py") {
            return Err("kernel bootstrap differs from compiled trusted probe".into());
        }
        paths.push(path(&root.join("kernel-probe.py")));
        if leases.read(&root.join("mxc_asyncio.py"))? != include_bytes!("../mxc_asyncio.py") {
            return Err("asyncio adapter differs from compiled trusted probe".into());
        }
        paths.push(path(&root.join("mxc_asyncio.py")));
        if leases.read(&root.join("pywin32_smoke.py"))?
            != include_bytes!("../../pywin32-headless/contained_smoke.py")
        {
            return Err("pywin32 smoke differs from compiled trusted probe".into());
        }
        paths.push(path(&root.join("pywin32_smoke.py")));
        if leases.read(&root.join("git_smoke.py"))? != include_bytes!("../git_smoke.py") {
            return Err("Git smoke differs from compiled trusted probe".into());
        }
        paths.push(path(&root.join("git_smoke.py")));
    }
    Ok((paths, leases))
}
fn run() -> Result<()> {
    let folder = if cfg!(feature = "source-runtime") {
        "runtime-candidate"
    } else {
        "runtime"
    };
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../src-tauri/target/prime-compatibility")
        .join(folder)
        .canonicalize()?;
    // The SDK needs ordinary DOS paths, not the canonical extended path prefix.
    let root = PathBuf::from(path(&root).trim_start_matches(r"\\?\"));
    let scratch = root
        .parent()
        .ok_or("missing parent")?
        .join(format!("scratch-{}", std::process::id()));
    fs::create_dir(&scratch)?;
    let loopback = std::net::TcpListener::bind("127.0.0.1:0")?;
    fs::write(
        scratch.join(".loopback-port"),
        loopback.local_addr()?.port().to_string(),
    )?;
    let (files, _asset_leases) = verify(&root)?;
    println!(
        "runtime={} memory_bytes={MEMORY} process_cap={PROCESSES}",
        root.display()
    );
    println!("platform={:?}", mxc::platform_support());
    run_probe(&root, &scratch, files.clone(), false)?;
    if cfg!(feature = "kernel-protocol") {
        fs::remove_file(scratch.join(".limits-ready"))?;
        run_probe(&root, &scratch, files, true)?;
    }
    Ok(())
}
fn run_probe(root: &Path, scratch: &Path, files: Vec<String>, restore: bool) -> Result<()> {
    std::env::set_var("HELIOS_PRIME_PROBE_SECRET", "must-not-reach-kernel");
    let spawned = mxc::spawn(
        request(&root, &scratch, files),
        mxc::SpawnOptions::default(),
    );
    std::env::remove_var("HELIOS_PRIME_PROBE_SECRET");
    let mut process = spawned?;
    let execution = (|| -> Result<()> {
        let limits = Limits::attach(process.id())?;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(scratch.join(".limits-ready"))?;
        println!("native_job_attached=true pid={}", process.id());
        let input = process.take_stdin();
        let out_closer = process.stdout_closer();
        let err_closer = process.stderr_closer();
        let out = process.take_stdout();
        let err = process.take_stderr();
        let capture = |stream: Option<Box<dyn Read + Send>>| {
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let mut data = Vec::new();
                if let Some(mut stream) = stream {
                    let mut chunk = [0u8; 8192];
                    loop {
                        match stream.read(&mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                let keep = n.min(65536usize.saturating_sub(data.len()));
                                data.extend_from_slice(&chunk[..keep]);
                            }
                        }
                    }
                }
                let _ = tx.send(data);
            });
            rx
        };
        let err = capture(err);
        let read =
            |rx: mpsc::Receiver<Vec<u8>>, closer: Option<mxc::StreamCloser>| -> Result<Vec<u8>> {
                match rx.recv_timeout(Duration::from_secs(2)) {
                    Ok(data) => Ok(data),
                    Err(_) => {
                        if let Some(closer) = closer {
                            closer.close();
                        }
                        rx.recv_timeout(Duration::from_secs(1))
                            .map_err(|_| "pipe reader timeout".into())
                    }
                }
            };
        if cfg!(feature = "kernel-protocol") {
            let input = input.ok_or("kernel stdin missing")?;
            let out = out.ok_or("kernel stdout missing")?;
            let outcome = if restore {
                protocol::restore_fresh(input, out, scratch).map(|_| None)
            } else {
                protocol::exercise(input, out, scratch).map(Some)
            };
            if outcome.is_err() {
                eprintln!("kernel_exit_before_teardown={:?}", process.try_wait());
            }
            if let Ok(Some(children)) = &outcome {
                for child in children {
                    child.assert_owned(limits.0)?;
                }
            }
            if restore && outcome.is_ok() {
                let deadline = Instant::now() + Duration::from_secs(3);
                loop {
                    if let Some(code) = process.try_wait()? {
                        if code != 0 {
                            return Err(format!("Restored kernel shutdown failed: {code}").into());
                        }
                        println!("prime_restored_kernel_shutdown=true");
                        break;
                    }
                    if Instant::now() >= deadline {
                        return Err(
                            "Restored kernel did not shut down at the protocol deadline".into()
                        );
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            }
            drop(limits);
            let _ = process.kill();
            let _ = process.wait();
            eprintln!("{}", String::from_utf8_lossy(&read(err, err_closer)?));
            for name in [
                "kernel-startup-error.txt",
                "kernel-stages.txt",
                "kernel-stack.txt",
            ] {
                if let Ok(text) = assets::diagnostic(scratch, name) {
                    eprintln!("{name}:\n{text}");
                }
            }
            if let Some(children) = outcome? {
                for child in children {
                    child.assert_stopped()?;
                }
                println!("prime_contained_process_tree_stopped=true");
            }
            return Ok(());
        }
        drop(input);
        let out = capture(out);
        let deadline = Instant::now() + Duration::from_secs(25);
        let code = loop {
            if let Some(code) = process.try_wait()? {
                break code;
            }
            if Instant::now() >= deadline {
                return Err("probe timeout".into());
            }
            thread::sleep(Duration::from_millis(20));
        };
        drop(limits); // Terminate descendants before collecting inherited pipes.
        println!("{}", String::from_utf8_lossy(&read(out, out_closer)?));
        eprintln!("{}", String::from_utf8_lossy(&read(err, err_closer)?));
        println!("probe_exit_code={code}");
        if code != 0 {
            return Err(
                "mandatory CPython import compatibility gate failed; later Prime stages blocked"
                    .into(),
            );
        }
        Err("CPython prerequisites passed; full Prime protocol/Bash/cancel/snapshot gates have not been implemented or qualified".into())
    })();
    let _ = process.kill();
    let _ = process.wait();
    execution
}
fn main() {
    if let Err(error) = run() {
        eprintln!("PRIME_COMPATIBILITY_BLOCKED: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_policy_is_offline_readonly_and_child_bounded() {
        let req = request(
            Path::new(r"C:\runtime"),
            Path::new(r"C:\scratch"),
            vec![r"C:\runtime\python.exe".into()],
        );
        assert_eq!(req.inherit_default_environment, Some(false));
        assert!(req.ui.unwrap().disable);
        assert_eq!(req.filesystem.unwrap().readwrite_paths, [r"C:\scratch"]);
        let network = req.network.unwrap();
        assert_eq!(
            network.egress.unwrap().default,
            Some(mxc::NetworkAction::Deny)
        );
        assert_eq!(
            network.ingress.unwrap().host_loopback,
            Some(mxc::NetworkAction::Deny)
        );
        assert!(PROCESSES > 1 && PROCESSES <= 8);
        let mxc::Containment::ProcessContainer(config) = req.containment else {
            panic!("strict backend required")
        };
        assert!(!config.learning_mode);
        assert!(config.capabilities.is_empty());
    }
}
