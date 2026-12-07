//! User-initiated transfers, with native dialogs owning every external path.
use crate::{
    agent::runtime::AgentRuntime,
    error::{AppError, CmdResult},
    security::secrets::delete_provider_credentials,
    state::Secrets,
    storage::{
        conversations, messages,
        recovery::{self, DataProfile},
        Db,
    },
    windows::companion::{WindowController, WindowState},
};
use std::sync::Arc;
use tauri::{AppHandle, State, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

async fn pick(
    app: &AppHandle,
    window: &Arc<WindowState>,
    caller: &WebviewWindow,
    save: Option<&str>,
) -> Option<std::path::PathBuf> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let _dialog_guard = window.native_dialog();
    let dialog = app.dialog().file().set_parent(caller);
    if let Some(name) = save {
        dialog.set_file_name(name).save_file(move |v| {
            let _ = tx.send(v);
        });
    } else {
        dialog.add_filter("Helios backup", &["zip", "sqlite", "db"]).pick_file(move |v| {
            let _ = tx.send(v);
        });
    }
    rx.await.ok().flatten().and_then(|v| v.into_path().ok())
}

async fn confirm(app: &AppHandle, window: &Arc<WindowState>, caller: &WebviewWindow, message: &str) -> bool {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let _dialog_guard = window.native_dialog();
    app.dialog().message(message).parent(caller).title("Helios AI data").buttons(MessageDialogButtons::OkCancel).show(
        move |v| {
            let _ = tx.send(v);
        },
    );
    rx.await.unwrap_or(false)
}

pub(super) fn external_target(profile: &DataProfile, path: &std::path::Path) -> Result<(), AppError> {
    // Never overwrite live database, journal, staged restore or internal recovery artifacts.
    let parent = path.parent().ok_or_else(|| AppError::InvalidInput("Choose a file location.".into()))?;
    if dunce::canonicalize(parent)?.starts_with(dunce::canonicalize(&profile.0)?)
        || (path.exists() && dunce::canonicalize(path)?.starts_with(dunce::canonicalize(&profile.0)?))
    {
        return Err(AppError::InvalidInput("Save exports outside the app data folder.".into()));
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn export_conversation(
    app: AppHandle,
    db: State<'_, Db>,
    profile: State<'_, DataProfile>,
    window: State<'_, Arc<WindowController>>,
    caller: WebviewWindow,
    id: String,
) -> CmdResult<bool> {
    if db.is_temporary(&id) {
        return Err(AppError::InvalidInput(
            "Temporary transcripts cannot be exported. Copy any text you want to keep before closing.".into(),
        )
        .into());
    }
    let window = window.state(caller.label());
    if !confirm(
        &app,
        &window,
        &caller,
        "This readable export contains unencrypted conversation text and tool results. Store it somewhere private.",
    )
    .await
    {
        return Ok(false);
    }
    let Some(path) = pick(&app, &window, &caller, Some("conversation.md")).await else {
        return Ok(false);
    };
    external_target(&profile, &path)?;
    db.call(move |c| {
        let conv = conversations::get(c, &id)?;
        let mut text = format!("# {}\n\n", conv.title);
        for message in messages::list_for_conversation(c, &id)? {
            text.push_str(&format!("## {}\n\n", message.role.as_str()));
            for part in message.parts {
                match part {
                    crate::storage::models::MessagePart::Text { text: value } => {
                        text.push_str(&value);
                        text.push_str("\n\n");
                    }
                    crate::storage::models::MessagePart::ToolCall { tool_name, result, .. } => {
                        text.push_str(&format!("Tool: {tool_name}\n\n{}\n\n", result.unwrap_or_default()))
                    }
                    other => {
                        text.push_str(&other.readable());
                        text.push_str("\n\n");
                    }
                }
            }
        }
        recovery::atomic_write(&path, text.as_bytes())
    })
    .await?;
    Ok(true)
}

#[tauri::command]
#[specta::specta]
pub async fn backup_data(
    app: AppHandle,
    db: State<'_, Db>,
    profile: State<'_, DataProfile>,
    window: State<'_, Arc<WindowController>>,
    caller: WebviewWindow,
) -> CmdResult<bool> {
    let window = window.state(caller.label());
    if !confirm(&app,&window,&caller,"Backups contain unencrypted conversations and settings. API keys remain in Credential Manager and are not included.").await{return Ok(false);}
    let Some(path) = pick(&app, &window, &caller, Some("helios-backup.zip")).await else {
        return Ok(false);
    };
    external_target(&profile, &path)?;
    let directory = profile.0.clone();
    db.call(move |c| crate::storage::backup::write_complete(c, &directory, &path)).await?;
    Ok(true)
}

#[tauri::command]
#[specta::specta]
pub async fn restore_data(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    profile: State<'_, DataProfile>,
    window: State<'_, Arc<WindowController>>,
    caller: WebviewWindow,
) -> CmdResult<bool> {
    let window = window.state(caller.label());
    let Some(path) = pick(&app, &window, &caller, None).await else {
        return Ok(false);
    };
    if !confirm(&app,&window,&caller,"Restore this backup and restart? Current data will be kept as pre-restore.sqlite. Restored workspace permissions will be cleared. API keys are unchanged.").await{return Ok(false);}
    runtime.prepare_data_change().await?;
    let dir = profile.0.clone();
    let result = tokio::task::spawn_blocking(move || crate::storage::backup::stage_complete(&dir, &path))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))
        .and_then(|v| v);
    if let Err(e) = result {
        runtime.resume_after_failed_exit();
        return Err(e.into());
    }
    app.restart();
}

