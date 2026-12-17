//! The floating companion window: visibility, panel/expanded presentation and placement.
//!
//! Both roles use long-lived webviews. "Hiding" only hides the native window, so React state,
//! drafts and in-flight runs are untouched and re-showing is instant.

use std::sync::{
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, LogicalSize, Manager, PhysicalPosition, WebviewWindow};
use tauri_plugin_window_state::{AppHandleExt, StateFlags};
use tauri_specta::Event;

use crate::settings::{Presentation, SettingsStore};

pub const MAIN: &str = "main";
pub const COMPANION: &str = "companion";
pub const MAIN_SIZE: (f64, f64) = (1180.0, 800.0);
pub const MAIN_MIN: (f64, f64) = (760.0, 560.0);
pub const PANEL_SIZE: (f64, f64) = (420.0, 600.0);
pub const PANEL_MIN: (f64, f64) = (320.0, 360.0);
pub const EXPANDED_MIN: (f64, f64) = (480.0, 360.0);
/// Logical bounds of the floating three-action companion.
const PILL_SIZE: (f64, f64) = (144.0, 48.0);
/// Logical gap between the default pill and the work-area corner.
const DOT_INSET: f64 = 20.0;
/// Logical height range of the empty companion: a single "ask anything" bar that grows with the
/// draft and attachments, never into a full panel.
const BAR_HEIGHT: (f64, f64) = (44.0, 320.0);

/// The plugin persists geometry under each native label, without restoring startup
/// visibility. MAXIMIZED is included so a maximized window survives a restart; the
/// reveal path already refuses to resize or move a maximized window.
pub const STATE_FLAGS: StateFlags = StateFlags::POSITION.union(StateFlags::SIZE).union(StateFlags::MAXIMIZED);

/// Hiding may persist state at most this often per window; the quit path and the
/// window-state plugin's exit save still write unconditionally.
const STATE_SAVE_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct VisibilityChanged {
    pub visible: bool,
    pub focus_composer: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct PresentationChanged {
    pub mode: Presentation,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type, Event, PartialEq, Eq)]
#[serde(tag = "target", rename_all = "kebab-case")]
pub enum Navigate {
    NewConversation,
    Settings { section: SettingsSection },
    Conversation { id: String },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SettingsSection {
    General,
    Agent,
    Plugins,
    Knowledge,
    Providers,
    Commands,
    Tools,
    Graphics,
    Shortcuts,
    Data,
    About,
}

/// One native state per persistent webview. Only companion follows the global shortcut.
pub struct WindowController {
    main: Arc<WindowState>,
    companion: Arc<WindowState>,
}

impl WindowController {
    pub fn new(autostart: bool, presentation: Presentation) -> Self {
        Self {
            main: Arc::new(WindowState::new(autostart, Presentation::Expanded)),
            companion: Arc::new(WindowState::new(true, presentation)),
        }
    }

