//! Application-level commands: lifecycle, settings, window control, updates.

use std::sync::Arc;

use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tauri_plugin_window_state::AppHandleExt;

use crate::{
    agent::tools::sandbox::{SandboxHandle, SandboxPrefs, SandboxStatus},
    error::CmdResult,
    settings::{AppSettings, Presentation, SettingsPatch, SettingsStore},
    windows::{
        companion::{self, Navigate, WindowController, MAIN, STATE_FLAGS},
        shortcut::{self, ShortcutManager, ShortcutStatus},
    },
};

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub data_dir: String,
    pub webview_version: Option<String>,
    pub shortcut: ShortcutStatus,
    pub updater_configured: bool,
    pub native_prime: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub configured: bool,
    pub available: bool,
    pub version: Option<String>,
    pub message: String,
}

/// The frontend has mounted: reveal the window (unless this is a background autostart).
#[tauri::command]
#[specta::specta]
pub fn app_ready(app: AppHandle, caller: WebviewWindow) -> bool {
    companion::ready(&app, caller.label())
}

/// Functional navigation can begin only after this caller's event listeners are installed.
#[tauri::command]
#[specta::specta]
pub fn set_navigation_ready(app: AppHandle, caller: WebviewWindow, ready: bool) {
    companion::navigation_ready(&app, caller.label(), ready);
}

#[tauri::command]
#[specta::specta]
pub fn set_overlay_open(caller: WebviewWindow, controller: State<'_, Arc<WindowController>>, open: bool) {
    controller.state(caller.label()).overlay_open.store(open, std::sync::atomic::Ordering::SeqCst);
}

#[tauri::command]
#[specta::specta]
pub fn show_main(app: AppHandle, navigation: Option<Navigate>) -> CmdResult<()> {
    if let Some(Navigate::Conversation { id }) = &navigation {
        if !crate::agent::runtime::valid_id(id) {
            return Err(crate::error::AppError::InvalidInput("invalid conversation id".into()).into());
        }
    }
    companion::show_main(&app, navigation);
    Ok(())
}

#[derive(Debug, Clone, Copy, serde::Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum MainWindowAction {
    Minimize,
    Maximize,
    Restore,
    Hide,
}

