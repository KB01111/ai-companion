//! System tray icon and menu.

use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle,
};

use super::companion::{self, Navigate, SettingsSection};

const OPEN: &str = "tray-open";
const COMPANION: &str = "tray-companion";
const NEW_CHAT: &str = "tray-new";
const SETTINGS: &str = "tray-settings";
const QUIT: &str = "tray-quit";

pub fn build(app: &AppHandle) -> tauri::Result<()> {
    let menu = Menu::with_items(
        app,
        &[
            &MenuItem::with_id(app, OPEN, "Open AI Companion", true, None::<&str>)?,
            &MenuItem::with_id(app, COMPANION, "Open companion window", true, None::<&str>)?,
            &MenuItem::with_id(app, NEW_CHAT, "New conversation", true, None::<&str>)?,
            &MenuItem::with_id(app, SETTINGS, "Settings", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, QUIT, "Quit AI Companion", true, None::<&str>)?,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip("AI Companion")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            OPEN => companion::show_main(app, None),
            COMPANION => companion::show(app),
            NEW_CHAT => companion::show_main(app, Some(Navigate::NewConversation)),
            SETTINGS => companion::show_main(app, Some(Navigate::Settings { section: SettingsSection::General })),
            QUIT => crate::quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                companion::show_main(tray.app_handle(), None);
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}
