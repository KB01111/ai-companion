//! Engine-independent tool execution: explicit origin, preparation, approval,
//! revalidation, execution and audit. Driver adapters convert its plain JSON/errors.
use super::{
    audit, frontend, json, oneshot, redact, ActiveToolGuard, AgentEventPayload, AppError, ApprovalError, ApprovalState,
    Arc, Decision, Duration, FrontendActionGuard, FrontendKey, Gate, MessagePart, Prepared, RunShared, Tool,
    ToolContext, ToolError, ToolFailureKind, Value,
};

#[derive(Debug, thiserror::Error)]
pub(super) enum BrokerError {
    #[error("{0}")]
    Cancelled(String),
    #[error("{0}")]
    InvalidArguments(String),
    #[error("{0}")]
    Denied(String),
    #[error("{0}")]
    Rejected(String),
    #[error("{0}")]
    Expired(String),
    #[error("{0}")]
    Failed(String),
}
impl BrokerError {
    pub(super) fn cancelled(message: impl Into<String>) -> Self {
        Self::Cancelled(message.into())
    }
    pub(super) fn invalid_args(message: impl Into<String>) -> Self {
        Self::InvalidArguments(message.into())
    }
    pub(super) fn permission_denied(message: impl Into<String>) -> Self {
        Self::Denied(message.into())
    }
    pub(super) fn refused(message: impl Into<String>) -> Self {
        Self::Rejected(message.into())
    }
    pub(super) fn timeout(message: impl Into<String>) -> Self {
        Self::Expired(message.into())
    }
    pub(super) fn other(message: impl Into<String>) -> Self {
        Self::Failed(message.into())
    }
}

pub(super) struct ActionCancellation {
    pub(super) token: tokio_util::sync::CancellationToken,
    watcher: Option<tokio::task::JoinHandle<()>>,
}
impl ActionCancellation {
    pub(super) fn new(
        run: &tokio_util::sync::CancellationToken,
        narrow: Option<tokio_util::sync::CancellationToken>,
    ) -> Self {
        let token = run.child_token();
        let watcher = narrow.map(|narrow| {
            let target = token.clone();
            if narrow.is_cancelled() {
                target.cancel();
            }
            tokio::spawn(async move {
                tokio::select! { _=narrow.cancelled()=>target.cancel(),_=target.cancelled()=>{} }
            })
        });
        Self { token, watcher }
    }
}
impl Drop for ActionCancellation {
    fn drop(&mut self) {
        self.token.cancel();
        if let Some(watcher) = self.watcher.take() {
            watcher.abort();
        }
    }
}

impl RunShared {
    fn claim_tool_call(&self, id: &str, name: &str, args: &Value) -> Result<(), BrokerError> {
        if id.is_empty() || id.len() > 200 || id.chars().any(char::is_control) {
            return Err(BrokerError::invalid_args("Invalid originating tool call ID"));
        }
        let mut state = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((recorded_name, recorded_args, completed)) = state.parts.iter().find_map(|part| match part {
            MessagePart::ToolCall { tool_call_id, tool_name, args, result, .. } if tool_call_id == id => {
                Some((tool_name, args, result.is_some()))
            }
            _ => None,
        }) {
            if completed {
                return Err(BrokerError::permission_denied("This tool call already has a recorded result"));
            }
            if recorded_name != name
                || crate::agent::tools::hash_params(recorded_args) != crate::agent::tools::hash_params(args)
            {
                return Err(BrokerError::permission_denied("Tool call does not match its recorded origin"));
            }
        }
        if !state.claimed_calls.insert(id.to_string()) {
            return Err(BrokerError::permission_denied("This tool call was already claimed; it cannot be replayed"));
        }
        let proposed = state.propose(id, name, args);
        drop(state);
        if proposed {
            self.emit_proposed(id, name, args);
        }
        Ok(())
    }
}

/// A completed native tool result plus the images the model may see. The images were removed
/// from `value` before it was persisted or emitted; they live only for the model's next turn.
pub(super) struct ToolOutput {
    pub(super) value: Value,
    pub(super) images: Vec<crate::agent::tools::model_images::ModelImage>,
}