#[tauri::command]
#[specta::specta]
pub async fn control_main(app: AppHandle, action: MainWindowAction) -> CmdResult<()> {
    let w = app
        .get_webview_window(MAIN)
        .ok_or_else(|| crate::error::AppError::Internal("Main window is missing".into()))?;
    let result = match action {
        MainWindowAction::Minimize => w.minimize(),
        MainWindowAction::Maximize => w.maximize(),
        MainWindowAction::Restore => w.unmaximize().and_then(|_| w.unminimize()),
        MainWindowAction::Hide => {
            close_window_temporary(&app, MAIN).await?;
            companion::hide_for(&app, MAIN);
            return Ok(());
        }
    };
    result.map_err(|e| crate::error::AppError::Internal(e.to_string()))?;
    companion::sync_visibility(&app, MAIN);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn get_app_info(
    app: AppHandle,
    shortcuts: State<'_, Arc<ShortcutManager>>,
    profile: State<'_, crate::storage::recovery::DataProfile>,
) -> CmdResult<AppInfo> {
    let dir = &profile.0;
    Ok(AppInfo {
        name: app.package_info().name.clone(),
        version: app.package_info().version.to_string(),
        data_dir: dir.to_string_lossy().into_owned(),
        webview_version: tauri::webview_version().ok(),
        shortcut: shortcuts.status(),
        updater_configured: cfg!(feature = "updater")
            && crate::update_auth::ServiceConfig::embedded().is_ok_and(|c| c.configured()),
        native_prime: cfg!(all(windows, feature = "prime-runtime-preview")),
    })
}

#[tauri::command]
#[specta::specta]
pub fn get_settings(settings: State<'_, Arc<SettingsStore>>) -> AppSettings {
    settings.get()
}

/// What the sandbox can do on this computer and whether the assistant is being offered it.
#[tauri::command]
#[specta::specta]
pub fn get_sandbox_status(settings: State<'_, Arc<SettingsStore>>, sandbox: State<'_, SandboxHandle>) -> SandboxStatus {
    let s = settings.get();
    SandboxStatus::new(&*sandbox.inner().0, SandboxPrefs { enabled: s.sandbox_enabled, backend: s.sandbox_backend })
}

#[tauri::command]
#[specta::specta]
pub async fn update_settings(
    app: AppHandle,
    settings: State<'_, Arc<SettingsStore>>,
    patch: SettingsPatch,
) -> CmdResult<AppSettings> {
    let always_on_top = patch.always_on_top;
    let next = settings.patch(patch).await?;
    if let (Some(on_top), Some(w)) = (always_on_top, companion::window(&app)) {
        let _ = w.set_always_on_top(on_top);
    }
    Ok(next)
}

#[tauri::command]
#[specta::specta]
pub async fn set_shortcut(
    app: AppHandle,
    settings: State<'_, Arc<SettingsStore>>,
    shortcuts: State<'_, Arc<ShortcutManager>>,
    accelerator: String,
) -> CmdResult<ShortcutStatus> {
    let _guard = shortcuts.mutation.lock().await;
    let previous = shortcuts.status();
    let status = shortcut::change(&app, &shortcuts, accelerator.trim())?;
    let accel = accelerator.trim().to_string();
    let saved = settings
        .update(|s| {
            s.shortcut = accel;
            Ok(())
        })
        .await;
    if let Err(e) = saved {
        shortcut::restore(&app, &shortcuts, previous);
        return Err(e.into());
    }
    shortcut::commit_change(&app, &previous, &status);
    Ok(status)
}

#[tauri::command]
#[specta::specta]
pub async fn set_presentation(
    app: AppHandle,
    settings: State<'_, Arc<SettingsStore>>,
    mode: Presentation,
) -> CmdResult<()> {
    let next = settings
        .update(|s| {
            s.presentation = mode;
            Ok(())
        })
        .await?;
    companion::set_presentation(&app, mode, (next.expanded_width, next.expanded_height));
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn show_companion(app: AppHandle) {
    companion::show(&app);
}

#[tauri::command]
#[specta::specta]
pub async fn hide_companion(app: AppHandle) {
    if app.state::<Arc<WindowController>>().state(companion::COMPANION).dialog_open() {
        return;
    }
    if close_window_temporary(&app, companion::COMPANION).await.is_ok() {
        companion::hide(&app);
    }
}

/// Called by a trusted link activation, never by a model tool or navigation callback.
#[tauri::command]
#[specta::specta]
pub fn open_external(url: String) -> CmdResult<()> {
    let url = crate::security::navigation::external_url(&url)?;
    crate::platform::windows::open_browser(url.as_str())?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn quit_app(app: AppHandle) {
    let _ = app.save_window_state(STATE_FLAGS);
    crate::quit(&app);
}

#[tauri::command]
#[specta::specta]
pub async fn check_for_updates(app: AppHandle, install: bool) -> CmdResult<UpdateStatus> {
    if install {
        app.state::<crate::agent::runtime::AgentRuntime>().ensure_saved()?;
    }
    Ok(updates::check(&app, install).await?)
}

#[tauri::command]
#[specta::specta]
pub fn get_update_auth(
    auth: State<'_, crate::update_auth::UpdateAuth>,
    secrets: State<'_, crate::state::Secrets>,
) -> CmdResult<crate::update_auth::UpdateAuthStatus> {
    Ok(auth.status(&crate::update_auth::ServiceConfig::embedded()?, &*secrets.0)?)
}

#[tauri::command]
#[specta::specta]
pub async fn sign_in_for_updates(
    auth: State<'_, crate::update_auth::UpdateAuth>,
    secrets: State<'_, crate::state::Secrets>,
) -> CmdResult<crate::update_auth::UpdateAuthStatus> {
    Ok(auth.sign_in(&crate::update_auth::ServiceConfig::embedded()?, &*secrets.0).await?)
}

#[tauri::command]
#[specta::specta]
pub fn sign_out_for_updates(
    auth: State<'_, crate::update_auth::UpdateAuth>,
    secrets: State<'_, crate::state::Secrets>,
) -> CmdResult<crate::update_auth::UpdateAuthStatus> {
    auth.sign_out(&*secrets.0)?;
    Ok(auth.status(&crate::update_auth::ServiceConfig::embedded()?, &*secrets.0)?)
}

mod updates {
    use super::UpdateStatus;
    use crate::error::AppResult;
    use tauri::AppHandle;

    #[cfg(not(feature = "updater"))]
    pub async fn check(_app: &AppHandle, _install: bool) -> AppResult<UpdateStatus> {
        Ok(UpdateStatus {
            configured: false,
            available: false,
            version: None,
            message: "In-app updates are unavailable in this custom build. Install an update-enabled Helios AI build."
                .into(),
        })
    }

    #[cfg(feature = "updater")]
    pub async fn check(app: &AppHandle, install: bool) -> AppResult<UpdateStatus> {
        use crate::error::AppError;
        use crate::update_auth::{self, ServiceConfig, UpdateAuth};
        use tauri::Manager;
        use tauri_plugin_updater::UpdaterExt;

        let config = ServiceConfig::embedded()?;
        if !config.configured() {
            let status = app.state::<UpdateAuth>().status(&config, &*app.state::<crate::state::Secrets>().0)?;
            return Ok(UpdateStatus { configured: false, available: false, version: None, message: status.message });
        }
        let auth = app.state::<UpdateAuth>();
        let secrets = app.state::<crate::state::Secrets>();
        let lease = auth.lease(&config, &*secrets.0).await?;
        let raw = tokio::select! {biased;_=lease.cancel.cancelled()=>return Err(AppError::Security("Private update check was cancelled. Sign in again.".into())),r=update_auth::manifest(&lease)=>r?};
        let Some(raw) = raw else {
            return Ok(UpdateStatus {
                configured: true,
                available: false,
                version: None,
                message: "No signed release has been published yet.".into(),
            });
        };
        let mut headers = http::HeaderMap::new();
        let mut authorization = http::HeaderValue::from_str(&format!("Bearer {}", lease.token))
            .map_err(|_| AppError::Security("Invalid Google authorization. Sign in again.".into()))?;
        authorization.set_sensitive(true);
        headers.insert(http::header::AUTHORIZATION, authorization);
        let updater = app
            .updater_builder()
            .clear_headers()
            .headers(headers)
            .endpoints(vec![lease
                .gateway
                .join("/updates/latest.json")
                .map_err(|_| AppError::NotConfigured("Invalid update service.".into()))?])
            .map_err(|_| AppError::NotConfigured("Invalid update service endpoint.".into()))?
            .configure_client(|client| {
                client
                    .redirect(reqwest::redirect::Policy::none())
                    .connect_timeout(std::time::Duration::from_secs(10))
                    .timeout(std::time::Duration::from_secs(600))
            })
            .build()
            .map_err(|_| AppError::NotConfigured("The signed updater is not configured.".into()))?;
        match updater.restore_update(raw) {
            Ok(Some(update)) => {
                update_auth::validate_download(&lease.gateway, &update.download_url)?;
                let version = update.version.clone();
                if install {
                    let runtime = app.state::<crate::agent::runtime::AgentRuntime>();
                    if lease.cancel.is_cancelled() {
                        return Err(AppError::Security("Private update installation was cancelled.".into()));
                    }
                    runtime.prepare_exit().await?;
                    // Signature verification against the configured public key is always on.
                    let installed = tokio::select! {biased;
                        _=lease.cancel.cancelled()=>Err(AppError::Security("Private update installation was cancelled.".into())),
                        result=update.download_and_install(|_, _| {}, || {})=>result.map_err(|_|AppError::Internal("The private update could not be downloaded or its signature/version could not be verified.".into()))
                    };
                    if let Err(e) = installed {
                        runtime.resume_after_failed_exit();
                        return Err(e);
                    }
                    app.restart();
                }
                Ok(UpdateStatus {
                    configured: true,
                    available: true,
                    message: format!("Version {version} is available."),
                    version: Some(version),
                })
            }
            Ok(None) => Ok(UpdateStatus {
                configured: true,
                available: false,
                version: None,
                message: "You are up to date.".into(),
            }),
            Err(_) => Err(AppError::Internal(
                "The private update manifest is invalid or does not support this platform.".into(),
            )),
        }
    }
}

async fn close_window_temporary(app: &AppHandle, owner: &str) -> CmdResult<()> {
    let ids = app.state::<crate::agent::runtime::AgentRuntime>().close_temporary_chats(Some(owner)).await?;
    for id in ids {
        crate::shared_state::SharedStateChanged::history(app, &id, true);
    }
    Ok(())
}
