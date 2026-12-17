//! Application-level commands: lifecycle, settings, window control, updates.

use std::sync::Arc;

use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager, State, WebviewWindow};

use crate::{
    agent::tools::sandbox::{SandboxHandle, SandboxPrefs, SandboxStatus},
    error::{AppError, CmdResult},
    settings::{AppSettings, Presentation, SettingsPatch, SettingsStore},
    windows::{
        companion::{self, Navigate, WindowController, MAIN},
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
    let visible = companion::ready(&app, caller.label());
    if caller.label() == MAIN && visible {
        // The first reveal ends the process-start startup clock; a quiet autostart launch
        // never becomes visible, so it never reports and never checks for updates.
        crate::startup_revealed();
        maybe_check_for_updates(&app);
    }
    visible
}

/// One quiet, opt-in check after the interface is up: the same signed updater lease path the
/// Settings check uses, never installing anything, announcing a found update only through the
/// shared toast gate. Nothing else runs unless the user turned it on.
fn maybe_check_for_updates(app: &AppHandle) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let Some(settings) = app.try_state::<Arc<SettingsStore>>() else {
        return;
    };
    if !settings.get().auto_update_check {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match crate::github_update::check().await {
            Ok(status) if status.available => {
                let version = status.version.clone().unwrap_or_default();
                let _ = crate::announce_toast(
                    &app,
                    "Helios AI update available",
                    &format!("Version {version} is available. Open Settings → About to install it."),
                );
                return;
            }
            Ok(_) => {}
            Err(error) => tracing::warn!("startup GitHub update check failed: {error}"),
        }
        match updates::check(&app, false).await {
            Ok(status) if status.available => {
                let version = status.version.clone().unwrap_or_default();
                // The check runs after the window is up and focused, which the background gate
                // suppresses; the announcement still honours the notifications setting and DND.
                let _ = crate::announce_toast(
                    &app,
                    "Helios AI update available",
                    &format!("Version {version} is available. Open Settings to review and install it."),
                );
            }
            Ok(_) => {}
            Err(error) => tracing::warn!("startup update check failed: {error}"),
        }
    });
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

/// The empty companion asks to be a bar of this logical height; `None` asks for the full chat.
#[tauri::command]
#[specta::specta]
pub fn fit_companion(app: AppHandle, caller: WebviewWindow, height: Option<f64>) {
    if caller.label() == companion::COMPANION {
        companion::fit_bar(&app, height);
    }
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

/// The zones a snap action targets: halves of the monitor's work area, or its quadrants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SnapZone {
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// A monitor work area in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WorkArea {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

/// The target rectangle (x, y, width, height) of a snap zone. Odd sizes split with the remainder
/// on the right/bottom edge, matching how Windows Snap divides a work area.
fn snap_rect(zone: SnapZone, area: WorkArea) -> (i32, i32, i32, i32) {
    let width = area.right - area.left;
    let height = area.bottom - area.top;
    let half_width = width / 2;
    let half_height = height / 2;
    match zone {
        SnapZone::Left => (area.left, area.top, half_width, height),
        SnapZone::Right => (area.left + half_width, area.top, width - half_width, height),
        SnapZone::TopLeft => (area.left, area.top, half_width, half_height),
        SnapZone::TopRight => (area.left + half_width, area.top, width - half_width, half_height),
        SnapZone::BottomLeft => (area.left, area.top + half_height, half_width, height - half_height),
        SnapZone::BottomRight => {
            (area.left + half_width, area.top + half_height, width - half_width, height - half_height)
        }
    }
}

/// Grow a snapped rectangle to the window's minimum size and slide it back inside the work area,
/// so quadrants on small screens neither get clamped by the window chrome past the work-area edge
/// nor leave the screen. The minimum yields to the work area when the area itself is smaller.
fn clamp_snap_rect(rect: (i32, i32, i32, i32), area: WorkArea, min: (i32, i32)) -> (i32, i32, i32, i32) {
    let (x, y, width, height) = rect;
    let area_width = (area.right - area.left).max(1);
    let area_height = (area.bottom - area.top).max(1);
    let width = width.max(min.0).min(area_width);
    let height = height.max(min.1).min(area_height);
    let x = x.min(area.right - width).max(area.left);
    let y = y.min(area.bottom - height).max(area.top);
    (x, y, width, height)
}

/// Pure mapping from a control action to its zone; every snap action has one.
fn snap_zone(action: MainWindowAction) -> Option<SnapZone> {
    match action {
        MainWindowAction::SnapLeft => Some(SnapZone::Left),
        MainWindowAction::SnapRight => Some(SnapZone::Right),
        MainWindowAction::SnapTopLeft => Some(SnapZone::TopLeft),
        MainWindowAction::SnapTopRight => Some(SnapZone::TopRight),
        MainWindowAction::SnapBottomLeft => Some(SnapZone::BottomLeft),
        MainWindowAction::SnapBottomRight => Some(SnapZone::BottomRight),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum MainWindowAction {
    Minimize,
    Maximize,
    Restore,
    Hide,
    SnapLeft,
    SnapRight,
    SnapTopLeft,
    SnapTopRight,
    SnapBottomLeft,
    SnapBottomRight,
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
        MainWindowAction::SnapLeft
        | MainWindowAction::SnapRight
        | MainWindowAction::SnapTopLeft
        | MainWindowAction::SnapTopRight
        | MainWindowAction::SnapBottomLeft
        | MainWindowAction::SnapBottomRight => {
            // The mapping above is total for snap actions; nothing else reaches this arm.
            let zone = snap_zone(action).expect("snap actions map to a zone");
            snap_main(&w, zone)?;
            companion::sync_visibility(&app, MAIN);
            return Ok(());
        }
    };
    result.map_err(|e| crate::error::AppError::Internal(e.to_string()))?;
    companion::sync_visibility(&app, MAIN);
    Ok(())
}

/// Move the main window into a zone of its current monitor's work area. Restores first so a
/// maximized window does not keep its maximized flag while resized.
#[cfg(windows)]
fn snap_main(w: &WebviewWindow, zone: SnapZone) -> CmdResult<()> {
    use windows::Win32::{
        Foundation::HWND,
        Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
        UI::WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER},
    };
    let _ = w.unmaximize();
    let internal = |message: &str| crate::error::AppError::Internal(message.into());
    let hwnd = HWND(w.hwnd().map_err(|e| internal(&e.to_string()))?.0);
    // SAFETY: the handle belongs to this process's live window; the monitor query takes no pointers.
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: `info` is a valid MONITORINFO with cbSize set for the duration of the call.
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return Err(internal("Could not read the monitor's work area.").into());
    }
    let area =
        WorkArea { left: info.rcWork.left, top: info.rcWork.top, right: info.rcWork.right, bottom: info.rcWork.bottom };
    let scale = w.scale_factor().unwrap_or(1.0);
    let min = ((companion::MAIN_MIN.0 * scale).ceil() as i32, (companion::MAIN_MIN.1 * scale).ceil() as i32);
    let (x, y, width, height) = clamp_snap_rect(snap_rect(zone, area), area, min);
    // SAFETY: the live handle and plain coordinates are valid for the call; the flags keep the
    // z-order and focus untouched so snapping never raises the window above its peers.
    if unsafe { SetWindowPos(hwnd, None, x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE) }.is_err() {
        return Err(internal("Could not move the window into its snap zone.").into());
    }
    Ok(())
}

