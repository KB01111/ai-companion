//! Narrow attachment transfers. External paths come exclusively from native dialogs.
use crate::{
    agent::runtime::AgentRuntime,
    error::{AppError, CmdResult},
    storage::{assets, models::AssetRef, recovery::DataProfile, Db},
    windows::companion::WindowController,
};
use std::{fs::File, sync::Arc};
use tauri::{AppHandle, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

#[tauri::command]
#[specta::specta]
pub async fn import_asset_bytes(
    runtime: State<'_, AgentRuntime>,
    profile: State<'_, DataProfile>,
    conversation_id: String,
    filename: String,
    bytes: Vec<u8>,
) -> CmdResult<AssetRef> {
    if bytes.len() > assets::MAX_INLINE_BYTES {
        return Err(AppError::InvalidInput(
            "Dropped or pasted attachments are limited to 4 MiB. Use Attach file for files up to 32 MiB.".into(),
        )
        .into());
    }
    let dir = profile.0.clone();
    Ok(runtime
        .profile_operation(move |c| assets::import(c, &dir, &conversation_id, &filename, bytes.as_slice()))
        .await?)
}

#[tauri::command]
#[specta::specta]
pub async fn pick_asset(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    profile: State<'_, DataProfile>,
    window: State<'_, Arc<WindowController>>,
    caller: WebviewWindow,
    conversation_id: String,
) -> CmdResult<Option<AssetRef>> {
    let state = window.state(caller.label());
    let _guard = state.native_dialog();
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_parent(&caller)
        .add_filter("Attachments", &["txt", "md", "csv", "json", "png", "jpg", "jpeg", "webp", "pdf", "wav", "mp3"])
        .pick_file(move |v| {
            let _ = tx.send(v);
        });
    let Some(path) = rx.await.ok().flatten().and_then(|v| v.into_path().ok()) else {
        return Ok(None);
    };
    let dir = profile.0.clone();
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| AppError::InvalidInput("Unsupported filename.".into()))?
        .to_string();
    Ok(Some(
        runtime.profile_operation(move |c| assets::import(c, &dir, &conversation_id, &name, File::open(path)?)).await?,
    ))
}

#[tauri::command]
#[specta::specta]
pub async fn read_asset(
    db: State<'_, Db>,
    profile: State<'_, DataProfile>,
    conversation_id: String,
    id: String,
    offset: u32,
) -> CmdResult<Vec<u8>> {
    let dir = profile.0.clone();
    Ok(db
        .call(move |c| {
            let bytes = assets::read(c, &dir, &conversation_id, &id)?;
            let start = offset as usize;
            if start > bytes.len() {
                return Err(AppError::InvalidInput("Invalid attachment offset.".into()));
            }
            Ok(bytes[start..(start + 256 * 1024).min(bytes.len())].to_vec())
        })
        .await?)
}

#[tauri::command]
#[specta::specta]
pub async fn read_asset_preview(
    db: State<'_, Db>,
    profile: State<'_, DataProfile>,
    conversation_id: String,
    id: String,
) -> CmdResult<Vec<u8>> {
    let dir = profile.0.clone();
    Ok(db
        .call(move |c| {
            let asset = assets::get(c, &conversation_id, &id)?;
            let bytes = assets::read(c, &dir, &conversation_id, &id)?;
            crate::storage::asset_preview::thumbnail(&bytes, &asset.mime)
        })
        .await?)
}

#[tauri::command]
#[specta::specta]
pub async fn export_asset(
    app: AppHandle,
    db: State<'_, Db>,
    profile: State<'_, DataProfile>,
    window: State<'_, Arc<WindowController>>,
    caller: WebviewWindow,
    conversation_id: String,
    id: String,
) -> CmdResult<bool> {
    let owner = conversation_id.clone();
    let asset_id = id.clone();
    let asset = db.call(move |c| assets::get(c, &owner, &asset_id)).await?;
    let state = window.state(caller.label());
    let _guard = state.native_dialog();
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().set_parent(&caller).set_file_name(&asset.filename).save_file(move |v| {
        let _ = tx.send(v);
    });
    let Some(path) = rx.await.ok().flatten().and_then(|v| v.into_path().ok()) else {
        return Ok(false);
    };
    super::data::external_target(&profile, &path)?;
    let dir = profile.0.clone();
    db.call(move |c| crate::storage::recovery::atomic_write(&path, &assets::read(c, &dir, &conversation_id, &id)?))
        .await?;
    Ok(true)
}
