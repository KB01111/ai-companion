//! The floating companion window: visibility, compact/expanded presentation and placement.
//!
//! There is a single, long-lived webview. "Hiding" only hides the native window, so React state,
//! drafts and in-flight runs are untouched and re-showing is instant.

use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, LogicalSize, Manager, PhysicalPosition, WebviewWindow};
use tauri_plugin_window_state::{AppHandleExt, StateFlags};
use tauri_specta::Event;

use crate::settings::{Presentation, SettingsStore};

pub const MAIN: &str = "main";
pub const COMPACT_SIZE: (f64, f64) = (560.0, 120.0);
pub const EXPANDED_MIN: (f64, f64) = (480.0, 400.0);

/// Only the window position is persisted by the window-state plugin; sizes are owned by the
/// presentation modes below.
pub const STATE_FLAGS: StateFlags = StateFlags::POSITION;

#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct VisibilityChanged {
    pub visible: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct PresentationChanged {
    pub mode: Presentation,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum NavigateTarget {
    NewConversation,
    Settings,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct Navigate {
    pub target: NavigateTarget,
}

pub struct WindowController {
    visible: AtomicBool,
    ready: AtomicBool,
    start_hidden: bool,
    dialog_open: AtomicBool,
    resize_generation: AtomicU64,
    presentation: Mutex<Presentation>,
}

impl WindowController {
    pub fn new(start_hidden: bool, presentation: Presentation) -> Self {
        Self {
            visible: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            start_hidden,
            dialog_open: AtomicBool::new(false),
            resize_generation: AtomicU64::new(0),
            presentation: Mutex::new(presentation),
        }
    }

    pub fn presentation(&self) -> Presentation {
        *self.presentation.lock().unwrap()
    }

    pub fn is_visible(&self) -> bool {
        self.visible.load(Ordering::SeqCst)
    }

    /// Native dialogs take focus; hide-on-blur must not fire while one is open.
    pub fn set_dialog_open(&self, open: bool) {
        self.dialog_open.store(open, Ordering::SeqCst);
    }

    pub fn dialog_open(&self) -> bool {
        self.dialog_open.load(Ordering::SeqCst)
    }

    pub fn start_hidden(&self) -> bool {
        self.start_hidden
    }

    /// Returns true the first time it is called.
    pub fn mark_ready(&self) -> bool {
        !self.ready.swap(true, Ordering::SeqCst)
    }
}

pub fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(MAIN)
}

fn controller(app: &AppHandle) -> tauri::State<'_, Arc<WindowController>> {
    app.state::<Arc<WindowController>>()
}

fn set_visible(app: &AppHandle, visible: bool) {
    controller(app).visible.store(visible, Ordering::SeqCst);
    let _ = VisibilityChanged { visible }.emit(app);
}

/// Reveal the window, bring it to the foreground and focus it.
pub fn show(app: &AppHandle) {
    let Some(w) = window(app) else { return };
    place_on_screen(app, &w, !controller(app).is_visible());
    let _ = w.unminimize();
    let _ = w.show();
    focus(app, &w);
    set_visible(app, true);
}

fn focus(app: &AppHandle, w: &WebviewWindow) {
    let _ = w.set_focus();
    if !w.is_focused().unwrap_or(false) {
        // Windows can refuse to hand over the foreground; flashing always-on-top is the
        // sanctioned way to raise the window without a custom native layer.
        let keep = app.state::<Arc<SettingsStore>>().get().always_on_top;
        let _ = w.set_always_on_top(true);
        let _ = w.set_focus();
        let _ = w.set_always_on_top(keep);
    }
}

pub fn hide(app: &AppHandle) {
    let Some(w) = window(app) else { return };
    let _ = w.hide();
    set_visible(app, false);
    let _ = app.save_window_state(STATE_FLAGS);
}

/// Global shortcut / tray behaviour: hidden → reveal; visible and focused → hide; visible but
/// behind other windows → raise it instead of hiding it.
pub fn toggle(app: &AppHandle) {
    let Some(w) = window(app) else { return };
    let showing = w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false);
    if !showing {
        show(app);
    } else if w.is_focused().unwrap_or(false) {
        hide(app);
    } else {
        focus(app, &w);
        set_visible(app, true);
    }
}

pub fn navigate(app: &AppHandle, target: NavigateTarget) {
    show(app);
    let _ = Navigate { target }.emit(app);
}

fn to_logical(w: &WebviewWindow) -> Option<(f64, f64)> {
    let scale = w.scale_factor().ok()?;
    let size = w.inner_size().ok()?.to_logical::<f64>(scale);
    Some((size.width, size.height))
}