#[cfg(not(windows))]
fn snap_main(_w: &WebviewWindow, _zone: SnapZone) -> CmdResult<()> {
    Err(crate::error::AppError::Internal("Window snapping is supported on Windows.".into()).into())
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
        native_prime: cfg!(all(windows, feature = "prime-runtime")),
    })
}

/// Whether the user's own Pi agent is installed, and which model it would use. Reads only Pi's
/// launcher location and its default model name, never its credentials.
#[tauri::command]
#[specta::specta]
pub fn get_pi_status() -> crate::agent::pi::locate::PiStatus {
    crate::agent::pi::locate::status()
}

/// Whether the Helios agent harness can run here (its sidecar is installed and a usable Node.js is
/// found). Probing Node starts a process the first time, so it runs off the UI thread.
#[tauri::command]
#[specta::specta]
pub async fn get_harness_status() -> crate::agent::harness::locate::HarnessStatus {
    tokio::task::spawn_blocking(crate::agent::harness::locate::status).await.unwrap_or_else(|_| {
        crate::agent::harness::locate::HarnessStatus {
            found: false,
            node_version: None,
            detail: "The Helios harness could not be checked.".into(),
            source: None,
            commit: None,
            harness_version: None,
        }
    })
}

/// How the harness in use compares with the newest commit on GitHub.
#[tauri::command]
#[specta::specta]
pub async fn check_harness_update(
    profile: State<'_, crate::storage::recovery::DataProfile>,
) -> CmdResult<crate::agent::harness::update::HarnessUpdate> {
    crate::agent::harness::update::check_update(&profile.0).await.map_err(|reason| AppError::Io(reason).into())
}

/// One click: download the latest harness from GitHub, build it here and switch to it. It runs in the background;
/// progress is read with [`get_harness_install_state`]. `force` rebuilds even when the latest commit is installed.
#[tauri::command]
#[specta::specta]
pub async fn install_harness_runtime(
    installer: State<'_, Arc<crate::agent::harness::update::HarnessInstaller>>,
    profile: State<'_, crate::storage::recovery::DataProfile>,
    force: bool,
) -> CmdResult<()> {
    installer.start(profile.0.clone(), force).map_err(|reason| AppError::InvalidInput(reason).into())
}

#[tauri::command]
#[specta::specta]
pub fn get_harness_install_state(
    installer: State<'_, Arc<crate::agent::harness::update::HarnessInstaller>>,
) -> crate::agent::harness::update::HarnessInstallState {
    installer.state()
}

