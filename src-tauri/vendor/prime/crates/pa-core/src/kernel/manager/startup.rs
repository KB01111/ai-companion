//! Startup and child wiring: kernel process spawn, python resolution, stderr
//! capture, and readiness handshake.

#[cfg(not(feature = "embedded-host"))]
use super::orphan_journal;
use super::{
    anyhow, live_kernels, lock, oneshot, parse_event, Arc, AsyncReadExt, BufReader, ChildHandle,
    Duration, ExitInfo, HashMap, Inner, KernelStartOptions, KernelState, Mutex, Ordering, Signal,
    StderrLog, Write, KERNEL_STDERR_LOG_BUDGET_MARKER, MAX_KERNEL_STDERR_CHARS,
    MAX_KERNEL_STDERR_LOG_BYTES, MAX_PROTOCOL_LINE_BYTES, READY_TIMEOUT_MS, REPL_PROTOCOL_VERSION,
};

impl Inner {
    /// True when a teardown (or newer start) superseded the start that
    /// captured `generation`.
    pub(crate) fn start_stale(&self, generation: u64) -> bool {
        lock(&self.guarded).start_generation != generation
    }

    /// Child stderr tail for error messages: at most the last 1024 chars.
    fn stderr_tail(&self, limit: usize) -> String {
        let stderr = lock(&self.guarded).kernel_stderr.clone();
        let chars: Vec<char> = stderr.chars().collect();
        let start = chars.len().saturating_sub(limit);
        chars[start..].iter().collect()
    }

    /// Append raw kernel stderr text to the diagnostics tail (last 8 KiB).
    fn append_kernel_stderr_text(&self, text: &str) {
        let mut g = lock(&self.guarded);
        g.kernel_stderr.push_str(text);
        if g.kernel_stderr.len() > MAX_KERNEL_STDERR_CHARS {
            let chars: Vec<char> = g.kernel_stderr.chars().collect();
            let start = chars.len().saturating_sub(MAX_KERNEL_STDERR_CHARS);
            g.kernel_stderr = chars[start..].iter().collect();
        }
    }

    /// Append one `[kernel]`-prefixed diagnostic line.
    pub(crate) fn append_diagnostic(&self, message: &str) {
        let line = if message.ends_with('\n') {
            format!("[kernel] {message}")
        } else {
            format!("[kernel] {message}\n")
        };
        self.append_kernel_stderr_text(&line);
    }

    /// Open (and rotate when oversized) the kernel stderr log. The write budget is the file's
    /// remaining capacity.
    fn open_stderr_log(&self) -> Option<Arc<Mutex<StderrLog>>> {
        let path = self.options.stderr_log_path.as_ref()?;
        match self.open_stderr_log_at(path) {
            Ok(log) => Some(log),
            Err(error) => {
                self.append_diagnostic(&format!("cannot open kernel stderr log: {error}"));
                None
            }
        }
    }

    fn open_stderr_log_at(&self, path: &std::path::Path) -> anyhow::Result<Arc<Mutex<StderrLog>>> {
        if let Some(parent) = path.parent() {
            // Owner-only directory, matching the other private session
            // artifacts the kernel manager creates.
            crate::platform::perms::create_dir_all_private(parent)?;
        }
        let mut size = path.metadata().map_or(0, |m| m.len());
        if size > MAX_KERNEL_STDERR_LOG_BYTES {
            let old = path.with_extension("log.old");
            // Tighten before the move: a renamed log keeps its mode, and the
            // rotated file holds the exception payloads worth protecting.
            if let Err(error) = crate::platform::perms::restrict_file(path) {
                self.append_diagnostic(&format!("cannot rotate kernel stderr log: {error}"));
            } else {
                let _ = std::fs::remove_file(&old);
                match std::fs::rename(path, &old) {
                    Ok(()) => size = 0,
                    Err(error) => {
                        // A failed rotation must not cost the log: keep appending.
                        self.append_diagnostic(&format!(
                            "cannot rotate kernel stderr log: {error}"
                        ));
                    }
                }
            }
        }
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        // Owner-only file bits on create; kernel stderr can carry exception payloads.
        crate::platform::perms::set_private_mode(&mut options);
        let file = options.open(path)?;
        // Exact bits despite the umask; tightens a pre-existing loose log.
        crate::platform::perms::restrict_open_file(&file)?;
        Ok(Arc::new(Mutex::new(StderrLog {
            file,
            budget: MAX_KERNEL_STDERR_LOG_BYTES.saturating_sub(size),
        })))
    }

