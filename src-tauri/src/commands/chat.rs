//! Starting, cancelling and approving agent runs.

use std::sync::Arc;

use tauri::{ipc::Channel, State};

use crate::{
    agent::{
        events::AgentEvent,
        permissions::Decision,
        runtime::{frontend::FrontendToolOutcome, valid_id, AgentRuntime, StartRunRequest, UnsavedRun},
    },
    error::{AppError, CmdResult},
};

#[tauri::command]
#[specta::specta]
pub fn list_unsaved_runs(runtime: State<'_, AgentRuntime>) -> Vec<UnsavedRun> {
    runtime.unsaved_runs()
}

#[tauri::command]
#[specta::specta]
pub async fn retry_run_save(runtime: State<'_, AgentRuntime>, run_id: String) -> CmdResult<()> {
    Ok(runtime.retry_save(&run_id).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn discard_run_result(runtime: State<'_, AgentRuntime>, run_id: String) -> CmdResult<()> {
    Ok(runtime.discard_unsaved(&run_id).await?)
}

/// Start a run. Events stream over `on_event`; the run keeps going (and persisting its result) if
/// the window is hidden. The caller supplies `request.runId`, so it can cancel immediately,
/// even before this call has returned.
#[tauri::command]
#[specta::specta]
pub async fn start_run(
    runtime: State<'_, AgentRuntime>,
    request: StartRunRequest,
    on_event: Channel<AgentEvent>,
) -> CmdResult<()> {
    Ok(runtime.start_run(request, Arc::new(on_event)).await?)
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
    runtime: State<'_, AgentRuntime>,
    run_id: String,
    tool_call_id: String,
    outcome: FrontendToolOutcome,
) -> CmdResult<()> {
    if !valid_id(&run_id) || tool_call_id.is_empty() || tool_call_id.len() > 200 {
        return Err(AppError::InvalidInput("invalid run or tool call id".into()).into());
    }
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
