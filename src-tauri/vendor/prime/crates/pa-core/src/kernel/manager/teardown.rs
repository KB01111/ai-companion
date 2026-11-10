//! Teardown: graceful shutdown, resource cleanup, and process killing.

#[cfg(not(feature = "embedded-host"))]
use super::orphan_journal;
use super::{
    json, live_kernels, lock, oneshot, Arc, Duration, Inner, KernelShutdownOptions, KernelState,
    MemoSlot, Signal, HOST_REQUEST_SHUTDOWN_TIMEOUT_MS, KERNEL_SHUTDOWN_TIMEOUT_MS,
};

impl Inner {
    /// Resolves `true` when this call performed the cleanup (false: a concurrent teardown won; a
    /// joiner's options are ignored).
    pub(crate) async fn shutdown_for_cleanup(
        self: &Arc<Self>,
        opts: KernelShutdownOptions,
    ) -> anyhow::Result<bool> {
        let existing = lock(&self.shutdown_memo).as_ref().cloned();
        if let Some(existing) = existing {
            let _ = existing.wait().await;
            return Ok(false);
        }
        let slot = {
            let mut memo = lock(&self.shutdown_memo);
            let slot = MemoSlot::new();
            *memo = Some(slot.clone());
            slot
        };
        lock(&self.guarded).teardown_in_flight += 1;
        self.supersede_protocol_repair();
        let performed = self.perform_shutdown(opts).await;
        lock(&self.guarded).teardown_in_flight -= 1;
        slot.finish(None);
        {
            let mut memo = lock(&self.shutdown_memo);
            if matches!(memo.as_ref(), Some(current) if Arc::ptr_eq(current, &slot)) {
                *memo = None;
            }
        }
        Ok(performed)
    }

    pub(crate) async fn perform_shutdown(self: &Arc<Self>, opts: KernelShutdownOptions) -> bool {
        let (generation, already_shutdown, graceful_in_flight) = {
            let g = lock(&self.guarded);
            (
                g.start_generation,
                g.state == KernelState::Shutdown,
                g.graceful_shutdown_generation == Some(g.start_generation),
            )
        };
        if already_shutdown {
            live_kernels::remove(self);
            if graceful_in_flight {
                return false;
            }
            return self.cleanup_resources_for_generation(Some(generation), Signal::Term);
        }
        // Captured before any await: teardowns and newer starts bump the counter.
        if opts.snapshot {
            self.flush_snapshot_for_dispose().await;
            if self.start_stale(generation) {
                return false;
            }
        }
        // Protocol shutdown first: the runtime closes MCP servers and kills
        // live bash() process groups a bare hard-kill would leak.
        let (protocol_shutdown_available, owned_identity) = {
            let mut g = lock(&self.guarded);
            if g.start_generation != generation {
                return false;
            }
            let available = g.state == KernelState::Running;
            g.state = KernelState::Shutdown;
            g.graceful_shutdown_generation = Some(generation);
            (
                available,
                lock(&self.child)
                    .as_ref()
                    .map(|child| child.control.identity().clone()),
            )
        };
        live_kernels::remove(self);

        let mut performed_cleanup = false;
        let mut request_id: Option<String> = None;
        if opts.drain_host_requests {
            let in_flight = {
                let mut g = lock(&self.guarded);
                std::mem::take(&mut g.host_inflight)
            };
            if !in_flight.is_empty() {
                self.wait_for_host_requests_to_settle(in_flight, HOST_REQUEST_SHUTDOWN_TIMEOUT_MS)
                    .await;
            }
        }
        if protocol_shutdown_available
            && !self.start_stale(generation)
            && lock(&self.child).is_some()
        {
            let id = uuid::Uuid::new_v4().to_string();
            let (done_tx, done_rx) = oneshot::channel::<()>();
            lock(&self.guarded)
                .pending_done_waiters
                .insert(id.clone(), done_tx);
            request_id = Some(id.clone());
            let frame = json!({ "type": "shutdown", "id": id });
            let send_result = tokio::time::timeout(
                Duration::from_millis(KERNEL_SHUTDOWN_TIMEOUT_MS),
                self.write_line_owned(&frame, owned_identity.as_ref()),
            )
            .await;
            let sent = match send_result {
                Ok(Ok(())) => true,
                Ok(Err(error)) => {
                    self.append_diagnostic(&format!("failed to send shutdown request: {error:#}"));
                    false
                }
                Err(_) => {
                    self.append_diagnostic("timed out sending shutdown request");
                    false
                }
            };
            if sent {
                let graceful_reply = async {
                    let _ = done_rx.await;
                };
                let deadline =
                    tokio::time::sleep(Duration::from_millis(KERNEL_SHUTDOWN_TIMEOUT_MS));
                let mut failed = false;
                tokio::select! {
                    () = graceful_reply => {}
                    () = self.wait_for_kernel_exit() => {}
                    () = deadline => {
                        failed = true;
                        self.append_diagnostic(&format!(
                            "graceful shutdown failed (killing instead): Kernel did not shut down within {KERNEL_SHUTDOWN_TIMEOUT_MS}ms"
                        ));
                    }
                }
                if !failed {
                    let deadline =
                        tokio::time::sleep(Duration::from_millis(KERNEL_SHUTDOWN_TIMEOUT_MS));
                    tokio::select! {
                        () = self.wait_for_kernel_exit() => {}
                        () = deadline => {}
                    }
                }
            }
        }
        if let Some(id) = request_id {
            lock(&self.guarded).pending_done_waiters.remove(&id);
        }
        {
            let mut g = lock(&self.guarded);
            if g.graceful_shutdown_generation == Some(generation) {
                g.graceful_shutdown_generation = None;
            }
        }
        if self.cleanup_resources_for_generation(Some(generation), Signal::Term) {
            performed_cleanup = true;
        }
        performed_cleanup
    }