/// Switch between the compact launcher and the full conversation window.
pub fn set_presentation(app: &AppHandle, mode: Presentation, expanded: (f64, f64)) {
    let Some(w) = window(app) else { return };
    let ctl = controller(app);
    *ctl.presentation.lock().unwrap() = mode;
    match mode {
        Presentation::Compact => {
            let _ = w.set_resizable(false);
            let _ = w.set_min_size(Some(LogicalSize::new(COMPACT_SIZE.0, COMPACT_SIZE.1)));
            let _ = w.set_size(LogicalSize::new(COMPACT_SIZE.0, COMPACT_SIZE.1));
        }
        Presentation::Expanded => {
            let _ = w.set_min_size(Some(LogicalSize::new(EXPANDED_MIN.0, EXPANDED_MIN.1)));
            let _ = w.set_resizable(true);
            let _ = w.set_size(LogicalSize::new(expanded.0.max(EXPANDED_MIN.0), expanded.1.max(EXPANDED_MIN.1)));
        }
    }
    place_on_screen(app, &w, false);
    let _ = PresentationChanged { mode }.emit(app);
}

/// Called on window resize events; remembers the expanded size once the user stops dragging.
pub fn remember_expanded_size(app: &AppHandle) {
    let ctl = controller(app);
    if ctl.presentation() != Presentation::Expanded {
        return;
    }
    let generation = ctl.resize_generation.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        let ctl = app.state::<Arc<WindowController>>();
        if ctl.resize_generation.load(Ordering::SeqCst) != generation || ctl.presentation() != Presentation::Expanded {
            return;
        }
        let Some((width, height)) = window(&app).and_then(|w| to_logical(&w)) else {
            return;
        };
        let store = app.state::<Arc<SettingsStore>>();
        let _ = store
            .update(|s| {
                s.expanded_width = width;
                s.expanded_height = height;
                Ok(())
            })
            .await;
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Rect {
    fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

fn work_areas(w: &WebviewWindow) -> Vec<Rect> {
    w.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| {
            let a = m.work_area();
            Rect { x: a.position.x, y: a.position.y, w: a.size.width as i32, h: a.size.height as i32 }
        })
        .collect()
}

/// Keep the window on a visible monitor. When it is being revealed, follow the cursor to the
/// monitor the user is working on; otherwise only clamp it inside its current monitor's work area.
fn place_on_screen(_app: &AppHandle, w: &WebviewWindow, follow_cursor: bool) {
    let (Ok(pos), Ok(size)) = (w.outer_position(), w.outer_size()) else {
        return;
    };
    let areas = work_areas(w);
    if areas.is_empty() {
        return;
    }
    let (win_w, win_h) = (size.width as i32, size.height as i32);
    let center = (pos.x + win_w / 2, pos.y + win_h / 2);
    let current = areas.iter().copied().find(|a| a.contains(center.0, center.1));
    let cursor =
        w.cursor_position().ok().and_then(|c| areas.iter().copied().find(|a| a.contains(c.x as i32, c.y as i32)));

    let target = match (current, cursor) {
        (None, c) => Some(c.unwrap_or(areas[0])),
        (Some(cur), Some(c)) if follow_cursor && c != cur => Some(c),
        _ => None,
    };

    let new_pos = if let Some(area) = target {
        // Landed on a different (or no) monitor: centre horizontally, upper fifth vertically.
        Some((area.x + (area.w - win_w) / 2, area.y + area.h / 5))
    } else {
        current.map(|area| clamp_into(area, pos.x, pos.y, win_w, win_h))
    };
    if let Some((x, y)) = new_pos {
        if (x, y) != (pos.x, pos.y) {
            let _ = w.set_position(PhysicalPosition::new(x, y));
        }
    }
}

/// Move a window rectangle so it lies inside `area` (or pinned to its top-left if it is larger).
fn clamp_into(area: Rect, x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    (x.clamp(area.x, (area.x + area.w - w).max(area.x)), y.clamp(area.y, (area.y + area.h - h).max(area.y)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_contains_is_half_open() {
        let r = Rect { x: 0, y: 0, w: 100, h: 50 };
        assert!(r.contains(0, 0));
        assert!(r.contains(99, 49));
        assert!(!r.contains(100, 10));
        assert!(!r.contains(10, 50));
    }

    #[test]
    fn clamping_keeps_windows_inside_the_work_area() {
        let area = Rect { x: 0, y: 0, w: 1920, h: 1040 };
        assert_eq!(
            clamp_into(area, 1800, 1000, 620, 720),
            (1300, 320),
            "expanding near the edge shifts the window up/left"
        );
        assert_eq!(clamp_into(area, -50, -20, 560, 120), (0, 0));
        assert_eq!(clamp_into(area, 100, 100, 560, 120), (100, 100));
        // Secondary monitor to the left (negative coordinates).
        let left = Rect { x: -1920, y: 0, w: 1920, h: 1080 };
        assert_eq!(clamp_into(left, -100, 50, 620, 720), (-620, 50));
    }

    #[test]
    fn controller_tracks_state() {
        let c = WindowController::new(true, Presentation::Compact);
        assert!(!c.is_visible());
        assert!(c.start_hidden());
        assert!(c.mark_ready());
        assert!(!c.mark_ready(), "ready is reported once");
        c.set_dialog_open(true);
        assert!(c.dialog_open());
        assert_eq!(c.presentation(), Presentation::Compact);
    }
}