    pub fn state(&self, label: &str) -> Arc<WindowState> {
        match label {
            MAIN => self.main.clone(),
            COMPANION => self.companion.clone(),
            _ => unreachable!("only configured local webviews may call native commands"),
        }
    }
}

pub struct DialogGuard(Arc<WindowState>);
impl Drop for DialogGuard {
    fn drop(&mut self) {
        self.0.dialogs.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct WindowState {
    visible: AtomicBool,
    ready: AtomicBool,
    navigation_ready: AtomicBool,
    start_hidden: bool,
    dialogs: AtomicUsize,
    pub overlay_open: AtomicBool,
    pending: Mutex<(bool, Vec<Navigate>)>,
    resize_generation: AtomicU64,
    presentation: Mutex<Presentation>,
    previous_focus: Mutex<Option<isize>>,
    bounds: Mutex<Option<(Rect, u64, Presentation)>>,
    constrained_size: Mutex<Option<(u32, u32)>>,
    state_saved: Mutex<Option<Instant>>,
    /// The companion is shown as the pill rather than the chat. A docked window is on screen but
    /// counts as hidden everywhere else (`visible` is false), so blur, voice and the renderer rest.
    docked: AtomicBool,
    /// Where the pill sits (physical outer position); the chat opens anchored to it.
    pill_position: Mutex<Option<(i32, i32)>>,
    /// The panel's logical size before it became the pill or the bar, so it returns to that size.
    chat_size: Mutex<Option<(f64, f64)>>,
    /// The bar height the frontend asked for while the conversation is empty; `None` asks for the
    /// chat. Only the panel presentation follows it.
    bar: Mutex<Option<f64>>,
    /// The window currently has the bar's geometry.
    in_bar: AtomicBool,
    /// The pill is hidden only because the main window is in front; it returns when another app
    /// takes the foreground. Cleared whenever the companion opens or the user hides the pill.
    pill_yielded: AtomicBool,
}

impl WindowState {
    pub fn new(start_hidden: bool, presentation: Presentation) -> Self {
        Self {
            visible: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            navigation_ready: AtomicBool::new(false),
            start_hidden,
            dialogs: AtomicUsize::new(0),
            overlay_open: AtomicBool::new(false),
            pending: Mutex::new((false, Vec::new())),
            resize_generation: AtomicU64::new(0),
            presentation: Mutex::new(presentation),
            previous_focus: Mutex::new(None),
            bounds: Mutex::new(None),
            constrained_size: Mutex::new(None),
            state_saved: Mutex::new(None),
            docked: AtomicBool::new(false),
            pill_position: Mutex::new(None),
            chat_size: Mutex::new(None),
            bar: Mutex::new(None),
            in_bar: AtomicBool::new(false),
            pill_yielded: AtomicBool::new(false),
        }
    }

    /// The bar height to show, if the empty companion should be a bar right now.
    fn bar_height(&self) -> Option<f64> {
        if self.presentation() != Presentation::Panel {
            return None;
        }
        *self.bar.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn is_docked(&self) -> bool {
        self.docked.load(Ordering::SeqCst)
    }

    pub fn presentation(&self) -> Presentation {
        *self.presentation.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn is_visible(&self) -> bool {
        self.visible.load(Ordering::SeqCst)
    }

    /// Count overlapping dialogs so a second dialog cannot prematurely release blur protection.
    pub fn native_dialog(self: &Arc<Self>) -> DialogGuard {
        self.dialogs.fetch_add(1, Ordering::SeqCst);
        DialogGuard(self.clone())
    }

    pub fn dialog_open(&self) -> bool {
        self.dialogs.load(Ordering::SeqCst) > 0
    }

    pub fn can_hide_on_blur(&self) -> bool {
        self.is_visible() && !self.dialog_open() && !self.overlay_open.load(Ordering::SeqCst)
    }

    fn request_show(&self, navigation: Option<Navigate>) -> (bool, Option<Navigate>) {
        let mut pending = self.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let display_ready = self.ready.load(Ordering::SeqCst);
        if !display_ready {
            pending.0 = true;
        }
        if display_ready && self.navigation_ready.load(Ordering::SeqCst) {
            (display_ready, navigation)
        } else {
            pending.1.extend(navigation);
            (display_ready, None)
        }
    }

    fn ready_action(&self) -> (bool, Vec<Navigate>) {
        let mut pending = self.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let first = self.mark_ready();
        let show = pending.0 || (first && !self.start_hidden);
        // Displaying a startup failure is safe; consuming its requested destination is not.
        let navigation =
            if self.navigation_ready.load(Ordering::SeqCst) { std::mem::take(&mut pending.1) } else { Vec::new() };
        pending.0 = false;
        (show, navigation)
    }

    fn navigation_ready_action(&self, ready: bool) -> Vec<Navigate> {
        let mut pending = self.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.navigation_ready.store(ready, Ordering::SeqCst);
        if ready && self.ready.load(Ordering::SeqCst) {
            std::mem::take(&mut pending.1)
        } else {
            Vec::new()
        }
    }

    pub fn start_hidden(&self) -> bool {
        self.start_hidden
    }

    /// Returns true the first time it is called.
    pub fn mark_ready(&self) -> bool {
        !self.ready.swap(true, Ordering::SeqCst)
    }

    fn begin_resize(&self, eligible: bool) -> Option<u64> {
        let generation = self.resize_generation.fetch_add(1, Ordering::SeqCst) + 1;
        eligible.then_some(generation)
    }

    async fn resize_settled(&self, generation: u64) -> bool {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        self.resize_generation.load(Ordering::SeqCst) == generation
            && self.presentation() == Presentation::Expanded
            && !self.is_docked()
    }
}

pub fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(COMPANION)
}

fn controller(app: &AppHandle) -> Option<Arc<WindowState>> {
    controller_for(app, COMPANION)
}

fn controller_for(app: &AppHandle, label: &str) -> Option<Arc<WindowState>> {
    app.try_state::<Arc<WindowController>>().map(|c| c.state(label))
}

pub fn ready(app: &AppHandle, label: &str) -> bool {
    let Some(ctl) = controller_for(app, label) else { return false };
    let (show, navigation) = ctl.ready_action();
    if show {
        show_for(app, label);
    } else if label == COMPANION && dot_enabled(app) && !ctl.is_visible() && !ctl.is_docked() {
        // Only the first readiness docks; a repeat (a retried startup) must not replace an open chat.
        hide_for(app, COMPANION);
    }
    for navigation in navigation {
        let _ = navigation.emit_to(app, label);
    }
    ctl.is_visible()
}

pub fn navigation_ready(app: &AppHandle, label: &str, ready: bool) {
    let Some(ctl) = controller_for(app, label) else { return };
    for navigation in ctl.navigation_ready_action(ready) {
        let _ = navigation.emit_to(app, label);
    }
}

fn set_visible(app: &AppHandle, label: &str, visible: bool, focus_composer: bool) {
    if let Some(runtime) = app.try_state::<crate::agent::runtime::AgentRuntime>() {
        runtime.voice_window_visibility(label, visible);
    }
    let Some(ctl) = controller_for(app, label) else { return };
    ctl.visible.store(visible, Ordering::SeqCst);
    let _ = VisibilityChanged { visible, focus_composer }.emit_to(app, label);
}

/// Reveal the window, bring it to the foreground and focus it.
pub fn show(app: &AppHandle) {
    show_for(app, COMPANION);
}

pub fn show_for(app: &AppHandle, label: &str) {
    let Some(ctl) = controller_for(app, label) else { return };
    if !ctl.request_show(None).0 {
        return;
    }
    let Some(w) = app.get_webview_window(label) else { return };
    if label == COMPANION {
        ctl.pill_yielded.store(false, Ordering::SeqCst);
    }
    if !w.is_focused().unwrap_or(false) {
        *ctl.previous_focus.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
            crate::platform::windows::foreground_window();
    }
    let _ = w.unminimize();
    // Opening from the pill anchors the chat to it; otherwise a reveal follows the cursor.
    let undocked = label == COMPANION && undock(app, &ctl, &w);
    place_on_screen(app, &w, label == COMPANION && !ctl.is_visible() && !undocked);
    if label == COMPANION && !undocked {
        apply_bar(&ctl, &w);
    }
    let shown = w.show().is_ok();
    focus(app, &w);
    set_visible(app, label, shown && w.is_visible().unwrap_or(false), true);
}

fn focus(app: &AppHandle, w: &WebviewWindow) {
    let _ = w.set_focus();
    if !w.is_focused().unwrap_or(false) {
        // Windows can refuse to hand over the foreground; flashing always-on-top is the
        // sanctioned way to raise the window without a custom native layer.
        let keep = w.label() == COMPANION && app.state::<Arc<SettingsStore>>().get().always_on_top;
        let _ = w.set_always_on_top(true);
        let _ = w.set_focus();
        let _ = w.set_always_on_top(keep);
    }
}

pub fn hide(app: &AppHandle) {
    hide_for(app, COMPANION);
}

/// Whether a hide may persist window state: the first hide and every hide at least
/// [`STATE_SAVE_INTERVAL`] after that window's last successful save.
fn state_save_due(elapsed: Option<Duration>) -> bool {
    elapsed.is_none_or(|since| since >= STATE_SAVE_INTERVAL)
}

pub fn hide_for(app: &AppHandle, label: &str) {
    let Some(ctl) = controller_for(app, label) else { return };
    let Some(w) = app.get_webview_window(label) else { return };
    let restore = w.is_focused().unwrap_or(false);
    let hidden = if label == COMPANION && dot_enabled(app) { dock(&ctl, &w) } else { w.hide().is_ok() };
    if hidden {
        set_visible(app, label, false, false);
        if label == COMPANION && ctl.is_docked() && main_in_front(app) {
            yield_pill(app, true);
        }
        if restore {
            if let Some(previous) = ctl.previous_focus.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()
            {
                crate::platform::windows::restore_foreground(previous);
            }
        }
    }
    // Saving holds the window-state plugin's cache while querying native windows. A worker
    // would wait on the UI thread, whose move and resize handlers also need that cache.
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let elapsed = ctl.state_saved.lock().unwrap_or_else(std::sync::PoisonError::into_inner).map(|at| at.elapsed());
        if state_save_due(elapsed) && handle.save_window_state(STATE_FLAGS).is_ok() {
            *ctl.state_saved.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
        }
    });
}

/// Global shortcut / tray behaviour: hidden Ã¢â€ â€™ reveal; visible and focused Ã¢â€ â€™ hide; visible but
/// behind other windows Ã¢â€ â€™ raise it instead of hiding it.
pub fn toggle(app: &AppHandle) {
    if controller(app).is_none() {
        return;
    }
    let Some(w) = window(app) else { return };
    let docked = controller(app).is_some_and(|ctl| ctl.is_docked());
    let showing = w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false) && !docked;
    if !showing {
        show(app);
    } else if w.is_focused().unwrap_or(false) {
        hide(app);
    } else {
        if let Some(ctl) = controller(app) {
            *ctl.previous_focus.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                crate::platform::windows::foreground_window();
        }
        focus(app, &w);
        set_visible(app, COMPANION, true, true);
    }
}

pub fn show_main(app: &AppHandle, navigation: Option<Navigate>) {
    let Some(ctl) = controller_for(app, MAIN) else { return };
    let (show, navigation) = ctl.request_show(navigation);
    if show {
        show_for(app, MAIN);
    }
    if let Some(navigation) = navigation {
        let _ = navigation.emit_to(app, MAIN);
    }
}

fn to_logical(w: &WebviewWindow) -> Option<(f64, f64)> {
    let scale = w.scale_factor().ok()?;
    let size = w.inner_size().ok()?.to_logical::<f64>(scale);
    Some((size.width, size.height))
}

/// Switch between the chat panel and the larger conversation window.
pub fn set_presentation(app: &AppHandle, mode: Presentation, expanded: (f64, f64)) {
    let Some(w) = window(app) else { return };
    let Some(ctl) = controller(app) else { return };
    *ctl.presentation.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = mode;
    if ctl.is_docked() {
        // The pill keeps its size; the chat opens in the new mode next time.
        let _ = PresentationChanged { mode }.emit_to(app, COMPANION);
        return;
    }
    *ctl.bounds.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    let _ = w.set_max_size(None::<LogicalSize<f64>>);
    let _ = w.unmaximize();
    // Both modes start from a full-size window; an empty panel then shrinks back to the bar.
    ctl.in_bar.store(false, Ordering::SeqCst);
    match mode {
        Presentation::Panel => {
            let _ = w.set_resizable(true);
            let _ = w.set_min_size(Some(LogicalSize::new(PANEL_MIN.0, PANEL_MIN.1)));
            let _ = w.set_size(LogicalSize::new(PANEL_SIZE.0, PANEL_SIZE.1));
        }
        Presentation::Expanded => {
            let _ = w.set_min_size(Some(LogicalSize::new(EXPANDED_MIN.0, EXPANDED_MIN.1)));
            let _ = w.set_resizable(true);
            let _ = w.set_size(LogicalSize::new(expanded.0.max(EXPANDED_MIN.0), expanded.1.max(EXPANDED_MIN.1)));
        }
    }
    place_on_screen(app, &w, false);
    apply_bar(&ctl, &w);
    let _ = PresentationChanged { mode }.emit_to(app, COMPANION);
}

/// Called on window resize events; remembers the expanded size once the user stops dragging.
pub fn remember_expanded_size(app: &AppHandle) {
    let Some(ctl) = controller(app) else { return };
    let eligible = window(app).is_some_and(|w| {
        if ctl.presentation() != Presentation::Expanded
            || ctl.is_docked()
            || w.is_maximized().unwrap_or(true)
            || w.is_minimized().unwrap_or(true)
        {
            return false;
        }
        if let Ok(size) = w.inner_size() {
            let mut constrained = ctl.constrained_size.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if *constrained == Some((size.width, size.height)) {
                return false;
            }
            *constrained = None;
            true
        } else {
            false
        }
    });
    let Some(generation) = ctl.begin_resize(eligible) else { return };
    let Some((width, height)) = window(app).and_then(|w| to_logical(&w)) else { return };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let ctl = app.state::<Arc<WindowController>>().state(COMPANION);
        if !ctl.resize_settled(generation).await {
            return;
        }
        let Some(w) = window(&app) else { return };
        if w.is_maximized().unwrap_or(true) || w.is_minimized().unwrap_or(true) {
            return;
        }
        if let Ok(size) = w.inner_size() {
            if *ctl.constrained_size.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
                == Some((size.width, size.height))
            {
                return;
            }
        } else {
            return;
        }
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
fn place_on_screen(app: &AppHandle, w: &WebviewWindow, follow_cursor: bool) {
    // Windows parks minimized windows at (-32000, -32000). Repositioning that icon triggers
    // more move events instead of correcting the restored window, starving the event loop.
    if w.is_minimized().unwrap_or(true) {
        return;
    }
    let maximized = w.is_maximized().unwrap_or(false);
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
    if let Some(ctl) = controller_for(app, w.label()).filter(|ctl| ctl.is_docked()) {
        // The pill only has to stay reachable: keep it inside its monitor and remember where it is.
        let area = current.unwrap_or(areas[0]);
        let (x, y) = clamp_into(area, pos.x, pos.y, win_w, win_h);
        if (x, y) != (pos.x, pos.y) {
            let _ = w.set_position(PhysicalPosition::new(x, y));
        }
        *ctl.pill_position.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((x, y));
        return;
    }
    let cursor =
        w.cursor_position().ok().and_then(|c| areas.iter().copied().find(|a| a.contains(c.x as i32, c.y as i32)));

    let target = match (current, cursor) {
        (None, c) => Some(c.unwrap_or(areas[0])),
        (Some(cur), Some(c)) if follow_cursor && c != cur => Some(c),
        _ => None,
    };

    let area = target.or(current).unwrap_or(areas[0]);
    let (win_w, win_h) = fit_size(area, win_w, win_h);
    // Physical work-area bounds handle small/high-DPI monitors even below the nominal logical minimum.
    let scale = w.scale_factor().unwrap_or(1.0);
    let minimum = if w.label() == MAIN {
        MAIN_MIN
    } else if controller_for(app, w.label()).is_some_and(|ctl| ctl.presentation() == Presentation::Expanded) {
        EXPANDED_MIN
    } else if controller_for(app, w.label()).is_some_and(|ctl| ctl.in_bar.load(Ordering::SeqCst)) {
        (PANEL_MIN.0, BAR_HEIGHT.0)
    } else {
        PANEL_MIN
    };
    if let Some(ctl) = controller_for(app, w.label()) {
        let next = (area, scale.to_bits(), ctl.presentation());
        let changed = {
            let mut bounds = ctl.bounds.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let changed = bounds.as_ref() != Some(&next);
            *bounds = Some(next);
            changed
        };
        if changed {
            let _ = w.set_min_size(Some(tauri::PhysicalSize::new(
                (minimum.0 * scale).min(area.w as f64) as u32,
                (minimum.1 * scale).min(area.h as f64) as u32,
            )));
            let _ = w.set_max_size(Some(tauri::PhysicalSize::new(area.w as u32, area.h as u32)));
        }
    }
    if !maximized && (win_w, win_h) != (size.width as i32, size.height as i32) {
        if let Some(ctl) = controller_for(app, w.label()) {
            *ctl.constrained_size.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                Some((win_w as u32, win_h as u32));
            ctl.resize_generation.fetch_add(1, Ordering::SeqCst);
        }
        let _ = w.set_size(tauri::PhysicalSize::new(win_w as u32, win_h as u32));
    }

    let new_pos = if let Some(area) = target {
        // Landed on a different (or no) monitor: centre horizontally, upper fifth vertically.
        Some(clamp_into(area, area.x + (area.w - win_w) / 2, area.y + area.h / 5, win_w, win_h))
    } else {
        current.map(|area| clamp_into(area, pos.x, pos.y, win_w, win_h))
    };
    if let Some((x, y)) = new_pos {
        if !maximized && (x, y) != (pos.x, pos.y) {
            let _ = w.set_position(PhysicalPosition::new(x, y));
        }
    }
}

pub fn reconcile_geometry(app: &AppHandle) {
    for label in [MAIN, COMPANION] {
        reconcile_geometry_for(app, label);
    }
}

pub fn reconcile_geometry_for(app: &AppHandle, label: &str) {
    if controller_for(app, label).is_none() {
        return;
    }
    // A hidden window is placed when it is revealed; resizing it now would also undo the pill's
    // size that the window-state plugin restored.
    if let Some(w) = app.get_webview_window(label).filter(|w| w.is_visible().unwrap_or(false)) {
        place_on_screen(app, &w, false);
    }
}

pub fn sync_visibility(app: &AppHandle, label: &str) {
    if let Some(w) = app.get_webview_window(label) {
        let docked = controller_for(app, label).is_some_and(|ctl| ctl.is_docked());
        set_visible(
            app,
            label,
            w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false) && !docked,
            false,
        );
    }
}

fn dot_enabled(app: &AppHandle) -> bool {
    app.try_state::<Arc<SettingsStore>>().is_some_and(|s| s.get().companion_dot)
}

fn pill_size(scale: f64) -> (i32, i32) {
    ((PILL_SIZE.0 * scale).round() as i32, (PILL_SIZE.1 * scale).round() as i32)
}

fn is_dock_size(size: tauri::PhysicalSize<u32>, scale: f64) -> bool {
    // Older versions persisted a square. Never adopt those dimensions as the chat size.
    let old = (44.0 * scale).round() as i32;
    [pill_size(scale), (old, old)]
        .into_iter()
        .any(|(w, h)| (size.width as i32 - w).abs() <= 2 && (size.height as i32 - h).abs() <= 2)
}

fn main_in_front(app: &AppHandle) -> bool {
    app.get_webview_window(MAIN).is_some_and(|w| w.is_focused().unwrap_or(false))
}

/// The pill floats above other apps, but the main window already offers everything it does, so
/// it steps aside while the main window is in front and returns, without taking focus, when
/// another app comes forward. Only the pill yields: an open companion chat stays where it is.
pub fn yield_pill(app: &AppHandle, main_active: bool) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let (Some(ctl), Some(w)) = (controller(&handle), window(&handle)) else { return };
        let Some(hwnd) = w.hwnd().ok().map(|h| h.0 as isize) else { return };
        if main_active {
            // Hidden natively so the window keeps its shown state: `show()` still reveals it
            // and the next `hide()` is not skipped.
            if ctl.is_docked() && w.is_visible().unwrap_or(false) {
                crate::platform::windows::show_without_activating(hwnd, false);
                ctl.pill_yielded.store(true, Ordering::SeqCst);
            }
        } else if ctl.pill_yielded.swap(false, Ordering::SeqCst) && ctl.is_docked() && dot_enabled(&handle) {
            crate::platform::windows::show_without_activating(hwnd, true);
        }
    });
}

