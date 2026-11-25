//! The optional local AI behind the Local AI provider (see `crate::localai`).
//!
//! Setting it up saves a generated client key as the Local AI provider's key, exactly as if the
//! user had pasted it, so chats, Prime and tools use the model through the ordinary provider path.
use serde::Deserialize;
use specta::Type;
use tauri::{AppHandle, Manager, State};

use crate::{
    agent::{
        providers::{endpoint_overrides, ProviderId},
        runtime::AgentRuntime,
    },
    error::{AppError, AppResult, CmdResult},
    localai::{self, LocalAi, LocalAiStatus},
    security::secrets::provider_account,
    state::Secrets,
    storage::recovery::DataProfile,
};

use super::providers::{replace_key, store_endpoint};

#[derive(Deserialize, Type)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum LocalAiAction {
    /// Download (once) the server and a model, configure and start. Replaces any Local AI key and
    /// address saved before. Without a model it uses the recommended one.
    SetUp {
        model: Option<String>,
    },
    Start,
    Stop,
    /// Download another model without switching to it.
    InstallModel {
        model: String,
    },
    /// Run a downloaded model. A running server restarts on it.
    UseModel {
        model: String,
    },
    /// Delete a downloaded model.
    RemoveModel {
        model: String,
    },
    /// Use the graphics card (true) or only the processor (false).
    SetGpu {
        enabled: bool,
    },
    /// Download the pinned files again over changed ones. Keeps the other models and the key.
    Repair,
    /// Stop and delete the server, every model, its settings and the client key.
    Remove,
}

fn saved_key(secrets: &Secrets) -> AppResult<String> {
    secrets
        .0
        .get(&provider_account(ProviderId::LocalAi.as_str()))?
        .ok_or_else(|| AppError::NotConfigured("The local AI is not set up. Choose Set up for me first.".into()))
}

#[tauri::command]
#[specta::specta]
pub async fn local_ai_status(profile: State<'_, DataProfile>, local: State<'_, LocalAi>) -> CmdResult<LocalAiStatus> {
    Ok(local.status(&profile.0).await)
}

/// Stop the download or model load that is in progress. A download keeps what it has so far.
#[tauri::command]
#[specta::specta]
pub async fn local_ai_cancel(local: State<'_, LocalAi>) -> CmdResult<()> {
    local.cancel();
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn local_ai_action(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    secrets: State<'_, Secrets>,
    profile: State<'_, DataProfile>,
    local: State<'_, LocalAi>,
    action: LocalAiAction,
) -> CmdResult<LocalAiStatus> {
    let provider = ProviderId::LocalAi;
    match action {
        LocalAiAction::SetUp { model } => {
            let key = localai::new_client_key();
            let port = local.set_up(&profile.0, model.as_deref(), &key).await?;
            let store = secrets.0.clone();
            let saved = runtime
                .profile_operation(move |c| {
                    let previous = endpoint_overrides(c)?.remove(provider.as_str());
                    store_endpoint(c, provider, localai::endpoint_override(port))?;
                    if let Err(error) = replace_key(c, store.as_ref(), provider, Some(&key)) {
                        // Keep the address that was saved before when the key cannot be kept.
                        return match store_endpoint(c, provider, previous) {
                            Ok(()) => Err(error),
                            Err(restore) => Err(AppError::Internal(format!(
                                "{error}. The previous Local AI address could not be restored either: {restore}"
                            ))),
                        };
                    }
                    Ok(())
                })
                .await;
            if let Err(error) = saved {
                // A server whose key the app could not keep is of no use: stop it and forget the
                // port so the panel offers Set up again.
                let error = match local.abandon_setup(&profile.0).await {
                    Ok(()) => error,
                    Err(cleanup) => AppError::Internal(format!("{error}. {cleanup}")),
                };
                return Err(error.into());
            }
            crate::shared_state::SharedStateChanged::Providers.broadcast(&app);
        }
        LocalAiAction::Start => local.start(&profile.0, &saved_key(&secrets)?).await?,
        LocalAiAction::Stop => local.stop(&profile.0).await?,
        LocalAiAction::InstallModel { model } => local.install_model(&profile.0, &model).await?,
        LocalAiAction::UseModel { model } => {
            local.use_model(&profile.0, &model, &saved_key(&secrets)?).await?;
            // The server lists the model it runs, so the cached list is stale.
            runtime.profile_operation(move |c| crate::storage::kv::clear_models(c, provider.as_str())).await?;
            crate::shared_state::SharedStateChanged::Providers.broadcast(&app);
        }
        LocalAiAction::RemoveModel { model } => {
            local.remove_model(&profile.0, &model).await?;
            runtime.profile_operation(move |c| crate::storage::kv::clear_models(c, provider.as_str())).await?;
            crate::shared_state::SharedStateChanged::Providers.broadcast(&app);
        }
        LocalAiAction::SetGpu { enabled } => local.set_gpu(&profile.0, enabled, &saved_key(&secrets)?).await?,
        LocalAiAction::Repair => local.repair(&profile.0, &saved_key(&secrets)?).await?,
        LocalAiAction::Remove => {
            local.remove(&profile.0).await?;
            let store = secrets.0.clone();
            runtime
                .profile_operation(move |c| {
                    store_endpoint(c, provider, None)?;
                    replace_key(c, store.as_ref(), provider, None)
                })
                .await?;
            crate::shared_state::SharedStateChanged::Providers.broadcast(&app);
        }
    }
    Ok(local.status(&profile.0).await)
}

/// Start a server the user left running last time, without delaying the window. A failure is
/// logged and shows as "Stopped" in Settings, where Start reports the reason.
pub fn start_in_background(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let profile = app.state::<DataProfile>().0.clone();
        if !localai::wants_auto_start(&profile) {
            return;
        }
        let Ok(key) = saved_key(&app.state::<Secrets>()) else {
            return;
        };
        // A reset that keeps credentials empties the database but keeps the server and its key. Put
        // the server's address back so the provider does not fall to the default port.
        if let Some(endpoint) = localai::saved_port(&profile).and_then(localai::endpoint_override) {
            let restored = app
                .state::<AgentRuntime>()
                .profile_operation(move |c| {
                    if endpoint_overrides(c)?.contains_key(ProviderId::LocalAi.as_str()) {
                        return Ok(false);
                    }
                    store_endpoint(c, ProviderId::LocalAi, Some(endpoint))?;
                    Ok(true)
                })
                .await;
            match restored {
                Ok(true) => crate::shared_state::SharedStateChanged::Providers.broadcast(&app),
                Ok(false) => {}
                Err(error) => tracing::warn!("could not restore the local AI server's address: {error}"),
            }
        }
        if let Err(error) = app.state::<LocalAi>().start(&profile, &key).await {
            tracing::warn!("the managed local AI server did not start: {error}");
        }
    });
}
