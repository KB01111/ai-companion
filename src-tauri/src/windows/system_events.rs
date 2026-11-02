//! Windows broadcasts cover a visible panel after resume or monitor/work-area changes.
#[cfg(windows)]
mod native {
    use tauri::AppHandle;
    use windows::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMECRITICAL, PBT_APMRESUMESUSPEND, WM_DISPLAYCHANGE, WM_NCDESTROY,
                WM_POWERBROADCAST, WM_SETTINGCHANGE,
            },
        },
    };

    const SUBCLASS_ID: usize = 0x41494341;

    fn geometry_notification(message: u32, parameter: usize) -> bool {
        matches!(message, WM_DISPLAYCHANGE | WM_SETTINGCHANGE)
            || (message == WM_POWERBROADCAST
                && matches!(parameter as u32, PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMECRITICAL | PBT_APMRESUMESUSPEND))
    }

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
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || super::super::companion::reconcile_geometry(&handle));
            });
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
    }
}

#[cfg(windows)]
pub use native::install;
#[cfg(not(windows))]
pub fn install(_app: &tauri::AppHandle) -> Result<(), String> {
    Ok(())
}