/// Keep the dock state so the shortcut still restores the chat at this position.
pub fn hide_pill(app: &AppHandle) {
    // Check and hide together on the UI thread: a shortcut that expands the chat in between must
    // not have that chat hidden by this earlier, pill-only request.
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(ctl) = controller(&handle) {
            ctl.pill_yielded.store(false, Ordering::SeqCst);
        }
        if let Some(w) = window(&handle).filter(|_| controller(&handle).is_some_and(|ctl| ctl.is_docked())) {
            let _ = w.hide();
        }
    });
}

/// Shrink the companion to the pill and keep it on screen. Returns whether the pill is showing.
fn dock(ctl: &WindowState, w: &WebviewWindow) -> bool {
    let scale = w.scale_factor().unwrap_or(1.0);
    let (pw, ph) = pill_size(scale);
    // The window-state plugin restores the client size. Windows can add a resize frame to the
    // restored pill, so the outer dimensions cannot identify it before we remove the frame.
    let dock_sized = w.inner_size().is_ok_and(|size| is_dock_size(size, scale));
    if !ctl.docked.swap(true, Ordering::SeqCst)
        && !dock_sized
        && ctl.presentation() == Presentation::Panel
        && !ctl.in_bar.load(Ordering::SeqCst)
        && !w.is_maximized().unwrap_or(false)
    {
        *ctl.chat_size.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = to_logical(w);
    }
    ctl.in_bar.store(false, Ordering::SeqCst);
    let _ = w.unmaximize();
    let _ = w.unminimize();
    *ctl.bounds.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    let _ = w.set_min_size(None::<LogicalSize<f64>>);
    let _ = w.set_max_size(None::<LogicalSize<f64>>);
    let _ = w.set_resizable(false);
    let _ = w.set_shadow(false);
    let _ = w.set_skip_taskbar(true);
    // A pill behind other windows would be no use.
    let _ = w.set_always_on_top(true);
    let remembered = *ctl.pill_position.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // A restart restores the persisted geometry: a pill-sized window is already where the pill was.
    let restored = w
        .inner_size()
        .ok()
        .filter(|size| is_dock_size(*size, scale))
        .and_then(|_| w.outer_position().ok())
        .map(|p| (p.x, p.y));
    // A legacy square dock may sit on another monitor than the pill's centre would suggest, so
    // pick the monitor from the restored rectangle before applying the pill dimensions.
    let restored_area = w
        .inner_size()
        .ok()
        .filter(|size| is_dock_size(*size, scale))
        .zip(restored)
        .map(|(size, (x, y))| (x + size.width as i32 / 2, y + size.height as i32 / 2));
    let _ = w.set_size(tauri::PhysicalSize::new(pw as u32, ph as u32));
    let areas = work_areas(w);
    let position = remembered.or(restored).or_else(|| {
        let area = w
            .outer_position()
            .ok()
            .and_then(|p| areas.iter().copied().find(|a| a.contains(p.x, p.y)))
            .or_else(|| areas.first().copied())?;
        Some(default_pill(area, (pw, ph), (DOT_INSET * scale).round() as i32))
    });
    if let Some((x, y)) = position {
        let (cx, cy) = restored_area.filter(|_| remembered.is_none()).unwrap_or((x + pw / 2, y + ph / 2));
        let area = areas.iter().copied().find(|a| a.contains(cx, cy)).or(areas.first().copied());
        let (x, y) = area.map_or((x, y), |a| clamp_into(a, x, y, pw, ph));
        let _ = w.set_position(PhysicalPosition::new(x, y));
        *ctl.pill_position.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((x, y));
    }
    w.show().is_ok()
}

