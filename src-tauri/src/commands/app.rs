//! Application-level commands: lifecycle, settings, window control, updates.

use std::sync::Arc;

use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_window_state::AppHandleExt;

use crate::{
    agent::tools::sandbox::{SandboxHandle, SandboxPrefs, SandboxStatus},
    error::CmdResult,
    settings::{AppSettings, Presentation, SettingsPatch, SettingsStore},
    windows::{
        companion::{self, WindowController, STATE_FLAGS},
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
pub fn app_ready(app: AppHandle, controller: State<'_, Arc<WindowController>>) -> bool {
    if controller.mark_ready() && !controller.start_hidden() {
        companion::show(&app);
    }
    controller.is_visible()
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
pub fn hide_companion(app: AppHandle) {
    companion::hide(&app);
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
            message: "Updates are not configured for this build. See the README for how to enable signed updates."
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
