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
        updater_configured: cfg!(feature = "updater"),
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
        use tauri_plugin_updater::UpdaterExt;

        let updater = app.updater().map_err(|e| AppError::NotConfigured(format!("updater is not configured: {e}")))?;
        match updater.check().await {
            Ok(Some(update)) => {
                let version = update.version.clone();
                if install {
                    use tauri::Manager;
                    let runtime = app.state::<crate::agent::runtime::AgentRuntime>();
                    runtime.prepare_exit().await?;
                    // Signature verification against the configured public key is always on.
                    let installed = update
                        .download_and_install(|_, _| {}, || {})
                        .await
                        .map_err(|e| AppError::Internal(format!("update failed: {e}")));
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
            Err(e) => Err(AppError::Internal(format!("could not check for updates: {e}"))),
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
