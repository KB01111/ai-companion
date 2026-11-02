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
