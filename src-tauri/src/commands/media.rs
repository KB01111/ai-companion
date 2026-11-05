//! Explicit media actions work independently of the selected chat provider's tools.
use crate::voice::{VoiceControl, VoiceOptions, VoiceSnapshot};
use crate::{
    agent::runtime::{jobs::CapabilityResult, AgentRuntime},
    capabilities::{self, CapabilityService},
    error::{AppError, CmdResult},
    media_http::ImageRequest,
    state::Secrets,
    storage::{
        models::{ArtifactVersion, MessagePart},
        recovery::DataProfile,
        Db,
    },
};
use std::sync::Arc;
use tauri::{ipc::Channel, AppHandle, Manager, State, WebviewWindow};
use tauri_specta::Event;

#[derive(Clone, serde::Serialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct VoiceChanged {
    pub session: VoiceSnapshot,
}
#[tauri::command]
#[specta::specta]
pub async fn list_audio_devices() -> CmdResult<Vec<String>> {
    tokio::task::spawn_blocking(crate::media_audio::devices)
        .await
        .map_err(|_| AppError::Internal("Audio device discovery stopped.".into()))?
        .map_err(Into::into)
}
#[tauri::command]
#[specta::specta]
pub fn list_voice_sessions(runtime: State<'_, AgentRuntime>) -> Vec<VoiceSnapshot> {
    runtime.voice_registry().list()
}
#[tauri::command]
#[specta::specta]
pub fn voice_control(runtime: State<'_, AgentRuntime>, id: String, action: VoiceControl) -> CmdResult<()> {
    if matches!(action, VoiceControl::Stop) {
        runtime.cancel_capability_job(&id);
        return Ok(());
    }
    Ok(runtime.voice_registry().control(&id, action)?)
}
#[tauri::command]
#[specta::specta]
pub async fn start_voice(
    app: AppHandle,
    caller: WebviewWindow,
    runtime: State<'_, AgentRuntime>,
    conversation_id: String,
    options: VoiceOptions,
    on_event: Channel<crate::agent::events::AgentEvent>,
) -> CmdResult<String> {
    let key = capabilities::credential(&*app.state::<Secrets>().0, CapabilityService::Openai)?;
    crate::agent::runtime::frontend::validate_context(&options.context)?;
    let profile = app.state::<Db>().profile_for(&conversation_id, &app.state::<DataProfile>().0)?;
    let db = app.state::<Db>().for_conversation(&conversation_id)?;
    let registry = runtime.voice_registry();
    let permit = registry.device_gate.clone().try_acquire_owned().map_err(|_| {
        AppError::InvalidInput(
            "A voice or dictation session already owns the audio device. Stop it from either window first.".into(),
        )
    })?;
    let window = caller.label().to_string();
    let start = registry.reserve(
        &window,
        options.stop_on_hide,
        caller.is_visible().map_err(|_| AppError::Internal("Could not read voice window visibility.".into()))?,
    )?;
    let sink = Arc::new(crate::shared_state::WindowRunSink {
        app: app.clone(),
        owner_window: window.clone(),
        channel: on_event,
    });
    let observer = Arc::new(move |session: VoiceSnapshot| {
        for label in [crate::windows::companion::MAIN, crate::windows::companion::COMPANION] {
            let _ = VoiceChanged { session: session.clone() }.emit_to(&app, label);
        }
    });
    let input = crate::voice::SessionInput {
        runtime: runtime.inner().clone(),
        registry,
        db,
        profile,
        owner: conversation_id.clone(),
        window,
        key,
        options,
        observer,
        sink,
        permit,
        start,
    };
    let app = caller.app_handle().clone();
    Ok(runtime
        .start_capability_job("voice", Some(conversation_id), Some(super::capabilities::observer(app)), move |ctx| {
            crate::voice::session(ctx, input)
        })
        .await?)
}

#[tauri::command]
#[specta::specta]
pub async fn image_gallery(db: State<'_, Db>, conversation_id: String) -> CmdResult<Vec<ArtifactVersion>> {
    let db = db.for_conversation(&conversation_id)?;
    Ok(crate::media_images::gallery(&db, &conversation_id)?)
}
#[tauri::command]
#[specta::specta]
pub async fn image_action(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    db: State<'_, Db>,
    profile: State<'_, DataProfile>,
    secrets: State<'_, Secrets>,
    conversation_id: String,
    request: ImageRequest,
) -> CmdResult<String> {
    crate::media_http::validate_image_request(&request)?;
    let key = capabilities::credential(&*secrets.0, CapabilityService::Openai)?;
    let profile = db.profile_for(&conversation_id, &profile.0)?;
    let db = db.for_conversation(&conversation_id)?;
    let owner = conversation_id.clone();
    Ok(runtime
        .start_capability_job(
            "image",
            Some(conversation_id),
            Some(super::capabilities::observer(app)),
            move |ctx| async move {
                let work_db = db.clone();
                let work_profile = profile.clone();
                let work_owner = owner.clone();
                let work = request.clone();
                let token = ctx.token.clone();
                let prepared = ctx
                    .blocking(move || crate::media_images::prepare(&work_db, &work_profile, &work_owner, &work, &token))
                    .await?;
                ctx.progress(10).await?;
                let png = crate::media_http::images(&key, &request, prepared.references, &ctx.token).await?;
                ctx.progress(85).await?;
                let token = ctx.token.clone();
                let artifact = ctx
                    .blocking(move || {
                        crate::media_images::persist(
                            &db,
                            &profile,
                            &owner,
                            &request,
                            (prepared.id, prepared.version),
                            png,
                            &token,
                        )
                    })
                    .await?;
                Ok(CapabilityResult::Content { parts: vec![MessagePart::Artifact { artifact }] })
            },
        )
        .await?)
}
