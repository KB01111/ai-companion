//! Host request handling: execute-side requests answered by the host
//! (harness/goal/etc.) and their settle/exit waits.

use super::{
    anyhow, json, lock, Arc, Duration, HostRequestPayload, Inner, Value, END_TURN_REQUEST_TYPE,
    MAX_HANDLED_HOST_REQUEST_IDS,
};
use crate::kernel::process::KernelHostRequestContext;

struct PendingBytes {
    inner: std::sync::Weak<Inner>,
    bytes: usize,
}
impl Drop for PendingBytes {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.upgrade() {
            let mut g = lock(&inner.guarded);
            g.host_pending_bytes = g.host_pending_bytes.saturating_sub(self.bytes);
        }
    }
}

impl Inner {
    /// Dispatch one typed request from kernel code and reply over the
    /// protocol: the manager answers `rlm.end_turn` itself, registered
    /// handlers answer the rest, and unhandled requests answer with an error.
    pub(crate) fn start_host_request(
        self: &Arc<Self>,
        source: &crate::kernel::process::KernelProcessIdentity,
        request_id: &str,
        execution_id: Option<String>,
        data: Value,
    ) {
        let bytes = data.to_string().len();
        // Admission, source validation and task ownership are one transaction with teardown.
        // Never reconstruct authority from whichever child happens to be current now.
        let mut g = lock(&self.guarded);
        if g.start_generation != source.generation || g.state != super::KernelState::Running {
            return;
        }
        {
            let child = lock(&self.child);
            if child
                .as_ref()
                .is_none_or(|child| child.control.identity() != source)
            {
                return;
            }
        }
        if g.handled_host_request_ids.0.contains(request_id) {
            return;
        }
        g.host_inflight.retain(|task| !task.is_finished());
        if g.host_inflight.len() >= super::MAX_HOST_INFLIGHT
            || g.host_pending_bytes.saturating_add(bytes) > super::MAX_PENDING_PAYLOAD_BYTES
        {
            drop(g);
            self.fail_protocol_frame(source.generation, "host request pending budget exceeded");
            return;
        }
        let context = Some(KernelHostRequestContext {
            process: source.clone(),
            execution_id,
            request_id: request_id.to_owned(),
        });
        {
            let (seen, order) = &mut g.handled_host_request_ids;
            seen.insert(request_id.to_string());
            order.push_back(request_id.to_string());
            while seen.len() > MAX_HANDLED_HOST_REQUEST_IDS {
                if let Some(oldest) = order.pop_front() {
                    seen.remove(&oldest);
                } else {
                    break;
                }
            }
            g.host_pending_bytes += bytes;
        }
        let inner = Arc::clone(self);
        let request_id = request_id.to_string();
        let pending = PendingBytes {
            inner: Arc::downgrade(self),
            bytes,
        };
        let task = tokio::spawn(async move {
            let _pending = pending;
            let result = inner.handle_host_request(context.as_ref(), &data).await;
            let reply = match result {
                Ok(result) => json!({ "status": "ok", "result": result }),
                Err(error) => {
                    inner.append_diagnostic(&format!(
                        "host request failed for {request_id}: {error:#}"
                    ));
                    json!({ "status": "error", "error": format!("{error:#}") })
                }
            };
            let frame = json!({ "type": "host_reply", "id": request_id, "data": reply });
            if context
                .as_ref()
                .is_some_and(|context| inner.start_stale(context.process.generation))
            {
                return;
            }
            if let Err(error) = inner
                .write_line_owned(&frame, context.as_ref().map(|context| &context.process))
                .await
            {
                inner.append_diagnostic(&format!(
                    "failed to send host request reply for {request_id}: {error:#}"
                ));
            }
        });
        // Completed task handles are dropped so the inflight set stays bounded.
        g.host_inflight.retain(|handle| !handle.is_finished());
        g.host_inflight.push(task);
    }

    async fn handle_host_request(
        &self,
        context: Option<&KernelHostRequestContext>,
        data: &Value,
    ) -> anyhow::Result<Value> {
        let host_lease = if let Some(authorizer) = &self.options.host_request_authorizer {
            let context =
                context.ok_or_else(|| anyhow!("host request has no owned kernel generation"))?;
            if self.start_stale(context.process.generation) {
                anyhow::bail!("host request belongs to a retired kernel");
            }
            let lease = authorizer.authorize_lease(context, data)?;
            if cfg!(feature = "embedded-host") && lease.is_none() {
                anyhow::bail!("Embedded Prime requires an originating host execution lease");
            }
            if let Some(lease) = &lease {
                if lease.context() != context { anyhow::bail!("Host authorization belongs to another request"); }
                lease.check()?;
            }
            lease
        } else if cfg!(feature = "embedded-host") {
            anyhow::bail!("Embedded Prime requires final host-request authorization");
        } else { None };
        let Some(obj) = data.as_object() else {
            return Err(anyhow!("host request payload must be an object"));
        };
        let request_type = obj
            .get("type")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .ok_or_else(|| anyhow!("host request payload must have a string type"))?;
        if request_type == END_TURN_REQUEST_TYPE {
            // The manager's own answer: mark the executing cell, and the
            // flag rides the settled result so the turn ends once the
            // batch settles.
            let execution = lock(&self.guarded)
                .active_execution
                .clone()
                .ok_or_else(|| anyhow!("rlm.end_turn has no running cell to end the turn for"))?;
            if context.is_some_and(|origin| match origin.execution_id.as_deref() {
                Some(id) => id != execution.request_id,
                None => cfg!(feature = "embedded-host"),
            }) {
                anyhow::bail!("rlm.end_turn belongs to another execution");
            }
            let mut buffers = lock(&execution.buffers);
            // A cell that settled between the clone and this write could
            // not carry the flag: answer the error, never a silent no-op.
            if buffers.settled {
                return Err(anyhow!("rlm.end_turn arrived after its cell settled"));
            }
            buffers.ended_turn = true;
            return Ok(json!({ "endedTurn": true }));
        }
        let handler = self
            .options
            .host_handlers
            .get(request_type)
            .ok_or_else(|| {
                anyhow!("host request type \"{request_type}\" is not available in this session")
            })?
            .clone();
        if let Some(lease) = &host_lease { lease.check()?; }
        handler(HostRequestPayload { data: data.clone(), host_lease }).await
    }

    /// Wait (bounded) for the in-flight host request tasks to settle.
    pub(crate) async fn wait_for_host_requests_to_settle(
        &self,
        tasks: Vec<tokio::task::JoinHandle<()>>,
        timeout_ms: u64,
    ) {
        let aborts: Vec<_> = tasks
            .iter()
            .map(tokio::task::JoinHandle::abort_handle)
            .collect();
        let all = async {
            for task in tasks {
                let _ = task.await;
            }
        };
        if tokio::time::timeout(Duration::from_millis(timeout_ms), all)
            .await
            .is_err()
        {
            for task in aborts {
                task.abort();
            }
            self.append_diagnostic(&format!(
                "timed out waiting {timeout_ms}ms for host request task(s) during shutdown"
            ));
        }
    }

    pub(crate) async fn wait_for_kernel_exit(&self) {
        let exit_rx = match lock(&self.child).as_ref() {
            Some(child) => child.exit_rx.clone(),
            None => return,
        };
        let mut exit_rx = exit_rx;
        if exit_rx.borrow().is_some() {
            return;
        }
        loop {
            if exit_rx.borrow().is_some() {
                return;
            }
            if exit_rx.changed().await.is_err() {
                return;
            }
        }
    }
}
