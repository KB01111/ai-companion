//! Windows broadcasts cover a visible panel after resume or monitor/work-area changes, and
//! answer the session-end queries that shutdown, restart and sign-out send.
#[cfg(windows)]
mod native {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tauri::AppHandle;
    use windows::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMECRITICAL, PBT_APMRESUMESUSPEND, WM_DISPLAYCHANGE, WM_ENDSESSION,
                WM_NCDESTROY, WM_POWERBROADCAST, WM_QUERYENDSESSION, WM_SETTINGCHANGE,
            },
        },
    };

    const SUBCLASS_ID: usize = 0x41494341;

    fn geometry_notification(message: u32, parameter: usize) -> bool {
        matches!(message, WM_DISPLAYCHANGE | WM_SETTINGCHANGE)
            || (message == WM_POWERBROADCAST
                && matches!(parameter as u32, PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMECRITICAL | PBT_APMRESUMESUSPEND))
    }

    /// What a session-end message asks of the app. `Ending(false)` reports that another
    /// application vetoed the shutdown that was queried before.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum SessionEnd {
        Query,
        Ending(bool),
    }

    fn session_end(message: u32, wparam: usize) -> Option<SessionEnd> {
        match message {
            WM_QUERYENDSESSION => Some(SessionEnd::Query),
            WM_ENDSESSION => Some(SessionEnd::Ending(wparam != 0)),
            _ => None,
        }
    }

    /// Only a confirmed session end (`WM_ENDSESSION(TRUE)`) triggers cleanup. The query is just a
    /// question: another app can veto it, and then `WM_ENDSESSION(FALSE)` follows, so cancelling
    /// runs on the query would tear the app down for a shutdown that never happens.
    fn should_dispatch_cleanup(end: SessionEnd) -> bool {
        matches!(end, SessionEnd::Ending(true))
    }

    /// One cleanup per session end.
    static EXIT_DISPATCHED: AtomicBool = AtomicBool::new(false);

    // SAFETY: registered as a Win32 window subclass procedure; `data` is the leaked `Box<AppHandle>` freed on `WM_NCDESTROY`.
    unsafe extern "system" fn on_message(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        id: usize,
        data: usize,
    ) -> LRESULT {
        if message == WM_NCDESTROY {
            // SAFETY: installation owns exactly one Box, released when this subclass is removed.
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(on_message), id);
                drop(Box::from_raw(data as *mut AppHandle));
            }
        } else if geometry_notification(message, wparam.0) {
            // SAFETY: reference data stays alive until WM_NCDESTROY on this same window thread.
            let app = unsafe { &*(data as *const AppHandle) };
            let app = app.clone();
            // Wry executes main-thread dispatch inline; enqueue from a worker to avoid reentry.
            tauri::async_runtime::spawn(async move {
                let geometry = app.clone();
                let theme = app.clone();
                let _ = app.run_on_main_thread(move || {
                    super::super::companion::reconcile_geometry(&geometry);
                    // WM_SETTINGCHANGE also announces taskbar theme changes; the swap is a
                    // no-op unless the light/dark tray variant actually changed.
                    crate::windows::theme::on_settings_change(&theme);
                });
            });
        } else if let Some(end) = session_end(message, wparam.0) {
            let query = matches!(end, SessionEnd::Query);
            if should_dispatch_cleanup(end) && !EXIT_DISPATCHED.swap(true, Ordering::SeqCst) {
                // SAFETY: reference data stays alive until WM_NCDESTROY on this same window thread.
                let app = unsafe { &*(data as *const AppHandle) }.clone();
                // Same enqueue shape as the geometry dispatch: the message pump never waits
                // on cleanup, so Windows is not kept from ending the session.
                tauri::async_runtime::spawn(async move { crate::session_end(&app) });
            }
            if query {
                // SAFETY: let the rest of the window chain observe the query, then answer it
                // ourselves: the app never vetoes a shutdown or sign-out.
                unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
                return LRESULT(1);
            }
        }
        // SAFETY: preserve the existing Tauri/WebView2 message chain for every message.
        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }

    pub fn install(app: &AppHandle) -> Result<(), String> {
        let window = super::super::companion::window(app).ok_or("Main window is missing")?;
        let hwnd = HWND(window.hwnd().map_err(|e| e.to_string())?.0);
        let data = Box::into_raw(Box::new(app.clone()));
        // SAFETY: setup runs on the native window's UI thread; the Box lives until destruction.
        if !unsafe { SetWindowSubclass(hwnd, Some(on_message), SUBCLASS_ID, data as usize) }.as_bool() {
            // SAFETY: installation failed, so the callback cannot own the allocation.
            unsafe {
                drop(Box::from_raw(data));
            }
            return Err("Could not register native display/resume notifications".into());
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn resume_display_and_work_area_broadcasts_reconcile_without_showing() {
            assert!(geometry_notification(WM_DISPLAYCHANGE, 0));
            assert!(geometry_notification(WM_SETTINGCHANGE, 0));
            assert!(geometry_notification(WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as usize));
            assert!(geometry_notification(WM_POWERBROADCAST, PBT_APMRESUMESUSPEND as usize));
            assert!(!geometry_notification(WM_POWERBROADCAST, 4)); // suspend does not reveal the panel
            assert!(!geometry_notification(0, 0));
        }
        #[test]
        fn only_a_confirmed_session_end_dispatches_cleanup() {
            assert!(!should_dispatch_cleanup(SessionEnd::Query), "a query can still be vetoed");
            assert!(!should_dispatch_cleanup(SessionEnd::Ending(false)), "a cancelled shutdown is not an order");
            assert!(should_dispatch_cleanup(SessionEnd::Ending(true)));
        }
        #[test]
        fn session_end_messages_are_classified_with_their_wparam() {
            assert_eq!(session_end(WM_QUERYENDSESSION, 0), Some(SessionEnd::Query));
            assert_eq!(session_end(WM_ENDSESSION, 1), Some(SessionEnd::Ending(true)));
            assert_eq!(session_end(WM_ENDSESSION, 0), Some(SessionEnd::Ending(false)));
            assert_eq!(
                session_end(WM_QUERYENDSESSION, 7),
                Some(SessionEnd::Query),
                "the query wparam is flags, not a verdict"
            );
            assert_eq!(session_end(WM_DISPLAYCHANGE, 1), None);
            assert_eq!(session_end(0, 0), None);
        }
    }
}

#[cfg(windows)]
pub use native::install;
#[cfg(not(windows))]
pub fn install(_app: &tauri::AppHandle) -> Result<(), String> {
    Ok(())
}