/// What a dispatch hands back: the plain value, or the value with its model-only images.
pub(super) trait NativeResult: Send + 'static {
    fn from_output(output: ToolOutput) -> Self;
}
impl NativeResult for Value {
    fn from_output(output: ToolOutput) -> Self {
        output.value
    }
}
impl NativeResult for ToolOutput {
    fn from_output(output: ToolOutput) -> Self {
        output
    }
}

impl RunShared {
    /// Dispatch owns the guard and task before its receiving future can be dropped.
    pub(super) fn start_native_tool(
        self: &Arc<Self>,
        call_id: String,
        tool: Arc<dyn Tool>,
        name: String,
        args: Value,
    ) -> oneshot::Receiver<Result<Value, BrokerError>> {
        self.dispatch_native_tool(call_id, tool, name, args)
    }

    /// Like `start_native_tool`, but keeps the model-only images a tool returned.
    #[cfg_attr(not(all(windows, feature = "prime-runtime")), allow(dead_code))]
    pub(super) fn start_native_tool_with_images(
        self: &Arc<Self>,
        call_id: String,
        tool: Arc<dyn Tool>,
        name: String,
        args: Value,
    ) -> oneshot::Receiver<Result<ToolOutput, BrokerError>> {
        self.dispatch_native_tool(call_id, tool, name, args)
    }

    fn dispatch_native_tool<T: NativeResult>(
        self: &Arc<Self>,
        call_id: String,
        tool: Arc<dyn Tool>,
        name: String,
        args: Value,
    ) -> oneshot::Receiver<Result<T, BrokerError>> {
        let (tx, rx) = oneshot::channel();
        if self.token.is_cancelled() {
            let _ = tx.send(Err(BrokerError::cancelled("Run stopped")));
            return rx;
        }
        if tool.name() != name {
            let _ = tx.send(Err(BrokerError::invalid_args("Tool target does not match its registration")));
            return rx;
        }
        let mut work = self.native_work.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // Finalization cancels before taking this same work lock. A dispatch
        // admitted after its first check must not slip behind the drain.
        if self.token.is_cancelled() {
            let _ = tx.send(Err(BrokerError::cancelled("Run stopped")));
            return rx;
        }
        if let Err(error) = self.claim_tool_call(&call_id, &name, &args) {
            let _ = tx.send(Err(error));
            return rx;
        }
        let active = ActiveToolGuard::new(&self.tool_active);
        let shared = self.clone();
        work.push(tokio::spawn(async move {
            let _active = active;
            let outcome = shared.run_tool(&call_id, tool, &name, args).await;
            let _ = tx.send(outcome.map(T::from_output));
        }));
        rx
    }

    pub(super) async fn drain_native_work(&self) {
        let work = std::mem::take(&mut *self.native_work.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        for task in work {
            if let Err(e) = task.await {
                self.persistence_failed(AppError::Internal(format!("Native tool task failed: {e}")), true);
            }
        }
    }
}

impl RunShared {
    async fn record_approval_state(&self, approval_id: &str, state: ApprovalState) -> Result<(), BrokerError> {
        let (id, st) = (approval_id.to_string(), state.as_str());
        self.db.call(move |c| audit::approval_state(c, &id, st)).await.map_err(|e| self.persistence_failed(e, false))
    }

    /// Fail a tool call: record the error as its result, tell the UI, and hand Rig the error so
    /// the model sees why.
    fn fail_tool(&self, id: &str, kind: ToolFailureKind, message: String, error: BrokerError) -> BrokerError {
        self.set_tool_result(id, json!({ "error": message }), true);
        self.emit(AgentEventPayload::ToolFailed { tool_call_id: id.to_string(), kind, message, result: None });
        error
    }

    /// Common native broker: the originating call ID is fixed before any wait.
    /// Whether model-only images from tools may go to this run's model: the user opted in and the
    /// selected model takes images natively.
    fn model_images_allowed(&self) -> bool {
        self.config.model_images && crate::vision::native_images(&self.provider, &self.model_name)
    }

