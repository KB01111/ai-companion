//! Global activation shortcut.
//!
//! The default (Alt+Space) is frequently claimed by PowerToys Run and similar launchers. A
//! registration failure is reported rather than forced: the app falls back to a second shortcut,
//! tells the user which one is active and why, and lets them pick another in Settings.

use std::{str::FromStr, sync::Mutex};

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::AppHandle;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};
use tauri_specta::Event;

use crate::{
    error::{AppError, AppResult},
    settings::FALLBACK_SHORTCUT,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutStatus {
    /// The shortcut the user asked for.
    pub requested: String,
    /// The shortcut that is actually registered, if any.
    pub active: Option<String>,
    /// Why the requested shortcut could not be registered.
    pub conflict: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct ShortcutStatusChanged {
    pub status: ShortcutStatus,
}

pub struct ShortcutManager {
    status: Mutex<ShortcutStatus>,
    pub mutation: tokio::sync::Mutex<()>,
}

impl ShortcutManager {
    pub fn new(requested: &str) -> Self {
        Self {
            status: Mutex::new(ShortcutStatus { requested: requested.into(), active: None, conflict: None }),
            mutation: tokio::sync::Mutex::new(()),
        }
    }

    pub fn status(&self) -> ShortcutStatus {
        self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
}

/// Parse and validate an accelerator string. A shortcut without a modifier would hijack a key.
pub fn parse(accelerator: &str) -> AppResult<Shortcut> {
    let accel = accelerator.trim();
    if accel.is_empty() {
        return Err(AppError::InvalidInput("shortcut is empty".into()));
    }
    let shortcut = Shortcut::from_str(accel)
        .map_err(|e| AppError::InvalidInput(format!("'{accel}' is not a valid shortcut: {e}")))?;
    if shortcut.mods.is_empty() {
        return Err(AppError::InvalidInput("a shortcut needs at least one modifier (Ctrl, Alt, Shift or Win)".into()));
    }
    Ok(shortcut)
}

fn try_register(app: &AppHandle, accelerator: &str) -> AppResult<()> {
    let shortcut = parse(accelerator)?;
    let gs = app.global_shortcut();
    if gs.is_registered(shortcut) {
        return Ok(());
    }
    gs.register(shortcut)
        .map_err(|e| AppError::Internal(format!("{accelerator} is already in use by another application ({e})")))
}

fn publish(app: &AppHandle, manager: &ShortcutManager, status: ShortcutStatus) -> ShortcutStatus {
    *manager.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = status.clone();
    if let Some(tray) = app.tray_by_id("main") {
        let label = status
            .active
            .as_ref()
            .map(|key| format!("Helios AI — {key}"))
            .unwrap_or_else(|| "Helios AI — no shortcut active; click to open".into());
        let _ = tray.set_tooltip(Some(label));
    }
    let _ = ShortcutStatusChanged { status: status.clone() }.emit(app);
    status
}

/// Register the requested shortcut, falling back to the secondary one on conflict.
pub fn register_with_fallback(app: &AppHandle, manager: &ShortcutManager, requested: &str) -> ShortcutStatus {
    release_active(app, manager);
    let status = match try_register(app, requested) {
        Ok(()) => ShortcutStatus { requested: requested.into(), active: Some(requested.into()), conflict: None },
        Err(e) => {
            tracing::warn!("global shortcut {requested} unavailable: {e}");
            let active = (requested != FALLBACK_SHORTCUT && try_register(app, FALLBACK_SHORTCUT).is_ok())
                .then(|| FALLBACK_SHORTCUT.to_string());
            ShortcutStatus { requested: requested.into(), active, conflict: Some(e.to_string()) }
        }
    };
    publish(app, manager, status)
}

/// Stage a shortcut change. Keep the previous registration until settings commit.
pub fn change(app: &AppHandle, manager: &ShortcutManager, requested: &str) -> AppResult<ShortcutStatus> {
    parse(requested)?;
    let previous = manager.status();
    if same_shortcut(previous.active.as_deref(), Some(requested)) {
        return Ok(publish(
            app,
            manager,
            ShortcutStatus { requested: requested.into(), active: previous.active, conflict: None },
        ));
    }
    match try_register(app, requested) {
        Ok(()) => Ok(publish(
            app,
            manager,
            ShortcutStatus { requested: requested.into(), active: Some(requested.into()), conflict: None },
        )),
        Err(e) => Err(e),
    }
}

pub fn commit_change(app: &AppHandle, previous: &ShortcutStatus, current: &ShortcutStatus) {
    release_changed(previous.active.as_deref(), current.active.as_deref(), |sc| {
        let _ = app.global_shortcut().unregister(sc);
    });
}

fn release_changed(previous: Option<&str>, current: Option<&str>, unregister: impl FnOnce(Shortcut)) {
    if !same_shortcut(previous, current) {
        if let Some(active) = previous {
            if let Ok(sc) = parse(active) {
                unregister(sc);
            }
        }
    }
}

fn same_shortcut(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => matches!((parse(a), parse(b)), (Ok(a), Ok(b)) if a == b),
        _ => false,
    }
}

fn release_active(app: &AppHandle, manager: &ShortcutManager) {
    if let Some(active) = manager.status().active {
        if let Ok(sc) = parse(&active) {
            let _ = app.global_shortcut().unregister(sc);
        }
    }
}

pub fn restore(app: &AppHandle, manager: &ShortcutManager, mut previous: ShortcutStatus) {
    if same_shortcut(manager.status().active.as_deref(), previous.active.as_deref()) {
        publish(app, manager, previous);
        return;
    }
    release_active(app, manager);
    if let Some(active) = &previous.active {
        if let Err(e) = try_register(app, active) {
            previous.active = None;
            previous.conflict = Some(format!("Could not restore the previous shortcut: {e}"));
        }
    }
    publish(app, manager, previous);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equivalent_shortcut_spellings_never_unregister_the_active_registration() {
        for (old, new) in [("Alt+Space", "alt+space"), ("Ctrl+Shift+Space", "Shift+Control+Space")] {
            let mut registered = vec![parse(old).unwrap()];
            release_changed(Some(old), Some(new), |sc| registered.retain(|registered| *registered != sc));
            assert_eq!(registered, vec![parse(new).unwrap()], "{old} -> {new} must stay registered");
        }
        let mut released = Vec::new();
        release_changed(Some("Alt+Space"), Some("Ctrl+Space"), |sc| released.push(sc));
        assert_eq!(released, vec![parse("Alt+Space").unwrap()]);
    }

    #[test]
    fn accepts_modified_shortcuts() {
        for s in ["Alt+Space", "Ctrl+Shift+Space", "CommandOrControl+Alt+K", "Super+Shift+A"] {
            assert!(parse(s).is_ok(), "{s} should parse");
        }
    }

    #[test]
    fn rejects_bare_keys_and_garbage() {
        for s in ["", "   ", "Space", "A", "Ctrl+", "Ctrl+Banana+Space", "not a shortcut"] {
            assert!(parse(s).is_err(), "{s:?} should be rejected");
        }
    }
}
