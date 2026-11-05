//! Starting, cancelling and approving agent runs.

use std::sync::Arc;

use tauri::{ipc::Channel, AppHandle, State, WebviewWindow};

use crate::{
    agent::{
        events::AgentEvent,
        permissions::Decision,
        runtime::{
            frontend::FrontendToolOutcome, valid_id, AgentRuntime, HarnessOutcome, HarnessRunInfo, HarnessToolResult,
            HarnessTurn, StartRunRequest, UnsavedRun,
        },
    },
    error::{AppError, CmdResult},
    settings::AgentHarness,
    storage::models::MessagePart,
};

#[tauri::command]
#[specta::specta]
pub fn list_unsaved_runs(runtime: State<'_, AgentRuntime>) -> Vec<UnsavedRun> {
    runtime.unsaved_runs()
}

#[tauri::command]
#[specta::specta]
pub async fn retry_run_save(app: AppHandle, runtime: State<'_, AgentRuntime>, run_id: String) -> CmdResult<()> {
    let conversation =
        runtime.unsaved_runs().into_iter().find(|r| r.run_id == run_id).map(|r| r.message.conversation_id);
    runtime.retry_save(&run_id).await?;
    crate::shared_state::SharedStateChanged::Unsaved.broadcast(&app);
    if let Some(id) = conversation {
        crate::shared_state::SharedStateChanged::history(&app, &id, false);
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn discard_run_result(app: AppHandle, runtime: State<'_, AgentRuntime>, run_id: String) -> CmdResult<()> {
    let conversation =
        runtime.unsaved_runs().into_iter().find(|r| r.run_id == run_id).map(|r| r.message.conversation_id);
    runtime.discard_unsaved(&run_id).await?;
    crate::shared_state::SharedStateChanged::Unsaved.broadcast(&app);
    if let Some(id) = conversation {
        crate::shared_state::SharedStateChanged::history(&app, &id, false);
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn active_run_snapshot(
    runtime: State<'_, AgentRuntime>,
    conversation_id: String,
) -> CmdResult<Option<crate::agent::runtime::observation::ActiveRunSnapshot>> {
    if !valid_id(&conversation_id) {
        return Err(AppError::InvalidInput("invalid conversation id".into()).into());
    }
    Ok(runtime.active_run_snapshot(&conversation_id))
}

/// Start a run. Events stream over `on_event`; the run keeps going (and persisting its result) if
/// the window is hidden. The caller supplies `request.runId`, so it can cancel immediately,
/// even before this call has returned.
#[tauri::command]
#[specta::specta]
pub async fn start_run(
    app: AppHandle,
    caller: WebviewWindow,
    runtime: State<'_, AgentRuntime>,
    request: StartRunRequest,
    on_event: Channel<AgentEvent>,
) -> CmdResult<()> {
    let owner = caller.label();
    let sink = crate::shared_state::WindowRunSink { app, owner_window: owner.into(), channel: on_event };
    Ok(runtime.start_run_owned(request, Arc::new(sink), owner).await?)
}

#[tauri::command]
#[specta::specta]
pub fn cancel_run(runtime: State<'_, AgentRuntime>, run_id: String) -> CmdResult<()> {
    if !valid_id(&run_id) {
        return Err(AppError::InvalidInput("invalid run id".into()).into());
    }
    runtime.cancel_run(&run_id);
    Ok(())
}

/// Report the result of an interface tool the UI layer ran for the model.
#[tauri::command]
#[specta::specta]
pub fn submit_frontend_tool_result(
    caller: WebviewWindow,
    runtime: State<'_, AgentRuntime>,
    run_id: String,
    tool_call_id: String,
    outcome: FrontendToolOutcome,
) -> CmdResult<()> {
    if !valid_id(&run_id) || tool_call_id.is_empty() || tool_call_id.len() > 200 {
        return Err(AppError::InvalidInput("invalid run or tool call id".into()).into());
    }
    runtime.check_frontend_owner(&run_id, caller.label())?;
    Ok(runtime.submit_frontend_result(&run_id, &tool_call_id, outcome)?)
}

/// Answer an approval request. The id, tool call id and parameter hash must be exactly those
/// from the `tool.approval_required` event the user saw.
#[tauri::command]
#[specta::specta]
pub async fn resolve_approval(
    runtime: State<'_, AgentRuntime>,
    approval_id: String,
    tool_call_id: String,
    params_hash: String,
    decision: Decision,
) -> CmdResult<()> {
    Ok(runtime.resolve_approval(&approval_id, &tool_call_id, &params_hash, decision).await?)
}

/// A run whose agent loop `harness` drives. `seed_parts` carries what an earlier attempt of the
/// same assistant message already produced, so a run recovered after a restart keeps its context.
#[derive(Debug, Clone, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessStart {
    pub request: StartRunRequest,
    pub harness: AgentHarness,
    #[serde(default)]
    pub seed_parts: Vec<MessagePart>,
}

/// Start a run the given harness drives (or the Rig runtime, for [`AgentHarness::Rig`]). Rust
/// records which harness ran and keeps owning keys, tools, approvals, the sandbox and history.
#[tauri::command]
#[specta::specta]
pub async fn start_harness_run(
    app: AppHandle,
    caller: WebviewWindow,
    runtime: State<'_, AgentRuntime>,
    start: HarnessStart,
    on_event: Channel<AgentEvent>,
) -> CmdResult<()> {
    let owner = caller.label();
    let sink = crate::shared_state::WindowRunSink { app, owner_window: owner.into(), channel: on_event };
    Ok(runtime.start_harness_run(start.request, Arc::new(sink), owner, start.harness, start.seed_parts).await?)
}

fn harness_caller(runtime: &AgentRuntime, caller: &WebviewWindow, run_id: &str) -> CmdResult<()> {
    if !valid_id(run_id) {
        return Err(AppError::InvalidInput("invalid run id".into()).into());
    }
    Ok(runtime.check_frontend_owner(run_id, caller.label())?)
}

/// The tools a harness may offer the model for this run, and the model it talks to. Never keys.
#[tauri::command]
#[specta::specta]
pub async fn harness_run_info(
    caller: WebviewWindow,
    runtime: State<'_, AgentRuntime>,
    run_id: String,
) -> CmdResult<HarnessRunInfo> {
    harness_caller(&runtime, &caller, &run_id)?;
    Ok(runtime.harness_run_info(&run_id).await?)
}

/// Run ONE model turn of a harness-driven run, through the provider guard and key handling.
#[tauri::command]
#[specta::specta]
pub async fn harness_turn(
    caller: WebviewWindow,
    runtime: State<'_, AgentRuntime>,
    run_id: String,
) -> CmdResult<HarnessTurn> {
    harness_caller(&runtime, &caller, &run_id)?;
    Ok(runtime.harness_turn(&run_id).await?)
}

/// Run ONE tool call of a harness-driven run through the registry, approval gate (bound to the
/// parameter hash), sandbox and audit trail.
#[tauri::command]
#[specta::specta]
pub async fn harness_tool(
    caller: WebviewWindow,
    runtime: State<'_, AgentRuntime>,
    run_id: String,
    tool_call_id: String,
    tool_name: String,
    args: serde_json::Value,
) -> CmdResult<HarnessToolResult> {
    harness_caller(&runtime, &caller, &run_id)?;
    Ok(runtime.harness_tool(&run_id, &tool_call_id, &tool_name, args).await?)
}

/// End a harness-driven run: persist the finished turn into history and emit the terminal event.
#[tauri::command]
#[specta::specta]
pub async fn harness_finish(
    caller: WebviewWindow,
    runtime: State<'_, AgentRuntime>,
    run_id: String,
    outcome: HarnessOutcome,
) -> CmdResult<()> {
    harness_caller(&runtime, &caller, &run_id)?;
    Ok(runtime.harness_finish(&run_id, outcome).await?)
}