/// Grow the pill back into the chat, anchored to the corner nearest the pill.
fn undock(app: &AppHandle, ctl: &WindowState, w: &WebviewWindow) -> bool {
    let scale = w.scale_factor().unwrap_or(1.0);
    let (pw, ph) = pill_size(scale);
    // A restart can restore a pill-sized window before this process has recorded its dock state.
    let docked = ctl.docked.swap(false, Ordering::SeqCst);
    if !docked && !w.inner_size().is_ok_and(|size| is_dock_size(size, scale)) {
        return false;
    }
    let settings = app.state::<Arc<SettingsStore>>().get();
    let bar = ctl.bar_height();
    ctl.in_bar.store(bar.is_some(), Ordering::SeqCst);
    let (width, height) = match ctl.presentation() {
        Presentation::Panel => {
            let chat = ctl.chat_size.lock().unwrap_or_else(std::sync::PoisonError::into_inner).unwrap_or(PANEL_SIZE);
            // An empty conversation opens as the bar; the chat keeps its size for later.
            bar.map_or(chat, |h| (chat.0, h))
        }
        Presentation::Expanded => {
            (settings.expanded_width.max(EXPANDED_MIN.0), settings.expanded_height.max(EXPANDED_MIN.1))
        }
    };
    let size = ((width * scale).round() as i32, (height * scale).round() as i32);
    let dot = w.outer_position().ok().map(|p| (p.x, p.y));
    // A legacy square dock is centred differently from the pill: select its monitor from the
    // window's actual rectangle. A current pill-sized window uses the same centre either way.
    let (cw0, ch0) = w.inner_size().map_or((pw, ph), |s| (s.width as i32, s.height as i32));
    let areas = work_areas(w);
    if let Some((x, y)) = dot {
        *ctl.pill_position.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((x, y));
        if let Some(area) =
            areas.iter().copied().find(|a| a.contains(x + cw0 / 2, y + ch0 / 2)).or(areas.first().copied())
        {
            let (cw, ch) = fit_size(area, size.0, size.1);
            let (ax, ay) = anchor_chat(area, Rect { x, y, w: pw, h: ph }, cw, ch);
            // Move first, then grow: a frame of the pill in the new place beats a frame of the chat
            // in the wrong one.
            let _ = w.set_position(PhysicalPosition::new(ax, ay));
        }
    }
    let _ = w.set_skip_taskbar(false);
    let _ = w.set_shadow(true);
    let _ = w.set_resizable(bar.is_none());
    let _ = w.set_always_on_top(settings.always_on_top);
    let _ = w.set_size(LogicalSize::new(width, height));
    *ctl.bounds.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    true
}