    /// The Python interpreter this kernel runs on: the explicit option when
    /// present, else the auto-bootstrapped kernel venv.
    async fn resolve_python(
        self: &Arc<Self>,
        options: &KernelStartOptions,
    ) -> anyhow::Result<std::path::PathBuf> {
        // A launcher resolves its own packaged interpreter; options and ambient Python never
        // become a second process-creation path.
        let _ = options;
        if self.options.launcher.is_some() {
            return Ok(self.options.python.clone().unwrap_or_default());
        }
        #[cfg(feature = "embedded-host")]
        anyhow::bail!("Embedded Prime requires a host kernel launcher");
        #[cfg(not(feature = "embedded-host"))]
        {
            if let Some(python) = &self.options.python {
                return Ok(python.clone());
            }
            if let Some(cached) = lock(&self.resolved_python).clone() {
                return Ok(cached);
            }
            let progress = options.on_bootstrap_progress.clone();
            let skills = self.options.python_skills.clone();
            let python = crate::kernel::bootstrap::ensure_kernel_python(
                crate::kernel::bootstrap::EnsureKernelPythonOptions {
                    python_skills: skills,
                    on_progress: progress,
                },
            )
            .await?;
            *lock(&self.resolved_python) = Some(python.clone());
            Ok(python)
        }
    }

