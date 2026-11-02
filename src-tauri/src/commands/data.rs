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
    windows::companion::WindowController,
};
use std::sync::Arc;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

async fn pick(app: &AppHandle, window: &WindowController, save: Option<&str>) -> Option<std::path::PathBuf> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    window.set_dialog_open(true);
    let dialog = app.dialog().file();
    if let Some(name) = save {
        dialog.set_file_name(name).save_file(move |v| {
            let _ = tx.send(v);
        });
    } else {
        dialog.add_filter("SQLite backup", &["sqlite", "db"]).pick_file(move |v| {
            let _ = tx.send(v);
        });
    }
    let picked = rx.await.ok().flatten().and_then(|v| v.into_path().ok());
    window.set_dialog_open(false);
    picked
}

async fn confirm(app: &AppHandle, window: &WindowController, message: &str) -> bool {
    let (tx, rx) = tokio::sync::oneshot::channel();
    window.set_dialog_open(true);
    app.dialog().message(message).title("AI Companion data").buttons(MessageDialogButtons::OkCancel).show(move |v| {
        let _ = tx.send(v);
    });
    let accepted = rx.await.unwrap_or(false);
    window.set_dialog_open(false);
    accepted
}

fn external_target(profile: &DataProfile, path: &std::path::Path) -> Result<(), AppError> {
    // Never overwrite live database, journal, staged restore or internal recovery artifacts.
    let parent = path.parent().ok_or_else(|| AppError::InvalidInput("Choose a file location.".into()))?;
    if dunce::canonicalize(parent)? == dunce::canonicalize(&profile.0)? {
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
    id: String,
) -> CmdResult<bool> {
    if !confirm(
        &app,
        &window,
        "This readable export contains unencrypted conversation text and tool results. Store it somewhere private.",
    )
    .await
    {
        return Ok(false);
    }
    let Some(path) = pick(&app, &window, Some("conversation.md")).await else {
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
) -> CmdResult<bool> {
    if !confirm(&app,&window,"Backups contain unencrypted conversations and settings. API keys remain in Credential Manager and are not included.").await{return Ok(false);}
    let Some(path) = pick(&app, &window, Some("companion-backup.sqlite")).await else {
        return Ok(false);
    };
    external_target(&profile, &path)?;
    db.call(move |c| recovery::backup_to(c, &path)).await?;
    Ok(true)
}

#[tauri::command]
#[specta::specta]
pub async fn restore_data(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    profile: State<'_, DataProfile>,
    window: State<'_, Arc<WindowController>>,
) -> CmdResult<bool> {
    let Some(path) = pick(&app, &window, None).await else {
        return Ok(false);
    };
    if !confirm(&app,&window,"Restore this backup and restart? Current data will be kept as pre-restore.sqlite. Restored workspace permissions will be cleared. API keys are unchanged.").await{return Ok(false);}
    runtime.prepare_data_change().await?;
    let dir = profile.0.clone();
    let result = tokio::task::spawn_blocking(move || recovery::stage_restore(&dir, &path))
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
pub async fn reset_data(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    profile: State<'_, DataProfile>,
    secrets: State<'_, Secrets>,
    window: State<'_, Arc<WindowController>>,
    delete_credentials: bool,
) -> CmdResult<bool> {
    let message = if delete_credentials {
        "Reset all conversations/settings and delete this profile's saved API keys? The app will restart. Export a backup first if needed."
    } else {
        "Reset all conversations/settings? Saved API keys will be kept. The app will restart. Export a backup first if needed."
    };
    if !confirm(&app, &window, message).await {
        return Ok(false);
    }
    runtime.prepare_data_change().await?;
    let result = async {
        if delete_credentials {
            delete_provider_credentials(&*secrets.0)?;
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
) -> CmdResult<bool> {
    let Some(path) = pick(&app, &window, Some("companion-diagnostics.json")).await else {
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