/// The frontend's request for the empty-conversation bar (`Some(height)`) or the chat (`None`).
/// A docked or hidden companion only remembers it and applies it when it next opens.
pub fn fit_bar(app: &AppHandle, height: Option<f64>) {
    let (Some(ctl), Some(w)) = (controller(app), window(app)) else { return };
    let height = height.filter(|h| h.is_finite()).map(|h| h.clamp(BAR_HEIGHT.0, BAR_HEIGHT.1));
    *ctl.bar.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = height;
    if ctl.is_docked() || !w.is_visible().unwrap_or(false) {
        return;
    }
    apply_bar(&ctl, &w);
}

/// Give the visible companion the geometry the frontend asked for: the bar keeps the chat's width
/// and the edge facing away from the middle of the screen, so it shrinks toward where it opened.
fn apply_bar(ctl: &WindowState, w: &WebviewWindow) {
    if ctl.is_docked() || w.is_maximized().unwrap_or(true) || w.is_minimized().unwrap_or(true) {
        return;
    }
    let Some((width, height)) = to_logical(w) else { return };
    let bar = ctl.bar_height();
    let (target_w, target_h) = match bar {
        Some(h) => {
            if !ctl.in_bar.swap(true, Ordering::SeqCst) {
                *ctl.chat_size.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((width, height));
            }
            (width, h)
        }
        None => {
            if !ctl.in_bar.swap(false, Ordering::SeqCst) {
                return;
            }
            let chat = ctl.chat_size.lock().unwrap_or_else(std::sync::PoisonError::into_inner).unwrap_or(PANEL_SIZE);
            (width, chat.1)
        }
    };
    *ctl.bounds.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    let _ = w.set_max_size(None::<LogicalSize<f64>>);
    if bar.is_some() {
        let _ = w.set_min_size(None::<LogicalSize<f64>>);
        let _ = w.set_resizable(false);
    } else {
        let _ = w.set_min_size(Some(LogicalSize::new(PANEL_MIN.0, PANEL_MIN.1)));
        let _ = w.set_resizable(true);
    }
    if (target_w - width).abs() < 0.5 && (target_h - height).abs() < 0.5 {
        return;
    }
    let scale = w.scale_factor().unwrap_or(1.0);
    let (Ok(pos), Ok(size)) = (w.outer_position(), w.outer_size()) else { return };
    let current = Rect { x: pos.x, y: pos.y, w: size.width as i32, h: size.height as i32 };
    let next = ((target_w * scale).round() as i32, (target_h * scale).round() as i32);
    let areas = work_areas(w);
    let area = areas
        .iter()
        .copied()
        .find(|a| a.contains(current.x + current.w / 2, current.y + current.h / 2))
        .or(areas.first().copied());
    let (x, y) = area.map_or((current.x, current.y), |area| resize_in_place(area, current, next.0, next.1));
    let grow = next.1 > current.h;
    // Growing moves first so the larger window never hangs off the screen; shrinking resizes first.
    if grow {
        let _ = w.set_position(PhysicalPosition::new(x, y));
    }
    let _ = w.set_size(LogicalSize::new(target_w, target_h));
    if !grow {
        let _ = w.set_position(PhysicalPosition::new(x, y));
    }
}