    async fn run_tool(
        &self,
        id: &str,
        tool: Arc<dyn Tool>,
        name: &str,
        args: Value,
    ) -> Result<ToolOutput, BrokerError> {
        let action = ActionCancellation::new(&self.token, tool.cancellation());
        let cancel = &action.token;
        // Keep version allocation, publication and its checkpoint in one ordered image action.
        let _image = if matches!(name, "generate_image" | "edit_image" | "run_python_analysis") {
            Some(self.image_work.lock().await)
        } else {
            None
        };
        let id = id.to_string();
        self.ensure_proposed(&id, name, &args);
        if cancel.is_cancelled() {
            return Err(BrokerError::cancelled("Run stopped"));
        }
        self.checkpoint().await?;
        let ctx = ToolContext { workspace: self.workspace.clone() };

        let preparation_access = self.workspace_access.read().await;
        if *preparation_access != self.workspace_generation || cancel.is_cancelled() {
            return Err(BrokerError::cancelled("Workspace access changed"));
        }
        let prepared = tool.prepare(&args, &ctx).await;
        let Prepared { params, gate, audit_summary } = match prepared {
            Ok(p) => p,
            Err(e) => {
                let (kind, err) = classify(&e);
                return Err(self.fail_tool(&id, kind, e.to_string(), err));
            }
        };

        if cancel.is_cancelled() {
            return Err(BrokerError::cancelled("Workspace access changed"));
        }

        use crate::storage::agent_profiles::ApprovalMode;
        let eligible = self.approval_policy.eligible(tool.as_ref()) && matches!(&gate, Gate::RequireApproval(_));
        // Parallel children share this lock, so one reviewed task grant covers this run exactly once.
        let mut task_grant = if eligible && self.approval_policy.mode == ApprovalMode::TaskApproval {
            Some(tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(BrokerError::cancelled("Run stopped")),
                guard = self.approval_policy.grant_for(tool.as_ref()).lock() => guard,
            })
        } else {
            None
        };
        let automatic = eligible
            && (self.approval_policy.mode == ApprovalMode::FullAccept
                || task_grant.as_deref().is_some_and(|granted| *granted));
        let gate = if automatic {
            let (run, call, scope, mode, hash) = (
                self.run_id.clone(),
                id.clone(),
                self.approval_policy.scope.clone(),
                self.approval_policy.mode.as_str(),
                crate::agent::tools::hash_params(&params),
            );
            self.db
                .call(move |conn| {
                    audit::log(
                        conn,
                        "approval.acceptedByPolicy",
                        Some(&run),
                        Some(&call),
                        json!({"mode":mode,"scope":scope,"paramsHash":hash}),
                    )
                })
                .await
                .map_err(|error| self.persistence_failed(error, false))?;
            Gate::Allow
        } else {
            gate
        };