/// Stop the download or build in progress. The harness already in use stays in use.
#[tauri::command]
#[specta::specta]
pub fn cancel_harness_install(installer: State<'_, Arc<crate::agent::harness::update::HarnessInstaller>>) {
    installer.cancel();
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
    let companion_dot = patch.companion_dot;
    let next = settings.patch(patch).await?;
    let docked = app.state::<Arc<WindowController>>().state(companion::COMPANION).is_docked();
    if let (Some(on_top), Some(w)) = (always_on_top, companion::window(&app)) {
        // The dot is always on top; the setting applies to the open chat.
        if !docked {
            let _ = w.set_always_on_top(on_top);
        }
    }
    if let Some(enabled) = companion_dot {
        companion::apply_dot_setting(&app, enabled);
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
pub async fn hide_companion(app: AppHandle, pill_only: Option<bool>) {
    if pill_only == Some(true) {
        companion::hide_pill(&app);
        return;
    }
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

/// Looks for a newer GitHub release (Preview pre-releases included). Read-only.
#[tauri::command]
#[specta::specta]
pub async fn check_github_update() -> CmdResult<crate::github_update::GithubUpdateStatus> {
    Ok(crate::github_update::check().await?)
}

/// Downloads, verifies and installs the reviewed GitHub release, then restarts the app. The
/// interface only calls this after the user confirms.
#[tauri::command]
#[specta::specta]
pub async fn install_github_update(app: AppHandle, release_identity: String) -> CmdResult<()> {
    app.state::<crate::agent::runtime::AgentRuntime>().ensure_saved()?;
    Ok(crate::github_update::install(&app, &release_identity).await?)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_zones_cover_the_work_area_with_the_remainder_on_the_far_side() {
        let area = WorkArea { left: 0, top: 0, right: 1920, bottom: 1040 };
        assert_eq!(snap_rect(SnapZone::Left, area), (0, 0, 960, 1040));
        assert_eq!(snap_rect(SnapZone::Right, area), (960, 0, 960, 1040));
        assert_eq!(snap_rect(SnapZone::TopLeft, area), (0, 0, 960, 520));
        assert_eq!(snap_rect(SnapZone::TopRight, area), (960, 0, 960, 520));
        assert_eq!(snap_rect(SnapZone::BottomLeft, area), (0, 520, 960, 520));
        assert_eq!(snap_rect(SnapZone::BottomRight, area), (960, 520, 960, 520));
        // A secondary monitor to the left with an odd size: the extra pixel goes right and down.
        let odd = WorkArea { left: -1921, top: -1041, right: 0, bottom: 0 };
        assert_eq!(snap_rect(SnapZone::Left, odd), (-1921, -1041, 960, 1041));
        assert_eq!(snap_rect(SnapZone::Right, odd), (-961, -1041, 961, 1041));
        assert_eq!(snap_rect(SnapZone::TopLeft, odd), (-1921, -1041, 960, 520));
        assert_eq!(snap_rect(SnapZone::BottomLeft, odd), (-1921, -521, 960, 521));
    }

    #[test]
    fn every_snap_action_maps_to_one_zone_and_only_them() {
        assert_eq!(snap_zone(MainWindowAction::SnapLeft), Some(SnapZone::Left));
        assert_eq!(snap_zone(MainWindowAction::SnapRight), Some(SnapZone::Right));
        assert_eq!(snap_zone(MainWindowAction::SnapTopLeft), Some(SnapZone::TopLeft));
        assert_eq!(snap_zone(MainWindowAction::SnapTopRight), Some(SnapZone::TopRight));
        assert_eq!(snap_zone(MainWindowAction::SnapBottomLeft), Some(SnapZone::BottomLeft));
        assert_eq!(snap_zone(MainWindowAction::SnapBottomRight), Some(SnapZone::BottomRight));
        for plain in
            [MainWindowAction::Minimize, MainWindowAction::Maximize, MainWindowAction::Restore, MainWindowAction::Hide]
        {
            assert_eq!(snap_zone(plain), None);
        }
    }

    #[test]
    fn control_actions_keep_their_camel_case_wire_names() {
        for (wire, action) in [
            ("minimize", MainWindowAction::Minimize),
            ("maximize", MainWindowAction::Maximize),
            ("restore", MainWindowAction::Restore),
            ("hide", MainWindowAction::Hide),
            ("snapLeft", MainWindowAction::SnapLeft),
            ("snapRight", MainWindowAction::SnapRight),
            ("snapTopLeft", MainWindowAction::SnapTopLeft),
            ("snapTopRight", MainWindowAction::SnapTopRight),
            ("snapBottomLeft", MainWindowAction::SnapBottomLeft),
            ("snapBottomRight", MainWindowAction::SnapBottomRight),
        ] {
            let parsed: MainWindowAction = serde_json::from_str(&format!("\"{wire}\""))
                .unwrap_or_else(|e| panic!("{wire} must stay on the wire: {e}"));
            assert_eq!(parsed, action);
        }
        // Near-miss spellings are rejected rather than guessed.
        assert!(serde_json::from_str::<MainWindowAction>("\"SnapLeft\"").is_err());
        assert!(serde_json::from_str::<MainWindowAction>("\"snapleft\"").is_err());
    }
}