    /// Perform the startup: resolve the interpreter, spawn `python -m rlm.repl`,
    /// complete the protocol handshake, and mark the kernel running.
    pub(crate) async fn do_start(
        self: &Arc<Self>,
        options: &KernelStartOptions,
    ) -> anyhow::Result<()> {
        self.authorize(None)?;
        let generation = {
            let mut g = lock(&self.guarded);
            if g.state != KernelState::Idle {
                return Ok(());
            }
            g.start_generation += 1;
            g.state = KernelState::Starting;
            g.start_generation
        };
        // Tracked from the moment startup begins so cleanup can dispose a
        // kernel that is still booting.
        live_kernels::add(self);

        let python = match self.resolve_python(options).await {
            Ok(python) => python,
            Err(error) => {
                if self.start_stale(generation) {
                    // Never touch a newer start's state.
                    return Err(error);
                }
                live_kernels::remove(self);
                let mut g = lock(&self.guarded);
                if g.state != KernelState::Shutdown {
                    g.state = KernelState::Idle;
                }
                return Err(error);
            }
        };
        if self.start_stale(generation) {
            return Err(anyhow!("Kernel start superseded"));
        }
        if lock(&self.guarded).state == KernelState::Shutdown {
            return Err(anyhow!("Kernel was disposed during startup"));
        }

        let launcher = match self.options.launcher.clone() {
            Some(launcher) => launcher,
            #[cfg(not(feature = "embedded-host"))]
            None => Arc::new(crate::kernel::process::standalone::HostKernelLauncher),
            #[cfg(feature = "embedded-host")]
            None => anyhow::bail!("Embedded Prime requires a host kernel launcher"),
        };
        let launch = launcher.launch(crate::kernel::process::KernelLaunchRequest {
            generation,
            session_id: self.options.session_id.clone(),
            python: (!python.as_os_str().is_empty()).then_some(python.clone()),
            cwd: self.options.cwd.clone(),
            env: kernel_spawn_env(&self.options.env),
            snapshot: self.options.snapshot.clone(),
            signal: options.signal.clone(),
        });
        let child =
            match tokio::time::timeout(Duration::from_millis(READY_TIMEOUT_MS), launch).await {
                Ok(Ok(child)) => child,
                outcome => {
                    let error = match outcome {
                        Ok(Err(error)) => error,
                        Err(_) => anyhow!("host kernel launch timed out"),
                        Ok(Ok(_)) => unreachable!(),
                    };
                    // Fail a pending start promptly instead of riding out the ready timeout. The
                    // interpreter itself failed to launch, so the memoized runtime-ready result
                    // is stale.
                    crate::kernel::bootstrap::invalidate_runtime_probe_cache();
                    self.append_diagnostic(&format!("spawn error: {error}"));
                    if self.cleanup_resources_for_generation(Some(generation), Signal::Term) {
                        live_kernels::remove(self);
                    }
                    return Err(anyhow!(
                        "failed to spawn kernel python {}: {error}",
                        python.display()
                    ));
                }
            };
        if self.start_stale(generation)
            || options
                .signal
                .as_ref()
                .is_some_and(|signal| signal.is_aborted())
        {
            drop(child);
            return Err(anyhow!("Kernel startup superseded or aborted"));
        }
        if child.control.identity().generation != generation
            || child.stdin.is_none()
            || child.stdout.is_none()
            || child.stderr.is_none()
        {
            drop(child);
            self.cleanup_resources_for_generation(Some(generation), Signal::Kill);
            return Err(anyhow!(
                "Host kernel launcher returned stale ownership or missing pipes"
            ));
        }
        #[cfg(not(feature = "embedded-host"))]
        orphan_journal::record_orphan_process_state(
            child.control.diagnostic_pid().map_or(-1, |p| p as i32),
            true,
        );
        let (ready_tx, ready_rx) = oneshot::channel::<anyhow::Result<i64>>();
        self.wire_child(child, generation, ready_tx)?;

        let protocol = match self.wait_for_ready(ready_rx, generation).await {
            Ok(protocol) => protocol,
            Err(error) => {
                if self.start_stale(generation) {
                    // Never tear down a newer start's kernel.
                    return Err(error);
                }
                // The child died or never reached ready, so the memoized runtime-ready
                // result is stale: drop it and let a startup retry re-probe.
                crate::kernel::bootstrap::invalidate_runtime_probe_cache();
                let can_retry_startup = lock(&self.guarded).state != KernelState::Shutdown;
                // Only the call that performed the cleanup may resurrect to
                // idle; a concurrent kill()/teardown owns the state otherwise.
                let performed =
                    self.cleanup_resources_for_generation(Some(generation), Signal::Kill);
                if performed && can_retry_startup {
                    let mut g = lock(&self.guarded);
                    if g.start_generation == generation + 1 && g.state == KernelState::Shutdown {
                        g.state = KernelState::Idle;
                    }
                }
                return Err(error);
            }
        };
        if protocol != REPL_PROTOCOL_VERSION as i64 {
            // A stale runtime passed a memoized probe's key but speaks the
            // wrong protocol: the memo is stale, so a retry re-probes.
            crate::kernel::bootstrap::invalidate_runtime_probe_cache();
            self.cleanup_resources_for_generation(Some(generation), Signal::Kill);
            return Err(anyhow!(
                "Kernel runtime speaks protocol {protocol}, expected {REPL_PROTOCOL_VERSION}. \
                 Update prime-agent-runtime in the kernel Python (PRIME_AGENT_KERNEL_PYTHON) to match this prime-agent."
            ));
        }
        self.commit_running_generation(generation)
    }

    fn commit_running_generation(&self, generation: u64) -> anyhow::Result<()> {
        let mut g = lock(&self.guarded);
        if g.start_generation != generation || g.state != KernelState::Starting {
            return Err(anyhow!("Kernel start superseded before ready commit"));
        }
        if let Some(startup_error) = &g.startup_protocol_error {
            return Err(anyhow!("{startup_error}"));
        }
        g.state = KernelState::Running;
        g.capture_freshness = None;
        g.freshness_epoch += 1;
        Ok(())
    }

    pub(crate) fn current_generation(&self) -> u64 {
        lock(&self.guarded).start_generation
    }