/// Where a window of `w`x`h` goes when `current` changes size: it keeps the vertical edge that
/// faces away from the middle of the work area (the bottom in the lower half), then is clamped.
fn resize_in_place(area: Rect, current: Rect, w: i32, h: i32) -> (i32, i32) {
    let bottom = current.y + current.h / 2 > area.y + area.h / 2;
    let y = if bottom { current.y + current.h - h } else { current.y };
    clamp_into(area, current.x, y, w, h)
}

/// Turning the pill on docks a hidden companion; turning it off hides a docked one.
pub fn apply_dot_setting(app: &AppHandle, enabled: bool) {
    let (Some(ctl), Some(w)) = (controller(app), window(app)) else { return };
    if !ctl.ready.load(Ordering::SeqCst) {
        return;
    }
    if enabled {
        if !ctl.is_visible() {
            hide_for(app, COMPANION);
        }
    } else if ctl.is_docked() {
        ctl.pill_yielded.store(false, Ordering::SeqCst);
        let _ = w.hide();
        let _ = undock(app, &ctl, &w);
        set_visible(app, COMPANION, false, false);
    }
}

/// The first pill sits in the work area's lower right corner, just above the taskbar.
fn default_pill(area: Rect, (pw, ph): (i32, i32), inset: i32) -> (i32, i32) {
    clamp_into(area, area.x + area.w - pw - inset, area.y + area.h - ph - inset, pw, ph)
}

/// Place a chat of `w`x`h` so it grows out of the pill: it shares the pill's corner that faces the
/// middle of the screen, then is clamped inside the work area.
fn anchor_chat(area: Rect, dot: Rect, w: i32, h: i32) -> (i32, i32) {
    let right = dot.x + dot.w / 2 > area.x + area.w / 2;
    let bottom = dot.y + dot.h / 2 > area.y + area.h / 2;
    let x = if right { dot.x + dot.w - w } else { dot.x };
    let y = if bottom { dot.y + dot.h - h } else { dot.y };
    clamp_into(area, x, y, w, h)
}

/// Ignore old panel geometry; migrate a valid legacy expanded size exactly once.
pub fn legacy_main_size(settings: &crate::settings::AppSettings) -> (f64, f64) {
    let (w, h) = (settings.expanded_width, settings.expanded_height);
    if w.is_finite() && h.is_finite() && (MAIN_MIN.0..=4000.0).contains(&w) && (MAIN_MIN.1..=4000.0).contains(&h) {
        (w, h)
    } else {
        MAIN_SIZE
    }
}

