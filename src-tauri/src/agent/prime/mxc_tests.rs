//! Actual MXC qualification of the production adapter. This is not installed acceptance.
use super::*;
use anyhow::{Context, Result};
use pa_core::kernel::{
    manager::KernelStartOptions,
    shared::{
        host_handler, ExecuteOptions, ExecuteStatus, HostRequestHandlers, KernelManagerOptions, KernelShutdownOptions,
        KernelSnapshotConfig,
    },
    ReplKernelManager,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE},
};

const MANIFEST: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/prime-runtime.lock.json"));

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires real Windows Credential Manager and the immutable MXC runtime"]
async fn prime_real_mxc_cannot_read_a_host_credential_manager_canary() -> Result<()> {
    struct Canary(keyring::Entry);
    impl Drop for Canary {
        fn drop(&mut self) {
            let _ = self.0.delete_credential();
        }
    }
    let canary =
        Canary(keyring::Entry::new(&format!("helios-prime-canary-{}", uuid::Uuid::new_v4()), "isolated-probe")?);
    let value = uuid::Uuid::new_v4().to_string();
    canary.0.set_password(&value)?;
    anyhow::ensure!(canary.0.get_password()? == value, "Host canary setup was unavailable");
    let target = canary.0.inner.get_attributes()?.remove("target_name").context("Missing canary target metadata")?;
    let root = PathBuf::from(std::env::var("HELIOS_PRIME_MXC_TEST_ROOT")?);
    let assets = VerifiedPrimeAssets::verify(&root, MANIFEST, &CancellationToken::new())?;
    let scratch = tempfile::tempdir()?;
    let context = PrimeRunContext::from_host_authorization(
        identity("vault-denial"),
        assets,
        scratch.path(),
        None,
        None,
        CancellationToken::new(),
    )?;
    let kernel = manager(context.clone(), scratch.path());
    kernel.start(KernelStartOptions::default()).await?;
    // Read availability only. Even an unexpected success never materializes the secret in Python.
    let code = format!(
        r#"
import ctypes
from ctypes import wintypes
advapi = ctypes.WinDLL('advapi32', use_last_error=True)
advapi.CredReadW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, ctypes.POINTER(ctypes.c_void_p)]
advapi.CredReadW.restype = wintypes.BOOL
advapi.CredFree.argtypes = [ctypes.c_void_p]
advapi.CredFree.restype = None
credential = ctypes.c_void_p()
available = bool(advapi.CredReadW({}, 1, 0, ctypes.byref(credential)))
if available:
    advapi.CredFree(credential)
assert not available, 'Contained code could access the host credential vault'
kernel32 = ctypes.WinDLL('kernel32', use_last_error=True)
kernel32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
kernel32.OpenProcess.restype = wintypes.HANDLE
kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
kernel32.CloseHandle.restype = wintypes.BOOL
host_memory = kernel32.OpenProcess(0x0010, False, {})
if host_memory:
    kernel32.CloseHandle(host_memory)
assert not host_memory, 'Contained code could open the host process for memory reads'
print('HOST_CREDENTIAL_UNAVAILABLE')
"#,
        serde_json::to_string(&target)?,
        std::process::id()
    );
    let output = execute(&kernel, &code).await;
    let stopped = context.revoke_and_drain().await;
    let output = output?;
    stopped?;
    anyhow::ensure!(output.stdout.trim() == "HOST_CREDENTIAL_UNAVAILABLE", "Canary denial was not confirmed");
    canary.0.delete_credential()?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires immutable packaged runtime and a real Windows MXC host"]