    /// Wire the spawned child: protocol reader, stderr tail + log, and the
    /// exit watcher that settles the manager when the process dies.
    fn wire_child(
        self: &Arc<Self>,
        mut child: crate::kernel::process::KernelProcess,
        generation: u64,
        ready_tx: oneshot::Sender<anyhow::Result<i64>>,
    ) -> anyhow::Result<()> {
        let pid = child.control.diagnostic_pid().map_or(-1, |p| p as i32);
        let emitter = child.control.identity().clone();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let stdin = Arc::new(tokio::sync::Mutex::new(stdin));
        let (exit_tx, exit_rx) = tokio::sync::watch::channel::<Option<ExitInfo>>(None);
        {
            // Teardown takes the exact child under this same guard. A launch that completed
            // after kill/restart cannot publish a ready sender or replace the current owner.
            let mut g = lock(&self.guarded);
            if g.start_generation != generation || g.state != KernelState::Starting {
                return Err(anyhow!(
                    "Kernel start superseded before process publication"
                ));
            }
            let mut owner = lock(&self.child);
            if owner.is_some() {
                return Err(anyhow!("Kernel generation already has an owned process"));
            }
            g.startup_protocol_error = None;
            g.ready_tx = Some(ready_tx);
            *owner = Some(ChildHandle {
                pid,
                control: child.control.clone(),
                stdin: stdin.clone(),
                exit_rx,
            });
            self.stderr_closed_flag.store(false, Ordering::SeqCst);
        }

        if let Some(stdout) = stdout {
            // Weak,: the readers stay blocked on the child's pipes, so a strong handle would
            // outlive every manager clone (#232: a dropped session leaked its live kernel).
            let inner = Arc::downgrade(self);
            let stdin_for_error = stdin;
            tokio::spawn(async move {
                let mut reader = BufReader::new(stdout);
                // A poisoned child's residue must not grow the buffer again before the protocol
                // repair kills it: keep draining the pipe and discard.
                let mut poisoned = false;
                let mut buffered: Vec<u8> = Vec::new();
                let mut chunk = vec![0u8; 64 * 1024];
                loop {
                    match reader.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if poisoned {
                                continue;
                            }
                            // `buffered` keeps only the newline-free tail of earlier reads, so only
                            // the new bytes can hold a newline.
                            let mut scan_from = buffered.len();
                            buffered.extend_from_slice(&chunk[..n]);
                            // Consume by offset and drain the prefix once per read: per-frame
                            // drains would shift the tail each iteration (quadratic copying).
                            let mut consumed = 0;
                            while let Some(rel) =
                                buffered[scan_from..].iter().position(|&b| b == b'\n')
                            {
                                let end = scan_from + rel;
                                if end - consumed > MAX_PROTOCOL_LINE_BYTES {
                                    poisoned = true;
                                    if let Some(inner) = inner.upgrade() {
                                        inner.fail_protocol_frame(
                                            generation,
                                            "oversized protocol frame",
                                        );
                                    }
                                    break;
                                }
                                // An invalid-UTF-8 stream ends the reader, like
                                // read_line's decode error did before.
                                let Ok(trimmed) = std::str::from_utf8(&buffered[consumed..end])
                                else {
                                    if let Some(inner) = inner.upgrade() {
                                        inner.fail_protocol_frame(
                                            generation,
                                            "protocol contains invalid UTF-8",
                                        );
                                    }
                                    return;
                                };
                                consumed = end + 1;
                                scan_from = consumed;
                                // Large blank protocol lines are normally ASCII. Strip their
                                // bytes before Unicode trimming, retaining the Unicode fallback
                                // without decoding every byte of a multi-MiB ASCII padding line.
                                if trimmed.trim_ascii().trim().is_empty() {
                                    continue;
                                }
                                let Some(inner) = inner.upgrade() else {
                                    return;
                                };
                                match parse_event(trimmed) {
                                    Ok(event) => {
                                        inner.handle_event_from(&emitter, event);
                                    }
                                    Err(reason) => {
                                        let _ = stdin_for_error;
                                        inner.fail_protocol_frame(generation, &reason);
                                        poisoned = true;
                                        break;
                                    }
                                }
                            }
                            buffered.drain(..consumed);
                            if !poisoned && buffered.len() > MAX_PROTOCOL_LINE_BYTES {
                                poisoned = true;
                                if let Some(inner) = inner.upgrade() {
                                    inner.fail_protocol_frame(
                                        generation,
                                        "oversized unterminated protocol frame",
                                    );
                                }
                            }
                            if poisoned {
                                buffered.clear();
                            }
                        }
                    }
                }
                if let Some(inner) = inner.upgrade() {
                    if !inner.start_stale(generation)
                        && lock(&inner.guarded).state != KernelState::Shutdown
                    {
                        inner.fail_protocol_frame(generation, "protocol stdout pipe closed");
                    }
                }
            });
        }

        if let Some(stderr) = stderr {
            // Weak like the stdout reader (same drop semantics), upgraded
            // per chunk; the log file drains to EOF regardless.
            let inner = Arc::downgrade(self);
            let log = self.open_stderr_log();
            // Keep the host-side handle so teardown drops its reference; the
            // reader task's handle closes the file when the stream ends.
            (*lock(&self.stderr_log)).clone_from(&log);
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr);
                let mut pending: Vec<u8> = Vec::new();
                let mut buffer = [0u8; 4096];
                // Incremental UTF-8 decoding: a chunk boundary can split a
                // multi-byte character, so only complete sequences surface.
                let decode = |pending: &mut Vec<u8>| {
                    let text = String::from_utf8_lossy(pending);
                    let decoded = text.into_owned();
                    pending.clear();
                    decoded
                };
                loop {
                    match reader.read(&mut buffer).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            pending.extend_from_slice(&buffer[..n]);
                            let decoded = decode(&mut pending);
                            let Some(inner) = inner.upgrade() else {
                                break;
                            };
                            inner.append_kernel_stderr_text(&decoded);
                            if let Some(log) = &log {
                                let mut log = lock(log);
                                if log.budget >= n as u64 {
                                    let _ = log.file.write_all(&buffer[..n]);
                                    let _ = log.file.flush();
                                    log.budget -= n as u64;
                                } else if log.budget > 0 {
                                    let _ = log
                                        .file
                                        .write_all(KERNEL_STDERR_LOG_BUDGET_MARKER.as_bytes());
                                    let _ = log.file.flush();
                                    log.budget = 0;
                                }
                            }
                        }
                    }
                }
                if let Some(inner) = inner.upgrade() {
                    if !pending.is_empty() {
                        inner.append_kernel_stderr_text(&decode(&mut pending));
                    }
                    // Both the natural EOF and the kill path end here; the ready
                    // handshake waits on this notification for the final tail.
                    inner.stderr_closed_flag.store(true, Ordering::SeqCst);
                    inner.stderr_closed.notify_waiters();
                }
            });
        }

        // Weak like the readers: the watcher stays blocked on the child's exit for the kernel's
        // whole life.
        let inner = Arc::downgrade(self);
        tokio::spawn(async move {
            let exit = match child.control.clone().wait().await {
                Ok(status) => ExitInfo {
                    code: status.code,
                    signal: status.signal,
                },
                Err(_) => ExitInfo {
                    code: None,
                    signal: None,
                },
            };
            let _ = exit_tx.send(Some(exit));
            let Some(inner) = inner.upgrade() else {
                return;
            };
            // append_diagnostic re-locks `guarded`, so it must run OUTSIDE
            // this lock scope (a std Mutex is not reentrant).
            let was_live = {
                let mut g = lock(&inner.guarded);
                if g.start_generation != generation {
                    return;
                }
                let was_live = g.state != KernelState::Shutdown;
                g.state = KernelState::Shutdown;
                was_live
            };
            if was_live {
                inner.append_diagnostic(&format!(
                    "unexpected exit code={} signal={}",
                    exit.code.map_or("null".to_string(), |c| c.to_string()),
                    exit.signal.map_or("null".to_string(), |s| s.to_string()),
                ));
            }
            live_kernels::remove(&inner);
            // This exit is part of an in-flight graceful shutdown(): that call owns
            // the teardown and runs cleanup itself.
            // Scoped reads: locking the same std Mutex twice in one expression
            // self-deadlocks (non-reentrant).
            let graceful_in_flight = {
                let g = lock(&inner.guarded);
                g.graceful_shutdown_generation == Some(g.start_generation)
            };
            if graceful_in_flight {
                return;
            }
            inner.cleanup_resources_for_generation(Some(generation), Signal::Term);
        });
        Ok(())
    }

    /// The protocol handshake: the runtime's `ready` frame, the child dying
    /// first, or the 30-second ceiling — whichever comes first.
    async fn wait_for_ready(
        &self,
        ready_rx: oneshot::Receiver<anyhow::Result<i64>>,
        generation: u64,
    ) -> anyhow::Result<i64> {
        let mut ready_rx = ready_rx;
        let mut exit_rx = lock(&self.child)
            .as_ref()
            .map(|c| c.exit_rx.clone())
            .ok_or_else(|| anyhow!("Kernel ready state is missing"))?;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(READY_TIMEOUT_MS);
        let mut protocol = None;
        while protocol.is_none() {
            let timeout = tokio::time::sleep_until(deadline);
            tokio::select! {
                ready = &mut ready_rx => {
                    match ready {
                        Ok(Ok(value)) => protocol = Some(value),
                        Ok(Err(error)) => return Err(error),
                        // Dropped only by teardown, which resolves the wait itself.
                        Err(_) => return Err(anyhow!("Kernel ready state is missing")),
                    }
                }
                _ = exit_rx.changed() => {
                    if exit_rx.borrow().is_some() {
                        // Final stderr chunks can still be in flight; wait for
                        // the drained pipe (the ready deadline still bounds it).
                        let stderr_drain = async {
                            loop {
                                if self.stderr_closed_flag.load(Ordering::SeqCst) {
                                    return;
                                }
                                self.stderr_closed.notified().await;
                            }
                        };
                        tokio::select! {
                            () = stderr_drain => {}
                            () = tokio::time::sleep_until(deadline) => {}
                        }
                        let tail = self.stderr_tail(1024);
                        return Err(anyhow!("Kernel exited before ready. stderr:\n{}", if tail.is_empty() { "(empty)".to_string() } else { tail }));
                    }
                }
                () = timeout => {
                    let tail = self.stderr_tail(1024);
                    return Err(anyhow!("Kernel did not become ready within {READY_TIMEOUT_MS}ms. stderr tail:\n{}", if tail.is_empty() { "(empty)".to_string() } else { tail }));
                }
            }
        }
        let _ = generation;
        Ok(protocol.expect("loop only exits with a protocol value"))
    }
}