        if let Gate::RequireApproval(mut preview) = gate {
            let hash = if task_grant.is_some() {
                let computer = tool.computer_use();
                preview.action = if computer {
                    "Allow computer use for this task".into()
                } else {
                    "Allow contained work for this task".into()
                };
                preview.params.push(crate::agent::tools::PreviewField {
                    label: "Reviewed task grant".into(),
                    value: self.approval_policy.scope.to_string(),
                });
                preview.effect = if computer {
                    "Allow the assistant to read and operate apps and browser pages on this computer for the rest of this task, starting with this action. You can stop the run at any time. File, memory and other actions still ask separately.".into()
                } else {
                    "Allow file changes and contained execution within this task's private checkout and scratch, tool grants and budgets until the task ends. Applying original-repository changes, pushing, publishing, memory approval and expanded grants require separate explicit action.".into()
                };
                let grant = if computer { "computerUseGrant" } else { "taskGrant" };
                crate::agent::tools::hash_params(&json!({"action":params,grant:self.approval_policy.scope}))
            } else {
                crate::agent::tools::hash_params(&params)
            };
            let pending = self.inner.approvals.request(&self.run_id, &id, &hash);
            drop(preparation_access);
            let approval_id = pending.id.clone();
            {
                let (aid, run, conv, tcid, tname, h) = (
                    approval_id.clone(),
                    self.run_id.clone(),
                    self.conversation_id.clone(),
                    id.clone(),
                    name.to_string(),
                    hash.clone(),
                );
                let summary = format!("{}: {}", preview.action, preview.target);
                let expires = pending.expires_at_ms;
                self.db
                    .call(move |c| {
                        audit::approval_requested(
                            c,
                            &audit::ApprovalRequest {
                                id: &aid,
                                run_id: &run,
                                conversation_id: &conv,
                                tool_call_id: &tcid,
                                tool_name: &tname,
                                params_hash: &h,
                                summary: &summary,
                                expires_at: expires,
                            },
                        )?;
                        audit::log(
                            c,
                            "approval.requested",
                            Some(&run),
                            Some(&tcid),
                            json!({ "approvalId": aid, "tool": tname }),
                        )
                    })
                    .await
                    .map_err(|e| self.persistence_failed(e, false))?;
            }
            self.emit(AgentEventPayload::ToolApprovalRequired {
                tool_call_id: id.clone(),
                approval_id: approval_id.clone(),
                params_hash: hash.clone(),
                preview,
                expires_at: pending.expires_at_ms,
            });

            let token = cancel.clone();
            let ttl = self.inner.approvals.ttl();
            let waited = tokio::select! {
                biased;
                _ = token.cancelled() => None,
                r = tokio::time::timeout(ttl, pending.decision) => Some(r),
            };
            let decision = match waited {
                None => {
                    self.inner.approvals.cancel(&approval_id);
                    self.record_approval_state(&approval_id, ApprovalState::Cancelled).await?;
                    let msg = "The action was cancelled while waiting for approval.".to_string();
                    return Err(self.fail_tool(
                        &id,
                        ToolFailureKind::Cancelled,
                        msg.clone(),
                        BrokerError::cancelled(msg),
                    ));
                }
                Some(Ok(Ok(d))) => d,
                Some(Ok(Err(_))) if token.is_cancelled() => {
                    self.inner.approvals.cancel(&approval_id);
                    self.record_approval_state(&approval_id, ApprovalState::Cancelled).await?;
                    let msg = "The action was cancelled while waiting for approval.".to_string();
                    return Err(self.fail_tool(
                        &id,
                        ToolFailureKind::Cancelled,
                        msg.clone(),
                        BrokerError::cancelled(msg),
                    ));
                }
                Some(Ok(Err(_))) | Some(Err(_)) => {
                    self.inner.approvals.expire(&approval_id);
                    self.record_approval_state(&approval_id, ApprovalState::Expired).await?;
                    let msg = "The approval request expired before the user answered. The action was not performed."
                        .to_string();
                    return Err(self.fail_tool(&id, ToolFailureKind::Expired, msg.clone(), BrokerError::timeout(msg)));
                }
            };
            match decision {
                Decision::Reject => {
                    let msg =
                        "The user rejected this action. It was not performed. Do not retry it unless the user asks."
                            .to_string();
                    return Err(self.fail_tool(&id, ToolFailureKind::Rejected, msg.clone(), BrokerError::refused(msg)));
                }
                Decision::Approve => {
                    if let Err(e) = self.inner.approvals.consume(&approval_id, &self.run_id, &id, &hash) {
                        let msg = approval_error_text(&e);
                        return Err(self.fail_tool(
                            &id,
                            ToolFailureKind::Denied,
                            msg.clone(),
                            BrokerError::permission_denied(msg),
                        ));
                    }
                    self.record_approval_state(&approval_id, ApprovalState::Consumed).await?;
                    if let Some(granted) = task_grant.as_deref_mut() {
                        *granted = true;
                    }
                }
            }
        } else {
            drop(preparation_access);
        }
        drop(task_grant);

        let execution_access = self.workspace_access.read().await;
        if *execution_access != self.workspace_generation || cancel.is_cancelled() {
            return Err(BrokerError::cancelled("Workspace access changed"));
        }
        self.emit(AgentEventPayload::ToolStarted { tool_call_id: id.clone() });
        let exec_id = uuid::Uuid::new_v4().to_string();
        {
            let (eid, run, conv, tcid, tname, summary) = (
                exec_id.clone(),
                self.run_id.clone(),
                self.conversation_id.clone(),
                id.clone(),
                name.to_string(),
                audit_summary.clone(),
            );
            self.db
                .call(move |c| audit::tool_started(c, &eid, &run, &conv, &tcid, &tname, &summary))
                .await
                .map_err(|e| self.persistence_failed(e, false))?;
        }