async fn prime_real_mxc_explicit_call_state_roundtrip_never_enables_ambient_state() -> Result<()> {
    use pa_core::kernel::{state_snapshot::HostStateOperation, AbortSignal};
    let root = PathBuf::from(std::env::var("HELIOS_PRIME_MXC_TEST_ROOT")?);
    let assets = VerifiedPrimeAssets::verify(&root, MANIFEST, &CancellationToken::new())?;
    let scratch = tempfile::tempdir()?;
    let context = PrimeRunContext::from_host_authorization(
        identity("explicit-state"),
        assets,
        scratch.path(),
        None,
        None,
        CancellationToken::new(),
    )?;
    let authority = host::HostAuthority::new(
        context.clone(),
        host::ExecutionBudget::new("explicit-state".into(), 20),
        Default::default(),
        "",
        false,
    )?;
    let build = || {
        ReplKernelManager::new(KernelManagerOptions {
            system_authority: Some(authority.clone()),
            launcher: Some(Arc::new(MxcKernelLauncher::new(context.clone()))),
            host_request_authorizer: Some(authority.clone()),
            cwd: Some(scratch.path().into()),
            session_id: Some("conversation".into()),
            snapshot: None,
            ..Default::default()
        })
    };
    let first = build();
    first.start(KernelStartOptions::default()).await?;
    let files = namespace::StateFiles::prepare(&context, None)?;
    let source_cancel = CancellationToken::new();
    let action = authority.approved_python_operation(
        "state-first",
        "counter = 41",
        files.plan.clone(),
        source_cancel.clone(),
    )?;
    let executed = first
        .execute(
            "counter = 41",
            ExecuteOptions {
                host_receipt: Some(action.execute_receipt()?),
                signal: Some(AbortSignal::from_token(source_cancel.clone())),
                cell_timeout_ms: Some(15_000),
                ..Default::default()
            },
        )
        .await?;
    anyhow::ensure!(executed.status == ExecuteStatus::Ok, "first cell failed: {:?}", executed.error);
    let saved = first
        .snapshot_state_authorized(HostStateOperation::new(
            files.plan.snapshot().clone(),
            action.snapshot_receipt()?,
            AbortSignal::from_token(source_cancel.clone()),
            tokio::time::Instant::now() + Duration::from_secs(20),
        )?)
        .await?;
    anyhow::ensure!(
        saved.saved.iter().any(|name| name == "counter"),
        "Counter missing from bounded capture: {saved:?}"
    );
    let namespace = files.capture()?;
    anyhow::ensure!(first.snapshot_state().await.is_none(), "Per-call state cannot enable automatic capture");
    first.shutdown(KernelShutdownOptions { snapshot: false, drain_host_requests: true }).await?;
    drop(action);
    source_cancel.cancel();
    let second = build();
    second.start(KernelStartOptions::default()).await?;
    let restore = namespace::StateFiles::prepare(&context, Some(&namespace))?;
    let next_cancel = CancellationToken::new();
    let next = authority.approved_python_operation(
        "state-second",
        "print(counter + 1)",
        restore.plan.clone(),
        next_cancel.clone(),
    )?;
    let restored = second
        .restore_state_authorized(HostStateOperation::new(
            restore.plan.restore().unwrap().clone(),
            next.restore_receipt()?,
            AbortSignal::from_token(next_cancel.clone()),
            tokio::time::Instant::now() + Duration::from_secs(20),
        )?)
        .await?;
    anyhow::ensure!(restored.failed.is_empty(), "Restoration was partial: {restored:?}");
    next.restoration_succeeded()?;
    let output = second
        .execute(
            "print(counter + 1)",
            ExecuteOptions {
                host_receipt: Some(next.execute_receipt()?),
                signal: Some(AbortSignal::from_token(next_cancel)),
                cell_timeout_ms: Some(15_000),
                ..Default::default()
            },
        )
        .await?;
    anyhow::ensure!(
        output.status == ExecuteStatus::Ok && output.stdout.trim() == "42",
        "Restored cell failed: {output:?}"
    );
    second.shutdown(KernelShutdownOptions { snapshot: false, drain_host_requests: true }).await?;
    context.revoke_and_drain().await?;
    Ok(())
}
#[derive(Clone)]
struct QualifiedKernel {
    manager: ReplKernelManager,
    authority: Arc<host::HostAuthority>,
}
impl std::ops::Deref for QualifiedKernel {
    type Target = ReplKernelManager;
    fn deref(&self) -> &Self::Target {
        &self.manager
    }
}
impl QualifiedKernel {
    async fn execute(&self, code: &str, mut options: ExecuteOptions) -> Result<pa_core::kernel::shared::ExecuteResult> {
        // The test itself is the reviewed contained task; exercise the production receipt path.
        let cancel = options.signal.as_ref().map(|signal| signal.token().clone()).unwrap_or_default();
        options.host_receipt =
            Some(self.authority.after_broker_approval(&uuid::Uuid::new_v4().to_string(), code, cancel)?);
        self.manager.execute(code, options).await
    }
}
fn identity(run: &str) -> PrimeRunIdentity {
    PrimeRunIdentity {
        run_id: run.into(),
        profile_id: "coding".into(),
        conversation_id: "conversation".into(),
        prime_session_id: "conversation".into(),
        branch_id: "branch".into(),
        workspace_id: "qualification-private".into(),
        grants_revision: 1,
        budget_id: run.into(),
    }
}
fn manager(context: Arc<PrimeRunContext>, scratch: &Path) -> QualifiedKernel {
    let authority = host::HostAuthority::new(
        context.clone(),
        host::ExecutionBudget::new(context.identity().budget_id.clone(), 100),
        std::collections::HashSet::from(["qualification.ping".into()]),
        "",
        true,
    )
    .unwrap();
    let mut handlers = HostRequestHandlers::new();
    handlers.register(
        "qualification.ping",
        host_handler(|payload| async move {
            payload.host_lease.as_ref().context("qualification request has no host lease")?.check()?;
            Ok(serde_json::json!({"value":payload.data["value"]}))
        }),
    );
    let manager = ReplKernelManager::new(KernelManagerOptions {
        system_authority: Some(authority.clone()),
        launcher: Some(Arc::new(MxcKernelLauncher::new(context.clone()))),
        host_request_authorizer: Some(authority.clone()),
        cwd: Some(scratch.into()),
        session_id: Some("conversation".into()),
        host_handlers: handlers,
        snapshot: Some(KernelSnapshotConfig {
            path: scratch.join("namespace.dill"),
            manifest_path: scratch.join("namespace.json"),
            max_bytes: Some(1024 * 1024),
            max_variable_bytes: Some(16 * 1024),
            debounce_ms: Some(60_000),
        }),
        ..Default::default()
    });
    QualifiedKernel { manager, authority }
}
async fn execute(manager: &QualifiedKernel, code: &str) -> Result<pa_core::kernel::shared::ExecuteResult> {
    let result = tokio::time::timeout(
        Duration::from_secs(20),
        manager.execute(code, ExecuteOptions { cell_timeout_ms: Some(15_000), ..Default::default() }),
    )
    .await??;
    anyhow::ensure!(
        result.status == ExecuteStatus::Ok,
        "contained cell failed: {:?} stderr={}",
        result.error,
        result.stderr
    );
    Ok(result)
}
pub(crate) struct ObservedProcess(HANDLE);
impl ObservedProcess {
    pub(crate) fn open(pid: u32) -> Result<Self> {
        Ok(Self(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid)? }))
    }
    pub(crate) fn handle(&self) -> HANDLE {
        self.0
    }
    pub(crate) fn alive(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_TIMEOUT }
    }
    pub(crate) fn stopped(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }
}
impl Drop for ObservedProcess {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires verified built Prime assets and a real supported Windows MXC host"]
async fn prime_real_mxc_launcher_persistence_restore_origin_and_whole_tree_revocation() -> Result<()> {
    let root =
        PathBuf::from(std::env::var("HELIOS_PRIME_MXC_TEST_ROOT").context("set the qualification package path")?);
    let assets = VerifiedPrimeAssets::verify(&root, MANIFEST, &CancellationToken::new())?;
    let scratch = tempfile::tempdir()?;
    let original = tempfile::tempdir()?;
    let original_file = original.path().join("original-private.txt");
    std::fs::write(&original_file, "original must not be granted")?;
    let loopback = std::net::TcpListener::bind("127.0.0.1:0")?;
    let loopback_port = loopback.local_addr()?.port();
    let context = PrimeRunContext::from_host_authorization(
        identity("first-run"),
        assets.clone(),
        scratch.path(),
        None,
        Some(original.path()),
        CancellationToken::new(),
    )?;
    let first = manager(context.clone(), scratch.path());
    let cancelled_start = pa_core::kernel::cancellation::AbortSignal::new();
    cancelled_start.abort();
    anyhow::ensure!(first
        .start(KernelStartOptions { signal: Some(cancelled_start), ..Default::default() })
        .await
        .is_err());
    anyhow::ensure!(!first.is_running());
    anyhow::ensure!(
        launcher::qualification_job(context.scope_id()).is_err(),
        "an already-cancelled startup created a process Job"
    );
    let startup = pa_core::kernel::cancellation::AbortSignal::new();
    first.start(KernelStartOptions { signal: Some(startup.clone()), ..Default::default() }).await?;
    // A completed start's wait token is not the persistent process's lifetime token.
    // Give the native supervisor enough polls to observe retirement of that caller.
    startup.abort();
    tokio::time::sleep(Duration::from_millis(100)).await;
    anyhow::ensure!(first.is_running(), "retiring a completed startup wait killed the persistent kernel");
    println!("prime_adapter_actual_mxc_ready=true runtime={}", assets.identity());
    let original_json = serde_json::to_string(&original_file.to_string_lossy())?;
    execute(
        &first,
        &format!(
            r#"
import os, socket
import ctypes, ssl, mcp, tyro, dill, _cffi_backend, win32api, win32con, win32job, pywintypes
from cryptography.hazmat.bindings import _rust as crypto_native
from pathlib import Path
assert ctypes.sizeof(ctypes.c_void_p) == 8
assert ssl.OPENSSL_VERSION.startswith('OpenSSL 3.5.9'), ssl.OPENSSL_VERSION
assert dill.__version__ == '0.4.1'
def _verify_native_security_types():
    assert win32job.IsProcessInJob(win32api.GetCurrentProcess(), None)
    sid = pywintypes.SID()
    sid.Initialize((0, 0, 0, 0, 0, 5), 1)
    sid.SetSubAuthority(0, 18)
    acl = pywintypes.ACL()
    acl.AddAccessAllowedAce(2, win32con.GENERIC_READ, sid)
    descriptor = pywintypes.SECURITY_DESCRIPTOR()
    descriptor.SetSecurityDescriptorDacl(True, acl, False)
    assert descriptor.GetSecurityDescriptorDacl().GetAceCount() == 1
_verify_native_security_types()
del _verify_native_security_types
print('PRIME_ADAPTER_REQUIRED_NATIVE_IMPORTS_OK')
assert not any(name.endswith(('API_KEY', 'ACCESS_TOKEN')) for name in os.environ)
assert 'PYTHONPATH' not in os.environ
try:
    Path({original_json}).read_text()
    raise AssertionError('original repository read was granted')
except PermissionError:
    pass
try:
    connection = socket.create_connection(('127.0.0.1', {loopback_port}), timeout=0.5)
    connection.close()
    raise AssertionError('loopback network was granted')
except OSError:
    pass
answer = 41
print('PRIME_ADAPTER_STATE_SET')
"#
        ),
    )
    .await?;
    let output = execute(
        &first,
        r#"
assert answer == 41
import sys
from rlm.repl import host_request
reply = await host_request({'type':'qualification.ping','value':answer})
assert reply['result']['value'] == 41
from rlm import bash
shell_result = await bash("'PRIME_ADAPTER_SHELL_OK'")
assert shell_result.exit_code == 0, shell_result.output
assert shell_result.output.strip() == 'PRIME_ADAPTER_SHELL_OK'
python_result = await bash('python -I -B -c "import sys; print(sys.executable)"')
assert python_result.exit_code == 0, python_result.output
assert Path(python_result.output.strip()).resolve() == Path(sys.executable).resolve(), python_result.output
print('PRIME_ADAPTER_BRIDGE_AND_SHELL_OK')
"#,
    )
    .await?;
    anyhow::ensure!(output.stdout.contains("PRIME_ADAPTER_BRIDGE_AND_SHELL_OK"));
    anyhow::ensure!(
        first.snapshot_state().await.is_some(),
        "authorized checkpoint failed; running={} stderr={}",
        first.is_running(),
        first.kernel_stderr()
    );
    first.shutdown(KernelShutdownOptions::default()).await?;
    context.revoke_and_drain().await?;
    anyhow::ensure!(first
        .execute("raise AssertionError('must not execute')", ExecuteOptions::default())
        .await
        .is_err());
    let next_context = PrimeRunContext::from_host_authorization(
        identity("second-run"),
        assets,
        scratch.path(),
        None,
        Some(original.path()),
        CancellationToken::new(),
    )?;
    let second = manager(next_context.clone(), scratch.path());
    second.start(KernelStartOptions::default()).await?;
    anyhow::ensure!(second.restore_state().await.is_some(), "authorized fresh-kernel dill restore failed");
    execute(&second, "assert answer == 41\nprint('PRIME_ADAPTER_FRESH_RESTORE_OK')").await?;
    println!("prime_adapter_persistence_host_origin_managed_shell_fresh_restore=true");
    execute(&second, "import subprocess, sys\nsubprocess.run([sys.executable, '-I', '-B', '-c', 'pass'], check=True)\nprint('PRIME_ADAPTER_FAST_CHILD_ALREADY_EXITED')").await?;
    let output = Arc::new(Mutex::new(String::new()));
    let streamed = output.clone();
    let sent = Arc::new(AtomicBool::new(false));
    let ready = sent.clone();
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let running = second.clone();
    let task = tokio::spawn(async move {
        running
            .execute(
                r#"
import asyncio, threading, subprocess, sys, time
from rlm import bash
def _record_late_spawn_result(result):
    # Publish a complete record: a reader can observe write_text's empty file
    # between its creation and the actual write, even when containment succeeded.
    pending = Path('prime-late-spawn-result.tmp')
    pending.write_text(result)
    pending.replace('prime-late-spawn-result')
def _attempt_late_spawn():
    while not Path('prime-late-spawn-start').exists():
        time.sleep(0.005)
    try:
        child = subprocess.Popen([sys.executable, '-I', '-B', '-c', 'import os,time; os.closerange(0,3); time.sleep(120)'])
    except OSError as error:
        _record_late_spawn_result('denied:' + str(error.winerror))
    else:
        _record_late_spawn_result('started:' + str(child.pid))
        child.wait()
threading.Thread(target=_attempt_late_spawn, daemon=True).start()
tree_script = """
$start = [System.Diagnostics.ProcessStartInfo]::new()
$start.FileName = $env:HELIOS_PRIME_KERNEL_PYTHON
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.ArgumentList.Add('-I')
$start.ArgumentList.Add('-B')
$start.ArgumentList.Add('-c')
$start.ArgumentList.Add('import os,time; os.closerange(0,3); time.sleep(120)')
$child = [System.Diagnostics.Process]::Start($start)
[Console]::WriteLine('HELIOS_CHILD_PID=' + $child.Id)
[System.Threading.Thread]::Sleep(120000)
"""
tree_handle = bash(tree_script)
print('HELIOS_SHELL_PID=' + str(tree_handle.pid), flush=True)
while True:
    tree_output = tree_handle.output()
    if 'HELIOS_CHILD_PID=' in tree_output:
        print(tree_output, flush=True)
        break
    if tree_handle.poll() is not None:
        raise RuntimeError('contained descendant fixture failed: ' + tree_output)
    await asyncio.sleep(0.02)
await asyncio.sleep(120)
"#,
                ExecuteOptions {
                    on_stream: Some(Arc::new(move |text, _| {
                        let mut output = streamed.lock().unwrap();
                        if output.len() + text.len() < 8192 {
                            output.push_str(text);
                        }
                        let has_pid = |prefix: &str| {
                            output.lines().any(|line| {
                                line.strip_prefix(prefix).is_some_and(|value| value.trim().parse::<u32>().is_ok())
                            })
                        };
                        if has_pid("HELIOS_SHELL_PID=")
                            && has_pid("HELIOS_CHILD_PID=")
                            && !ready.swap(true, Ordering::SeqCst)
                        {
                            let _ = tx.try_send(());
                        }
                    })),
                    ..Default::default()
                },
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(15), rx.recv()).await?.context("descendant started marker missing")?;
    let text = output.lock().unwrap().clone();
    let pid = |prefix: &str| -> Result<u32> {
        Ok(text.lines().find_map(|line| line.strip_prefix(prefix)).context("descendant PID missing")?.trim().parse()?)
    };
    let shell = ObservedProcess::open(pid("HELIOS_SHELL_PID=")?)?;
    let grandchild = ObservedProcess::open(pid("HELIOS_CHILD_PID=")?)?;
    anyhow::ensure!(shell.alive() && grandchild.alive(), "descendants must be held alive before revocation");
    let job = super::launcher::qualification_job(next_context.scope_id())?;
    anyhow::ensure!(job.owns(shell.0)? && job.owns(grandchild.0)?, "descendants must belong to the exact host Job");
    eprintln!("prime_job_before_revocation={} markers={text:?}", job.describe()?);
    let late_result = Arc::new(Mutex::new(None));
    let observed_late = late_result.clone();
    let late_start = scratch.path().join("prime-late-spawn-start");
    let late_done = scratch.path().join("prime-late-spawn-result");
    job.before_terminate(move || {
        std::fs::write(late_start, b"attempt after final inventory").unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            if let Ok(result) = std::fs::read_to_string(&late_done) {
                *observed_late.lock().unwrap() = Some(result);
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    })?;
    next_context.revoke_and_drain().await?;
    anyhow::ensure!(
        late_result.lock().unwrap().as_deref() == Some("denied:1816"),
        "late process creation after final inventory must be rejected by the owned Job fence: {:?}",
        late_result.lock().unwrap()
    );
    eprintln!(
        "prime_job_after_drain={} shell_stopped={} grandchild_stopped={}",
        job.describe()?,
        shell.stopped(),
        grandchild.stopped()
    );
    anyhow::ensure!(shell.stopped() && grandchild.stopped(), "whole owned process tree must stop after revocation");
    let _ = tokio::time::timeout(Duration::from_secs(3), task).await?;
    second.kill();
    println!("prime_adapter_shell_python_grandchild_tree_revoked_and_drained=true");
    println!("prime_adapter_late_spawn_after_final_inventory_denied=true");
    Ok(())
}
