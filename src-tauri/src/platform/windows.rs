//! Windows-specific helpers.

#[cfg(windows)]
pub fn foreground_window() -> Option<isize> {
    // SAFETY: querying the foreground handle has no pointer arguments.
    let handle = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    (!handle.0.is_null()).then_some(handle.0 as isize)
}

#[cfg(windows)]
pub fn restore_foreground(handle: isize) {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{IsWindow, SetForegroundWindow},
    };
    let handle = HWND(handle as *mut _);
    // SAFETY: the stored opaque handle is checked before use; Windows may refuse foreground transfer.
    unsafe {
        if IsWindow(Some(handle)).as_bool() {
            let _ = SetForegroundWindow(handle);
        }
    }
}

/// Show or hide a window without activating it, so a reveal never takes the keyboard focus from
/// the app the user is working in.
#[cfg(windows)]
pub fn show_without_activating(handle: isize, shown: bool) {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{IsWindow, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE},
    };
    let handle = HWND(handle as *mut _);
    // SAFETY: the opaque handle comes from a live Tauri window and is checked before use.
    unsafe {
        if IsWindow(Some(handle)).as_bool() {
            let _ = ShowWindow(handle, if shown { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
}

#[cfg(not(windows))]
pub fn show_without_activating(_handle: isize, _shown: bool) {}

#[cfg(not(windows))]
pub fn foreground_window() -> Option<isize> {
    None
}
#[cfg(not(windows))]
pub fn restore_foreground(_handle: isize) {}

/// True when the user is in an exclusive-fullscreen application (a game, a presentation) or has
/// Do Not Disturb-style busy state active. Background notifications are suppressed then so the
/// companion never interrupts a game or a presentation.
#[cfg(windows)]
pub fn user_is_busy() -> bool {
    use ::windows::Win32::UI::Shell::{
        SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
    };
    // SAFETY: SHQueryUserNotificationState takes no arguments and returns a plain enum value.
    match unsafe { SHQueryUserNotificationState() } {
        Ok(state) => state == QUNS_BUSY || state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_PRESENTATION_MODE,
        Err(_) => false,
    }
}

#[cfg(not(windows))]
pub fn user_is_busy() -> bool {
    false
}

/// Keep the system and display awake while a voice session records or reads aloud.
/// `SetThreadExecutionState` is thread-local state, so the request and its release are serialized
/// through one dedicated thread instead of whatever async worker happens to call this.
#[cfg(windows)]
pub fn set_power_request(active: bool) {
    use std::sync::mpsc;
    use std::sync::OnceLock;
    use windows::Win32::System::Power::{
        SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
    };

    static POWER_THREAD: OnceLock<mpsc::Sender<bool>> = OnceLock::new();
    let sender = POWER_THREAD.get_or_init(|| {
        let (sender, receiver) = mpsc::channel::<bool>();
        // If the thread cannot start, the dropped receiver turns every later request into a
        // silent no-op instead of failing the voice session that asked for it.
        let _ = std::thread::Builder::new().name("voice-power-request".into()).spawn(move || {
            while let Ok(active) = receiver.recv() {
                let flags =
                    if active { ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED } else { ES_CONTINUOUS };
                // SAFETY: SetThreadExecutionState takes plain state flags and returns the
                // previous state, which this owned thread does not need.
                let _ = unsafe { SetThreadExecutionState(flags) };
            }
        });
        sender
    });
    let _ = sender.send(active);
}

#[cfg(not(windows))]
pub fn set_power_request(_active: bool) {}

/// A narrow URL-only system browser launch; callers validate the scheme first.
#[cfg(windows)]
pub fn open_browser(url: &str) -> crate::error::AppResult<()> {
    use windows::{
        core::{w, PCWSTR},
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    };
    let url: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
    // SAFETY: the URL buffer is NUL terminated and live for the synchronous call.
    let result = unsafe { ShellExecuteW(None, w!("open"), PCWSTR(url.as_ptr()), None, None, SW_SHOWNORMAL) };
    if result.0 as isize <= 32 {
        return Err(crate::error::AppError::Internal("Could not open the system browser.".into()));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn open_browser(_url: &str) -> crate::error::AppResult<()> {
    Err(crate::error::AppError::Internal("System browser launch is supported on Windows.".into()))
}