        if cancel.is_cancelled() {
            return Err(BrokerError::cancelled("Run stopped"));
        }
        let mut result = tool.execute(&params, &ctx, cancel).await;
        // Image bytes never reach storage, audit or the interface, whichever tool returned them.
        let images = match result.as_mut() {
            Ok(value) => crate::agent::tools::model_images::take(value),
            Err(_) => Vec::new(),
        };
        let images = if tool.computer_use() && self.model_images_allowed() && !images.is_empty() {
            tokio::task::spawn_blocking(move || {
                images.iter().filter_map(crate::agent::tools::model_images::normalize).collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default()
        } else {
            Vec::new()
        };
        let reported_error =
            result.as_ref().ok().and_then(|value| tool.outcome_error(value)).map(|message| redact(&message));
        drop(execution_access);
        let (status, error_text) = match &result {
            Ok(_) if reported_error.is_some() => ("failed", reported_error.clone()),
            Ok(_) => ("completed", None),
            Err(ToolError::Cancelled) => ("cancelled", None),
            Err(e) => ("failed", Some(redact(&e.to_string()))),
        };
        {
            let (eid, run, tcid, st, err, summary) =
                (exec_id, self.run_id.clone(), id.clone(), status.to_string(), error_text, audit_summary);
            let recorded = self
                .db
                .call(move |c| {
                    audit::tool_finished(c, &eid, &st, err.as_deref())?;
                    audit::log(c, &format!("tool.{st}"), Some(&run), Some(&tcid), json!({ "summary": summary }))
                })
                .await;
            if let Err(e) = recorded {
                let err = self.persistence_failed(e, true);
                return Err(self.fail_tool(&id, ToolFailureKind::Error, err.to_string(), err));
            }
        }

        let outcome = match result {
            Ok(value) => {
                if name == "run_python_analysis" {
                    if let Some(parts) =
                        value.get("parts").cloned().and_then(|v| serde_json::from_value::<Vec<MessagePart>>(v).ok())
                    {
                        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).parts.extend(parts);
                    }
                }
                if matches!(name, "generate_image" | "edit_image") {
                    if let Some(artifact) = value
                        .get("artifact")
                        .cloned()
                        .and_then(|v| serde_json::from_value::<crate::storage::models::ArtifactVersion>(v).ok())
                    {
                        self.state
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .parts
                            .push(MessagePart::Artifact { artifact });
                    }
                }
                self.set_tool_result(&id, value.clone(), reported_error.is_some());
                if let Some(message) = reported_error {
                    self.emit(AgentEventPayload::ToolFailed {
                        tool_call_id: id.clone(),
                        kind: ToolFailureKind::Error,
                        message,
                        result: Some(value.clone()),
                    });
                } else {
                    self.emit(AgentEventPayload::ToolCompleted { tool_call_id: id.clone(), result: value.clone() });
                }
                Ok(ToolOutput { value, images })
            }
            Err(e) => {
                let (kind, err) = classify(&e);
                Err(self.fail_tool(&id, kind, e.to_string(), err))
            }
        };
        self.checkpoint().await?;
        outcome
    }
}

impl RunShared {
    /// The body of a frontend (interface) tool: hand the call to the webview and wait for its
    /// answer, bounded by a timeout and the run's cancellation.
    #[cfg(test)]
    pub(super) async fn run_frontend_tool(&self, id: &str, name: &str, args: Value) -> Result<Value, BrokerError> {
        self.run_frontend_tool_scoped(id, name, args, None).await
    }

    #[cfg(all(windows, feature = "prime-runtime"))]
    pub(super) fn start_frontend_tool(
        self: &Arc<Self>,
        id: String,
        name: String,
        args: Value,
        cancel: Option<tokio_util::sync::CancellationToken>,
    ) -> oneshot::Receiver<Result<Value, BrokerError>> {
        let (tx, rx) = oneshot::channel();
        let mut work = self.native_work.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.token.is_cancelled() || cancel.as_ref().is_some_and(tokio_util::sync::CancellationToken::is_cancelled) {
            let _ = tx.send(Err(BrokerError::cancelled("Run stopped")));
            return rx;
        }
        let shared = self.clone();
        work.push(tokio::spawn(async move {
            let result = shared.run_frontend_tool_scoped(&id, &name, args, cancel).await;
            let _ = tx.send(result);
        }));
        rx
    }

