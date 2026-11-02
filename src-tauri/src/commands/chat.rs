//! Starting, cancelling and approving agent runs.

use std::sync::Arc;

use tauri::{ipc::Channel, AppHandle, State, WebviewWindow};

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
