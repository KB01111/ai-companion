//! Native user actions only. No checkout publication or model tool entry points.
#[cfg(not(feature = "prime-runtime-preview"))]
use crate::error::AppError;
use crate::{
    agent::runtime::AgentRuntime,
    error::CmdResult,
    storage::{
        coding_workspaces::{CodingWorkspaceReplacement, CodingWorkspaceState, PatchReview},
        Db,
    },
};
use tauri::{AppHandle, State};

#[tauri::command]
#[specta::specta]
pub async fn get_coding_workspace_state(
    db: State<'_, Db>,
    runtime: State<'_, AgentRuntime>,
    conversation_id: String,
) -> CmdResult<CodingWorkspaceState> {
    #[cfg(feature = "prime-runtime-preview")]
    let available = runtime.native_prime_available();
    #[cfg(not(feature = "prime-runtime-preview"))]
    let available = {
        let _ = runtime;
        false
    };
    Ok(db.call(move |conn| crate::storage::coding_workspaces::state(conn, &conversation_id, available)).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn prepare_coding_workspace(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    conversation_id: String,
    replacement: Option<CodingWorkspaceReplacement>,
) -> CmdResult<String> {
    #[cfg(feature = "prime-runtime-preview")]
    return Ok(runtime
        .prepare_coding_checkout_owned(conversation_id, replacement, Some(super::capabilities::observer(app)))
        .await?);
    #[cfg(not(feature = "prime-runtime-preview"))]
    {
        let _ = (app, runtime, conversation_id, replacement);
        Err(AppError::NotConfigured("Install a Helios build with the native Coding runtime.".into()).into())
    }
}

#[tauri::command]
#[specta::specta]
pub async fn preview_coding_patch(
    runtime: State<'_, AgentRuntime>,
    conversation_id: String,
    workspace_id: String,
) -> CmdResult<PatchReview> {
    #[cfg(feature = "prime-runtime-preview")]
    return Ok(runtime.preview_coding_patch(conversation_id, workspace_id).await?);
    #[cfg(not(feature = "prime-runtime-preview"))]
    {
        let _ = (runtime, conversation_id, workspace_id);
        Err(AppError::NotConfigured("Install a Helios build with the native Coding runtime.".into()).into())
    }
}

#[tauri::command]
#[specta::specta]
pub async fn apply_coding_patch(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    conversation_id: String,
    workspace_id: String,
    expected_revision: i64,
    review_hash: String,
) -> CmdResult<String> {
    #[cfg(feature = "prime-runtime-preview")]
    return Ok(runtime
        .apply_coding_patch_owned(
            conversation_id,
            workspace_id,
            expected_revision,
            review_hash,
            Some(super::capabilities::observer(app)),
        )
        .await?);
    #[cfg(not(feature = "prime-runtime-preview"))]
    {
        let _ = (app, runtime, conversation_id, workspace_id, expected_revision, review_hash);
        Err(AppError::NotConfigured("Install a Helios build with the native Coding runtime.".into()).into())
    }
}