fn fit_size(area: Rect, width: i32, height: i32) -> (i32, i32) {
    (width.clamp(1, area.w.max(1)), height.clamp(1, area.h.max(1)))
}

/// Move a window rectangle so it lies inside `area` (or pinned to its top-left if it is larger).
fn clamp_into(area: Rect, x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    (x.clamp(area.x, (area.x + area.w - w).max(area.x)), y.clamp(area.y, (area.y + area.h - h).max(area.y)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displaying_a_startup_failure_retains_requested_navigation_for_retry() {
        let main = WindowController::new(true, Presentation::Panel).state(MAIN);
        main.request_show(Some(Navigate::Settings { section: SettingsSection::Providers }));
        let (show, destinations) = main.ready_action();
        assert!(show, "the requested window may display its startup failure");
        assert!(destinations.is_empty(), "a failure screen has no navigation listener");
        assert_eq!(main.pending.lock().unwrap().1.len(), 1, "retry must retain the destination");
        let (show, immediate) = main.request_show(Some(Navigate::Conversation { id: "retry-thread".into() }));
        assert!(show, "an already displayed error screen can still be raised");
        assert_eq!(immediate, None, "requests during failure remain queued too");
        assert!(main.ready_action().1.is_empty(), "another displayed frame must not consume navigation");
        assert_eq!(
            main.navigation_ready_action(true),
            vec![
                Navigate::Settings { section: SettingsSection::Providers },
                Navigate::Conversation { id: "retry-thread".into() },
            ]
        );
        assert!(main.navigation_ready_action(true).is_empty(), "retry delivers each destination once");
        main.navigation_ready_action(false);
        assert_eq!(main.request_show(Some(Navigate::NewConversation)), (true, None));
        assert!(main.ready_action().1.is_empty(), "a detached listener must stop delivery again");
        assert_eq!(main.navigation_ready_action(true), vec![Navigate::NewConversation]);
    }

    #[test]
    fn autostart_activation_waits_for_its_own_frontend_and_keeps_all_navigation() {
        let ctl = WindowController::new(true, Presentation::Panel);
        let main = ctl.state(MAIN);
        let companion = ctl.state(COMPANION);
        assert!(!main.request_show(Some(Navigate::Conversation { id: "one".into() })).0);
        assert!(!main.request_show(Some(Navigate::Settings { section: SettingsSection::Providers })).0);
        assert!(!companion.ready_action().0, "companion ready cannot reveal main or itself");
        assert!(!main.ready.load(Ordering::SeqCst));
        assert!(
            main.navigation_ready_action(true).is_empty(),
            "listeners alone do not reveal or navigate before display readiness"
        );
        let (show, queued) = main.ready_action();
        assert!(show, "an explicit activation overrides background startup");
        assert_eq!(
            serde_json::to_value(queued).unwrap(),
            serde_json::json!([
                {"target":"conversation", "id":"one"}, {"target":"settings", "section":"providers"}
            ])
        );
        assert!(!main.ready_action().0, "a duplicate ready does not summon a hidden window");
    }

    #[test]
    fn ordinary_startup_reveals_main_only_and_dialogs_are_independent() {
        let ctl = WindowController::new(false, Presentation::Panel);
        let main = ctl.state(MAIN);
        let companion = ctl.state(COMPANION);
        assert!(main.ready_action().0);
        assert!(!companion.ready_action().0);
        let dialog = companion.native_dialog();
        let nested = companion.native_dialog();
        assert!(companion.dialog_open());
        assert!(!main.dialog_open());
        drop(dialog);
        assert!(companion.dialog_open());
        drop(nested);
        assert!(!companion.dialog_open());
    }

    #[test]
    fn blur_waits_for_overlays_and_native_dialogs_in_the_same_window() {
        let ctl = WindowController::new(false, Presentation::Panel);
        let companion = ctl.state(COMPANION);
        companion.visible.store(true, Ordering::SeqCst);
        assert!(companion.can_hide_on_blur());
        companion.overlay_open.store(true, Ordering::SeqCst);
        assert!(!companion.can_hide_on_blur());
        companion.overlay_open.store(false, Ordering::SeqCst);
        let dialog = companion.native_dialog();
        assert!(!companion.can_hide_on_blur());
        drop(dialog);
        assert!(companion.can_hide_on_blur());
    }

    #[test]
    fn main_migrates_valid_expanded_geometry_but_never_legacy_panel_dimensions() {
        let mut settings = crate::settings::AppSettings::default();
        assert_eq!(legacy_main_size(&settings), MAIN_SIZE);
        settings.expanded_width = 900.0;
        settings.expanded_height = 800.0;
        assert_eq!(legacy_main_size(&settings), (900.0, 800.0));
        for invalid in [f64::NAN, f64::INFINITY, 420.0, 4001.0] {
            settings.expanded_width = invalid;
            assert_eq!(legacy_main_size(&settings), MAIN_SIZE);
        }
    }

    #[test]
    fn navigation_preserves_the_destination_conversation_and_settings_section() {
        let conversation: Navigate =
            serde_json::from_value(serde_json::json!({"target":"conversation","id":"thread-7"})).unwrap();
        assert_eq!(
            serde_json::to_value(conversation).unwrap(),
            serde_json::json!({"target":"conversation","id":"thread-7"})
        );
        let settings: Navigate =
            serde_json::from_value(serde_json::json!({"target":"settings","section":"providers"})).unwrap();
        assert_eq!(
            serde_json::to_value(settings).unwrap(),
            serde_json::json!({"target":"settings","section":"providers"})
        );
    }

    #[test]
    fn two_persistent_windows_start_hidden_with_independent_desktop_sizes() {
        let config: serde_json::Value = serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        let windows = config["app"]["windows"].as_array().unwrap();
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0]["label"], "main");
        assert_eq!(windows[0]["width"], 1180);
        assert_eq!(windows[0]["minWidth"], 760);
        assert_eq!(windows[1]["label"], "companion");
        assert!(windows.iter().all(|w| w["visible"] == false));
    }

    #[tokio::test(start_paused = true)]
    async fn resize_then_maximize_before_debounce_does_not_save_the_pending_dimensions() {
        let ctl = Arc::new(WindowState::new(false, Presentation::Expanded));
        let pending = ctl.begin_resize(true).unwrap();
        let waiting = ctl.clone();
        let save = tokio::spawn(async move { waiting.resize_settled(pending).await });
        tokio::task::yield_now().await;
        tokio::time::advance(std::time::Duration::from_millis(200)).await;
        // The maximize/minimize resize event invalidates pending work before its early return.
        assert_eq!(ctl.begin_resize(false), None);
        tokio::time::advance(std::time::Duration::from_millis(200)).await;
        assert!(!save.await.unwrap());
        let valid = ctl.begin_resize(true).unwrap();
        assert!(ctl.resize_settled(valid).await, "ordinary expanded resizing still saves");
    }

    #[test]
    fn direct_panel_is_420_by_600_logical_pixels() {
        assert_eq!(PANEL_SIZE, (420.0, 600.0));
    }

    #[test]
    fn small_high_dpi_work_area_limits_size_and_negative_monitor_position() {
        let area = Rect { x: -800, y: -600, w: 800, h: 560 };
        // 420x600 at 200% cannot fit; physical bounds remain authoritative.
        assert_eq!(fit_size(area, 840, 1200), (800, 560));
        assert_eq!(clamp_into(area, 0, 0, 800, 560), (-800, -600));
        assert_eq!(fit_size(area, 620, 500), (620, 500));
    }

    #[test]
    fn recognizes_both_pill_and_legacy_dock_without_matching_the_composer() {
        let size = tauri::PhysicalSize::new;
        assert!(is_dock_size(size(180, 60), 1.25));
        assert!(is_dock_size(size(66, 66), 1.5));
        assert!(!is_dock_size(size(420, 48), 1.0));
        let area = Rect { x: -1280, y: 200, w: 1280, h: 984 };
        let pill = Rect { x: -164, y: 1116, w: 144, h: 48 };
        assert_eq!(anchor_chat(area, pill, 420, 600), (-440, 564));
    }

    #[test]
    fn the_first_pill_sits_in_the_lower_right_corner_of_the_work_area() {
        let area = Rect { x: 0, y: 0, w: 1920, h: 1032 };
        assert_eq!(default_pill(area, pill_size(1.0), 20), (1756, 964));
        let left = Rect { x: -1280, y: 200, w: 1280, h: 984 };
        assert_eq!(default_pill(left, pill_size(1.5), 30), (-246, 1082));
    }

    #[test]
    fn the_chat_grows_out_of_the_dot_toward_the_middle_of_the_screen() {
        let area = Rect { x: 0, y: 0, w: 1920, h: 1040 };
        let dot = |x, y| Rect { x, y, w: 44, h: 44 };
        // Lower right: the chat shares the pill's lower right corner.
        assert_eq!(anchor_chat(area, dot(1856, 976), 420, 600), (1856 + 44 - 420, 976 + 44 - 600));
        // Upper left: it shares the top left corner.
        assert_eq!(anchor_chat(area, dot(20, 20), 420, 600), (20, 20));
        // Lower left near the edge: it grows up and right.
        assert_eq!(anchor_chat(area, dot(0, 1000), 420, 600), (0, 1000 + 44 - 600 - 4));
        // A chat taller than the room above the pill is clamped inside the work area.
        let short = Rect { x: 0, y: 0, w: 1280, h: 500 };
        assert_eq!(anchor_chat(short, dot(1200, 420), 420, 600), (1200 + 44 - 420, 0));
    }

    #[test]
    fn the_bar_keeps_the_edge_that_faces_away_from_the_middle() {
        let area = Rect { x: 0, y: 0, w: 1920, h: 1040 };
        // A chat in the lower right shrinks down to its bottom edge...
        let low = Rect { x: 1480, y: 420, w: 420, h: 600 };
        assert_eq!(resize_in_place(area, low, 420, 60), (1480, 960));
        // ...and grows back up from it.
        let bar = Rect { x: 1480, y: 960, w: 420, h: 60 };
        assert_eq!(resize_in_place(area, bar, 420, 600), (1480, 420));
        // In the upper half it keeps its top edge, clamped into the work area.
        let high = Rect { x: 20, y: 20, w: 420, h: 60 };
        assert_eq!(resize_in_place(area, high, 420, 1200), (20, 0));
    }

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
        let c = Arc::new(WindowState::new(true, Presentation::Panel));
        assert!(!c.is_visible());
        assert!(c.start_hidden());
        assert!(c.mark_ready());
        assert!(!c.mark_ready(), "ready is reported once");
        let _dialog = c.native_dialog();
        assert!(c.dialog_open());
        assert_eq!(c.presentation(), Presentation::Panel);
    }

    #[test]
    fn persisted_state_keeps_maximized_without_visibility_or_fullscreen() {
        assert!(
            STATE_FLAGS.contains(StateFlags::POSITION | StateFlags::SIZE | StateFlags::MAXIMIZED),
            "a maximized main window must survive a restart"
        );
        assert!(
            !STATE_FLAGS.intersects(StateFlags::VISIBLE | StateFlags::FULLSCREEN | StateFlags::DECORATIONS),
            "startup visibility, fullscreen and decorations stay unmanaged"
        );
    }

    #[test]
    fn hidden_state_saves_pass_only_after_the_interval() {
        assert!(state_save_due(None), "the first hide of a session saves");
        assert!(!state_save_due(Some(Duration::from_secs(5))));
        assert!(state_save_due(Some(Duration::from_secs(10))), "the gate reopens at the interval");
        assert!(state_save_due(Some(Duration::from_secs(90))));
    }
}