/// The kernel child's env (TS repl-manager.ts:374-385): the worker env plus
/// the provisioner's env, with UTF-8 mode forced on Windows (`CPython` must
/// read UTF-8 regardless of the active legacy code page, overriding any
/// provisioner-provided `PYTHONUTF8`) and the owner pid the runtime journals
/// its process groups under.
fn kernel_spawn_env(options_env: &HashMap<String, String>) -> HashMap<String, String> {
    #[cfg(feature = "embedded-host")]
    {
        let _ = options_env;
        HashMap::new()
    }
    #[cfg(not(feature = "embedded-host"))]
    {
        let mut env: HashMap<String, String> = std::env::vars().collect();
        for (key, value) in options_env {
            env.insert(key.clone(), value.clone());
        }
        if cfg!(windows) {
            env.insert("PYTHONUTF8".to_string(), "1".to_string());
        }
        env.insert(
            "PRIME_AGENT_KERNEL_OWNER_PID".to_string(),
            std::process::id().to_string(),
        );
        env
    }
}

#[cfg(unix)]
fn unix_signal_of(status: std::process::ExitStatus) -> Option<i32> {
    crate::platform::process::termination_signal(&status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::manager::ReplKernelManager;
    use crate::kernel::shared::KernelManagerOptions;

    #[cfg(feature = "embedded-host")]
    #[tokio::test]
    async fn embedded_late_wire_after_teardown_does_not_publish_owned_process() {
        use super::super::contained_tests::{fixture, Behavior};
        use crate::kernel::process::{KernelLaunchRequest, KernelProcessLauncher};
        let (manager, launcher) = fixture(Behavior::Normal);
        {
            let mut g = lock(&manager.inner.guarded);
            g.state = KernelState::Starting;
            g.start_generation = 1;
        }
        let child = launcher
            .launch(KernelLaunchRequest {
                generation: 1,
                session_id: None,
                python: None,
                cwd: None,
                env: HashMap::new(),
                snapshot: None,
                signal: None,
            })
            .await
            .unwrap();
        manager.kill();
        // Reproduce the gap between an earlier generation check and late pipe publication.
        let (ready, _) = oneshot::channel();
        let _ = manager.inner.wire_child(child, 1, ready);
        let published = lock(&manager.inner.child).is_some();
        manager.kill();
        assert!(
            !published,
            "a completed teardown must reject and kill a late process publication"
        );
    }

    #[cfg(feature = "embedded-host")]
    #[test]
    fn embedded_late_ready_commit_cannot_resurrect_terminated_generation() {
        let manager = manager();
        {
            let mut g = lock(&manager.inner.guarded);
            g.state = KernelState::Starting;
            g.start_generation = 1;
        }
        manager.kill();
        assert!(manager.inner.commit_running_generation(1).is_err());
        assert!(manager.is_defunct());
    }

    #[cfg(feature = "embedded-host")]
    #[test]
    fn embedded_frame_budget_bounds_untrusted_json_allocation() {
        assert!(MAX_PROTOCOL_LINE_BYTES <= 256 * 1024);
    }

    #[cfg(feature = "embedded-host")]
    #[tokio::test]
    async fn embedded_start_rejects_missing_launcher_before_interpreter_selection() {
        let manager = ReplKernelManager::new(KernelManagerOptions {
            python: Some(std::path::PathBuf::from(
                "missing-explicit-python-must-not-run.exe",
            )),
            ..Default::default()
        });
        let error = manager
            .start(KernelStartOptions::default())
            .await
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("requires a host kernel launcher"),
            "{error:#}"
        );
        assert!(lock(&manager.inner.child).is_none());
    }

    fn manager() -> ReplKernelManager {
        ReplKernelManager::new(KernelManagerOptions::default())
    }

    fn temp_root(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("pa-stderr-perms-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[cfg(windows)]
    #[test]
    fn kernel_spawn_env_forces_utf8_mode() {
        let mut options_env = HashMap::new();
        options_env.insert("PYTHONUTF8".to_string(), "0".to_string());
        let env = kernel_spawn_env(&options_env);
        assert_eq!(env.get("PYTHONUTF8").map(String::as_str), Some("1"));
        assert_eq!(
            env.get("PRIME_AGENT_KERNEL_OWNER_PID").map(String::as_str),
            Some(std::process::id().to_string().as_str())
        );
    }

    #[test]
    fn kernel_stderr_log_is_owner_only() {
        let root = temp_root("create");
        let path = root.join("artifacts").join("kernel-stderr.log");
        let log = manager()
            .inner
            .open_stderr_log_at(&path)
            .expect("stderr log opens");
        drop(log);
        #[cfg(unix)]
        {
            assert_eq!(
                crate::platform::perms::file_mode(&path),
                Some(crate::platform::perms::PRIVATE_FILE_MODE)
            );
            assert_eq!(
                crate::platform::perms::file_mode(path.parent().expect("parent")),
                Some(crate::platform::perms::PRIVATE_DIR_MODE)
            );
        }
        #[cfg(not(unix))]
        assert!(path.is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn kernel_stderr_log_rotation_tightens_a_world_readable_log() {
        use std::io::Write;

        let root = temp_root("rotate");
        let path = root.join("kernel-stderr.log");
        std::fs::create_dir_all(&root).expect("dir");
        let mut loose = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&path)
            .expect("loose log");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = loose.set_permissions(std::fs::Permissions::from_mode(0o644));
        }
        loose
            .write_all(&vec![0u8; (MAX_KERNEL_STDERR_LOG_BYTES + 1) as usize])
            .expect("fill");
        drop(loose);
        let log = manager()
            .inner
            .open_stderr_log_at(&path)
            .expect("stderr log opens");
        drop(log);
        #[cfg(unix)]
        {
            let old = path.with_extension("log.old");
            assert_eq!(
                crate::platform::perms::file_mode(&old),
                Some(crate::platform::perms::PRIVATE_FILE_MODE),
                "the rotated file holds the historical exception payloads"
            );
            assert_eq!(
                crate::platform::perms::file_mode(&path),
                Some(crate::platform::perms::PRIVATE_FILE_MODE),
                "the fresh log is tightened despite a loose predecessor"
            );
        }
        #[cfg(not(unix))]
        assert!(path.with_extension("log.old").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }
}
