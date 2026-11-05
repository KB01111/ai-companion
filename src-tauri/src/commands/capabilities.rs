use crate::{
    agent::runtime::{
        jobs::{CapabilityJob, CapabilityResult, JobObserver},
        AgentRuntime,
    },
    capabilities::{self, CapabilityProfile, CapabilityService},
    error::{AppError, CmdResult},
    shared_state::SharedStateChanged,
    state::Secrets,
    storage::{kv, Db},
};
use std::sync::Arc;
use tauri::{AppHandle, State};
use tauri_specta::Event;

#[derive(Clone, serde::Serialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityJobChanged {
    pub job: CapabilityJob,
}

pub(crate) fn observer(app: AppHandle) -> JobObserver {
    Arc::new(move |job| {
        if let Some(owner) = &job.conversation_id {
            SharedStateChanged::history(&app, owner, false);
        }
        for label in [crate::windows::companion::MAIN, crate::windows::companion::COMPANION] {
            let _ = CapabilityJobChanged { job: job.clone() }.emit_to(&app, label);
        }
    })
}
#[tauri::command]
#[specta::specta]
pub async fn get_capability_profile(db: State<'_, Db>, secrets: State<'_, Secrets>) -> CmdResult<CapabilityProfile> {
    Ok(capabilities::profile(&db, &*secrets.0)?)
}

#[tauri::command]
#[specta::specta]
pub async fn test_capability_service(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    secrets: State<'_, Secrets>,
    service: CapabilityService,
    key: Option<String>,
) -> CmdResult<String> {
    let key = match key {
        Some(k) => capabilities::validate_key(&k)?,
        None => capabilities::credential(&*secrets.0, service)?,
    };
    Ok(runtime
        .start_capability_job("service-test", None, Some(observer(app)), move |ctx| async move {
            ctx.progress(10).await?;
            Ok(CapabilityResult::Connection { models: capabilities::test_connection(service, &key).await? })
        })
        .await?)
}

#[tauri::command]
#[specta::specta]
pub async fn save_capability_service(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    secrets: State<'_, Secrets>,
    service: CapabilityService,
    key: Option<String>,
    vision_model: Option<String>,
) -> CmdResult<()> {
    let key = match key {
        Some(k) => capabilities::validate_key(&k)?,
        None => capabilities::credential(&*secrets.0, service)?,
    };
    let models = capabilities::test_connection(service, &key).await?;
    if service == CapabilityService::Openai && vision_model.as_ref().is_some_and(|m| !models.contains(m)) {
        return Err(AppError::InvalidInput(
            "Choose a vision model from the tested service's supported model list.".into(),
        )
        .into());
    }
    let secrets = secrets.0.clone();
    runtime
        .profile_operation(move |c| {
            let previous = secrets.get(service.account())?;
            secrets.set(service.account(), &key)?;
            if service == CapabilityService::Openai {
                if let Err(error) = kv::set(c, "capabilityVisionModel", &vision_model) {
                    match previous {
                        Some(value) => secrets.set(service.account(), &value)?,
                        None => secrets.delete(service.account())?,
                    };
                    return Err(error);
                }
            }
            Ok(())
        })
        .await?;
    SharedStateChanged::Providers.broadcast(&app);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn remove_capability_key(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    secrets: State<'_, Secrets>,
    service: CapabilityService,
) -> CmdResult<()> {
    let secrets = secrets.0.clone();
    runtime.profile_operation(move |_| secrets.delete(service.account())).await?;
    SharedStateChanged::Providers.broadcast(&app);
    Ok(())
}
#[tauri::command]
#[specta::specta]
pub async fn list_capability_jobs(runtime: State<'_, AgentRuntime>) -> CmdResult<Vec<CapabilityJob>> {
    Ok(runtime.capability_jobs().await?)
}
#[tauri::command]
#[specta::specta]
pub async fn cancel_capability_job(runtime: State<'_, AgentRuntime>, id: String) -> CmdResult<()> {
    runtime.cancel_capability_job(&id);
    Ok(())
}
#[tauri::command]
#[specta::specta]
pub async fn resolve_capability_save(runtime: State<'_, AgentRuntime>, id: String, discard: bool) -> CmdResult<()> {
    Ok(runtime.resolve_capability_save(&id, discard).await?)
}