    /// Tear the child down: stop timers, fail pending work, close pipes, kill
    /// the process, and reap any `bash()` process groups it journaled.
    pub(crate) fn cleanup_resources(&self, kill_signal: Signal) {
        self.cleanup_resources_for_generation(None, kill_signal);
    }

    pub(crate) fn cleanup_resources_for_generation(
        &self,
        generation: Option<u64>,
        kill_signal: Signal,
    ) -> bool {
        let (had_background_work, child, execution) = {
            let mut g = lock(&self.guarded);
            if generation.is_some_and(|generation| g.start_generation != generation) {
                return false;
            }
            // Any teardown invalidates in-flight starts.
            g.start_generation += 1;
            g.state = KernelState::Shutdown;
            let child = lock(&self.child).take();
            g.ready_tx.take();
            let execution = g.active_execution.take();
            if let Some(timer) = lock(&self.snapshot_timer).take() {
                timer.abort();
            }
            g.late_handlers.clear();
            for task in g.host_inflight.drain(..) {
                task.abort();
            }
            g.pending_done_waiters.clear();
            g.bash_activity_waiters.clear();
            g.factory_activity_waiters.clear();
            g.mcp_status_waiters.clear();
            let had_background_work = !g.background_bash_handles.is_empty();
            g.background_bash_handles.clear();
            // Stale pre-teardown background output must not surface after a restart.
            g.pending_background_output.clear();
            g.pending_background_output_chars = 0;
            g.pending_background_output_truncated = false;
            *lock(&self.start_memo) = None;
            (had_background_work, child, execution)
        };
        // Teardown kills the handles with the kernel, so owed continuations
        // waiting on them must hear the settlement once before it is lost.
        if had_background_work {
            self.notify_background_work_settled();
        }
        if let Some(execution) = execution {
            lock(&execution.host_guard).take();
            if let Some(tx) = lock(&execution.result_tx).take() {
                let _ = tx.send(Err(anyhow::anyhow!("Kernel has been shut down")));
            }
            self.busy_notify.notify_waiters();
        }
        *lock(&self.stderr_log) = None;
        if let Some(child) = child {
            child.control.terminate_tree();
            // Dropping the write pipe signals EOF to the child's stdin reader;
            // closing stdin is equivalent to a shutdown request.
            if let Ok(mut stdin) = child.stdin.try_lock() {
                *stdin = None;
            }
            #[cfg(not(feature = "embedded-host"))]
            {
                let pid = child.pid;
                if pid > 0 {
                    orphan_journal::record_orphan_process_state(pid, false);
                    orphan_journal::reap_kernel_orphan_processes(pid);
                }
            }
        }
        let _ = kill_signal;
        true
    }
}