    async fn run_frontend_tool_scoped(
        &self,
        id: &str,
        name: &str,
        args: Value,
        narrow: Option<tokio_util::sync::CancellationToken>,
    ) -> Result<Value, BrokerError> {
        let action = ActionCancellation::new(&self.token, narrow.clone());
        let token = &action.token;
        self.claim_tool_call(id, name, &args)?;
        let _active = ActiveToolGuard::new(&self.tool_active);
        let id = id.to_string();
        self.ensure_proposed(&id, name, &args);
        if token.is_cancelled() || narrow.as_ref().is_some_and(tokio_util::sync::CancellationToken::is_cancelled) {
            return Err(BrokerError::cancelled("Run stopped"));
        }
        self.checkpoint().await?;
        let (run, tcid, tname) = (self.run_id.clone(), id.clone(), name.to_string());
        self.db
            .call(move |c| audit::log(c, "frontend_tool.started", Some(&run), Some(&tcid), json!({ "tool": tname })))
            .await
            .map_err(|e| self.persistence_failed(e, false))?;

        if token.is_cancelled() || narrow.as_ref().is_some_and(tokio_util::sync::CancellationToken::is_cancelled) {
            return Err(BrokerError::cancelled("Run stopped"));
        }
        let key: FrontendKey = (self.run_id.clone(), id.clone());
        let (tx, rx) = oneshot::channel();
        self.inner.frontend_waiters.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key.clone(), tx);
        let mut action_guard = FrontendActionGuard(Some(self));
        self.emit(AgentEventPayload::ToolFrontendCall {
            tool_call_id: id.clone(),
            tool_name: name.to_string(),
            args: args.clone(),
        });

        let waited = tokio::select! {
            biased;
            _ = token.cancelled() => None,
            r = tokio::time::timeout(Duration::from_secs(frontend::FRONTEND_TOOL_TIMEOUT_SECS), rx) => Some(r),
        };
        self.inner.frontend_waiters.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&key);

        let outcome = match waited {
            None => {
                let msg = "The run was cancelled before the app answered.".to_string();
                return Err(self.fail_tool(&id, ToolFailureKind::Cancelled, msg.clone(), BrokerError::cancelled(msg)));
            }
            Some(Err(_)) | Some(Ok(Err(_))) => {
                let msg = "The app did not respond to this interface action in time.".to_string();
                return Err(self.fail_tool(&id, ToolFailureKind::Error, msg.clone(), BrokerError::timeout(msg)));
            }
            Some(Ok(Ok(outcome))) => outcome,
        };

        let (run, tcid, tname, ok) = (self.run_id.clone(), id.clone(), name.to_string(), outcome.ok);
        let recorded = self
            .db
            .call(move |c| {
                audit::log(
                    c,
                    if ok { "frontend_tool.completed" } else { "frontend_tool.failed" },
                    Some(&run),
                    Some(&tcid),
                    json!({ "tool": tname }),
                )
            })
            .await;
        action_guard.0 = None;
        recorded.map_err(|e| self.persistence_failed(e, true))?;

        let result = if outcome.ok {
            let value = frontend::bound_result(outcome.value.unwrap_or_else(|| json!({ "ok": true })));
            self.set_tool_result(&id, value.clone(), false);
            self.emit(AgentEventPayload::ToolCompleted { tool_call_id: id.clone(), result: value.clone() });
            Ok(value)
        } else {
            let msg: String = outcome.error.unwrap_or_else(|| "The action failed.".into()).chars().take(500).collect();
            Err(self.fail_tool(&id, ToolFailureKind::Error, msg.clone(), BrokerError::other(msg)))
        };
        self.checkpoint().await?;
        result
    }
}

fn classify(e: &ToolError) -> (ToolFailureKind, BrokerError) {
    let msg = e.to_string();
    match e {
        ToolError::Denied(_) => (ToolFailureKind::Denied, BrokerError::permission_denied(msg)),
        ToolError::InvalidArgs(_) => (ToolFailureKind::Error, BrokerError::invalid_args(msg)),
        ToolError::Failed(_) => (ToolFailureKind::Error, BrokerError::other(msg)),
        ToolError::Cancelled => (ToolFailureKind::Cancelled, BrokerError::cancelled(msg)),
    }
}

fn approval_error_text(e: &ApprovalError) -> String {
    format!("The approval could not be used: {e}. The action was not performed.")
}
