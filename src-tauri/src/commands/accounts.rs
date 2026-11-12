//! The optional managed account server behind the Accounts provider (see `crate::accounts`).
//!
//! Setting it up saves a generated client key as the Accounts provider's key, exactly as if the
//! user had pasted it, so chats, Prime and tools use the server through the ordinary provider path.
use serde::Deserialize;
use specta::Type;
use tauri::{AppHandle, Manager, State};

use crate::{
    accounts::{self, AccountProxy, AccountProxyStatus, AccountService},
    agent::{
        providers::{endpoint_overrides, ProviderId},
        runtime::AgentRuntime,
    },
    error::{AppError, AppResult, CmdResult},
    security::secrets::provider_account,
    state::Secrets,
    storage::recovery::DataProfile,
};

use super::providers::{replace_key, store_endpoint};

#[derive(Deserialize, Type)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum AccountProxyAction {
    /// Download (once), configure and start. Replaces any Accounts key and address saved before.
    SetUp,
    Start,
    /// Download the pinned program again over a changed one. Keeps the sign-ins and the key.
    Repair,
    Stop,
    SignIn {
        service: AccountService,
    },
    /// Stop and delete the program, its configuration, the saved sign-ins and the client key.
    Remove,
}

fn saved_key(secrets: &Secrets) -> AppResult<String> {
    secrets
        .0
        .get(&provider_account(ProviderId::Accounts.as_str()))?
        .ok_or_else(|| AppError::NotConfigured("The account server is not set up. Choose Set up for me first.".into()))
}

#[tauri::command]
#[specta::specta]
pub async fn account_proxy_status(
    profile: State<'_, DataProfile>,
    proxy: State<'_, AccountProxy>,
) -> CmdResult<AccountProxyStatus> {
    Ok(proxy.status(&profile.0).await)
}

#[tauri::command]
#[specta::specta]
pub async fn account_proxy_action(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    secrets: State<'_, Secrets>,
    profile: State<'_, DataProfile>,
    proxy: State<'_, AccountProxy>,
    action: AccountProxyAction,
) -> CmdResult<AccountProxyStatus> {
    let provider = ProviderId::Accounts;
    match action {
        AccountProxyAction::SetUp => {
            let key = accounts::new_client_key();
            let port = proxy.set_up(&profile.0, &key).await?;
            let store = secrets.0.clone();
            let saved = runtime
                .profile_operation(move |c| {
                    let previous = endpoint_overrides(c)?.remove(provider.as_str());
                    store_endpoint(c, provider, accounts::endpoint_override(port))?;
                    if let Err(error) = replace_key(c, store.as_ref(), provider, Some(&key)) {
                        // Keep the address that was saved before when the key cannot be kept.
                        return match store_endpoint(c, provider, previous) {
                            Ok(()) => Err(error),
                            Err(restore) => Err(AppError::Internal(format!(
                                "{error}. The previous Accounts address could not be restored either: {restore}"
                            ))),
                        };
                    }
                    Ok(())
                })
                .await;
            if let Err(error) = saved {
                // A server whose key the app could not keep is of no use: stop it and forget the
                // port so the panel offers Set up again.
                let error = match proxy.abandon_setup(&profile.0).await {
                    Ok(()) => error,
                    Err(cleanup) => AppError::Internal(format!("{error}. {cleanup}")),
                };
                return Err(error.into());
            }
            crate::shared_state::SharedStateChanged::Providers.broadcast(&app);
        }
        AccountProxyAction::Start => proxy.start(&profile.0, &saved_key(&secrets)?).await?,
        AccountProxyAction::Repair => proxy.repair(&profile.0, &saved_key(&secrets)?).await?,
        AccountProxyAction::Stop => proxy.stop().await,
        AccountProxyAction::SignIn { service } => {
            proxy.sign_in(&profile.0, &saved_key(&secrets)?, service).await?;
            // The model list depends on which accounts are signed in.
            runtime.profile_operation(move |c| crate::storage::kv::clear_models(c, provider.as_str())).await?;
            crate::shared_state::SharedStateChanged::Providers.broadcast(&app);
        }
        AccountProxyAction::Remove => {
            proxy.remove(&profile.0).await?;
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
    Ok(proxy.status(&profile.0).await)
}

/// Start a server the user set up earlier, without delaying the window. A failure is logged and
/// shows as "Stopped" in Settings, where Start reports the reason.
pub fn start_in_background(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let profile = app.state::<DataProfile>().0.clone();
        let proxy = app.state::<AccountProxy>();
        let status = proxy.status(&profile).await;
        if !(status.supported && status.installed && status.configured) {
            return;
        }
        let Ok(key) = saved_key(&app.state::<Secrets>()) else {
            return;
        };
        // A reset that keeps credentials empties the database but keeps the server and its key. Put
        // the server's address back so the provider does not fall to the default port.
        if let Some(endpoint) = status.port.and_then(accounts::endpoint_override) {
            let restored = app
                .state::<AgentRuntime>()
                .profile_operation(move |c| {
                    if endpoint_overrides(c)?.contains_key(ProviderId::Accounts.as_str()) {
                        return Ok(false);
                    }
                    store_endpoint(c, ProviderId::Accounts, Some(endpoint))?;
                    Ok(true)
                })
                .await;
            match restored {
                Ok(true) => crate::shared_state::SharedStateChanged::Providers.broadcast(&app),
                Ok(false) => {}
                Err(error) => tracing::warn!("could not restore the account server's address: {error}"),
            }
        }
        if let Err(error) = proxy.start(&profile, &key).await {
            tracing::warn!("the managed account server did not start: {error}");
        }
    });
}
