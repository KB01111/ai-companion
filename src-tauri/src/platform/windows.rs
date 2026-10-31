//! Windows-specific helpers.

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