#[tauri::command]
#[specta::specta]
#[allow(clippy::too_many_arguments)] // All but delete_credentials are injected native context, not IPC data.
pub async fn reset_data(
    app: AppHandle,
    db: State<'_, Db>,
    runtime: State<'_, AgentRuntime>,
    profile: State<'_, DataProfile>,
    account_proxy: State<'_, crate::accounts::AccountProxy>,
    local_ai: State<'_, crate::localai::LocalAi>,
    secrets: State<'_, Secrets>,
    window: State<'_, Arc<WindowController>>,
    caller: WebviewWindow,
    delete_credentials: bool,
) -> CmdResult<bool> {
    let window = window.state(caller.label());
    let message = if delete_credentials {
        "Reset all conversations/settings and delete this profile's saved API keys? The app will restart. Export a backup first if needed."
    } else {
        "Reset all conversations/settings? Saved API keys will be kept. The app will restart. Export a backup first if needed."
    };
    if !confirm(&app, &window, &caller, message).await {
        return Ok(false);
    }
    runtime.prepare_data_change().await?;
    let result = async {
        if delete_credentials {
            // Cancel any active Local AI download/start and clear its on-disk key first so a busy
            // Local AI cannot fail after other credentials were already wiped.
            local_ai.cancel();
            local_ai.forget_credentials(&profile.0).await?;
            crate::integrations::delete_credentials(&db, &*secrets.0)?;
            delete_provider_credentials(&*secrets.0)?;
            // The managed account server keeps its account sign-ins on disk, outside Credential Manager.
            account_proxy.remove(&profile.0).await?;
        }
        let dir = profile.0.clone();
        tokio::task::spawn_blocking(move || recovery::stage_reset(&dir))
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?
    }
    .await;
    if let Err(e) = result {
        runtime.resume_after_failed_exit();
        return Err(e.into());
    }
    app.restart();
}

#[tauri::command]
#[specta::specta]
pub async fn export_diagnostics(
    app: AppHandle,
    db: State<'_, Db>,
    profile: State<'_, DataProfile>,
    window: State<'_, Arc<WindowController>>,
    caller: WebviewWindow,
) -> CmdResult<bool> {
    let window = window.state(caller.label());
    let Some(path) = pick(&app, &window, &caller, Some("companion-diagnostics.json")).await else {
        return Ok(false);
    };
    external_target(&profile, &path)?;
    let schema = db.schema_version()?;
    let report = crate::storage::diagnostics::report(
        &app.package_info().version.to_string(),
        tauri::webview_version().ok(),
        schema,
        &profile.0,
    );
    recovery::atomic_write(&path, &serde_json::to_vec_pretty(&report).map_err(AppError::from)?)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transfer_targets_reject_the_entire_profile_subtree() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("assets")).unwrap();
        let profile = DataProfile(root.path().to_path_buf());
        assert!(external_target(&profile, &root.path().join("companion.db")).is_err());
        assert!(external_target(&profile, &root.path().join("assets").join("blob")).is_err());
        assert!(external_target(&profile, &root.path().join("assets").join("..").join("file")).is_err());
        assert!(external_target(&profile, &outside.path().join("safe.zip")).is_ok());
    }
}
