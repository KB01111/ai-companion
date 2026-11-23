//! Narrow attachment transfers. External paths come exclusively from native dialogs.
use crate::{
    agent::runtime::{
        jobs::{CapabilityResult, JobStatus},
        AgentRuntime,
    },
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
    app: AppHandle,
    db: State<'_, Db>,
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
    let dir = db.profile_for(&conversation_id, &profile.0)?;
    let db = db.for_conversation(&conversation_id)?;
    import_owned(app, &runtime, db, dir, conversation_id, filename, std::io::Cursor::new(bytes)).await
}

#[tauri::command]
#[specta::specta]
pub async fn pick_asset(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    db: State<'_, Db>,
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
        .add_filter(
            "Attachments",
            &[
                "txt", "md", "csv", "json", "rs", "ts", "tsx", "js", "jsx", "py", "css", "html", "xml", "yaml", "yml",
                "toml", "cs", "cpp", "h", "go", "java", "sql", "sh", "ps1", "docx", "xlsx", "png", "jpg", "jpeg",
                "webp", "pdf", "wav", "mp3",
            ],
        )
        .pick_file(move |v| {
            let _ = tx.send(v);
        });
    let Some(path) = rx.await.ok().flatten().and_then(|v| v.into_path().ok()) else {
        return Ok(None);
    };
    let dir = db.profile_for(&conversation_id, &profile.0)?;
    let db = db.for_conversation(&conversation_id)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| AppError::InvalidInput("Unsupported filename.".into()))?
        .to_string();
    let file = File::open(path)
        .map_err(|_| AppError::InvalidInput("Could not open the selected file. Choose it again.".into()))?;
    Ok(Some(import_owned(app, &runtime, db, dir, conversation_id, name, file).await?))
}

async fn import_owned(
    app: AppHandle,
    runtime: &AgentRuntime,
    db: Db,
    profile: std::path::PathBuf,
    conversation: String,
    filename: String,
    source: impl std::io::Read + Send + 'static,
) -> CmdResult<AssetRef> {
    let id = runtime
        .start_capability_job(
            "attachment-import",
            Some(conversation.clone()),
            Some(super::capabilities::observer(app)),
            move |ctx| async move {
                ctx.progress(10).await?;
                let token = ctx.token.clone();
                let asset = ctx
                    .blocking(move || {
                        db.with(|c| assets::import_cancellable(c, &profile, &conversation, &filename, source, &token))
                    })
                    .await?;
                ctx.progress(90).await?;
                Ok(CapabilityResult::ImportedAsset { asset })
            },
        )
        .await?;
    loop {
        let job = runtime.capability_jobs().await?.into_iter().find(|j| j.id == id).ok_or_else(|| {
            AppError::Internal("Attachment operation is unavailable. Retry attaching the file.".into())
        })?;
        if job.status != JobStatus::Running {
            if let Some(error) = job.error {
                return Err(AppError::InvalidInput(error).into());
            }
            return match job.result {
                Some(CapabilityResult::ImportedAsset { asset }) => Ok(asset),
                _ => Err(AppError::InvalidInput("Attachment import cancelled. Attach the file again to retry.".into())
                    .into()),
            };
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
}

/// The label records what was actually captured: the primary display by default, or the display
/// the user picked.
fn screenshot_provenance(monitor: Option<usize>) -> &'static str {
    if monitor.is_some() {
        "explicit-display-screenshot"
    } else {
        "explicit-primary-display-screenshot"
    }
}

#[tauri::command]
#[specta::specta]
pub async fn capture_screenshot(
    db: State<'_, Db>,
    runtime: State<'_, AgentRuntime>,
    profile: State<'_, DataProfile>,
    conversation_id: String,
    monitor: Option<usize>,
) -> CmdResult<AssetRef> {
    let dir = db.profile_for(&conversation_id, &profile.0)?;
    Ok(runtime
        .conversation_operation(conversation_id.clone(), move |c| {
            crate::storage::conversations::get(c, &conversation_id)?;
            let png = crate::screenshot::capture_monitor(monitor)?;
            let mut asset = assets::import(c, &dir, &conversation_id, "Screenshot.png", png.as_slice())?;
            let provenance = screenshot_provenance(monitor);
            c.execute("UPDATE assets SET provenance=?2 WHERE id=?1", rusqlite::params![asset.id, provenance])?;
            asset.provenance = provenance.into();
            Ok(asset)
        })
        .await?)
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
    let dir = db.profile_for(&conversation_id, &profile.0)?;
    let db = db.for_conversation(&conversation_id)?;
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
    let dir = db.profile_for(&conversation_id, &profile.0)?;
    let db = db.for_conversation(&conversation_id)?;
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
pub async fn read_asset_context(db: State<'_, Db>, conversation_id: String, id: String) -> CmdResult<Option<String>> {
    let db = db.for_conversation(&conversation_id)?;
    Ok(db
        .call(move |c| {
            assets::get(c, &conversation_id, &id)?;
            assets::context(c, &id)
        })
        .await?)
}

#[tauri::command]
#[specta::specta]
pub async fn transcribe_attachment(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    db: State<'_, Db>,
    profile: State<'_, DataProfile>,
    secrets: State<'_, crate::state::Secrets>,
    conversation_id: String,
    id: String,
) -> CmdResult<String> {
    let dir = db.profile_for(&conversation_id, &profile.0)?;
    let input = crate::audio_input::prepare_transcription(
        db.for_conversation(&conversation_id)?,
        dir,
        &*secrets.0,
        &conversation_id,
        &id,
    )?;
    Ok(runtime
        .start_capability_job(
            "audio-transcription",
            Some(conversation_id),
            Some(super::capabilities::observer(app)),
            move |ctx| crate::audio_input::transcribe_owned(ctx, input),
        )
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
    let dir = db.profile_for(&conversation_id, &profile.0)?;
    let db = db.for_conversation(&conversation_id)?;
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
    db.call(move |c| crate::storage::recovery::atomic_write(&path, &assets::read(c, &dir, &conversation_id, &id)?))
        .await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshot_provenance_names_the_display_that_was_captured() {
        assert_eq!(screenshot_provenance(None), "explicit-primary-display-screenshot");
        assert_eq!(screenshot_provenance(Some(1)), "explicit-display-screenshot");
    }
}
