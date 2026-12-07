//! Windows light/dark theme detection and the theme-adaptive tray icon swap.
//!
//! [`on_settings_change`] is invoked from the native `WM_SETTINGCHANGE` subclass
//! (`system_events.rs`); it re-reads the theme only when the broadcast can change it and
//! swaps the tray icon through `tray::apply_theme_variant` when the variant differs.

#[cfg(windows)]
mod native {
    use std::sync::atomic::{AtomicU8, Ordering};

    use tauri::AppHandle;
    use windows::{
        core::w,
        Win32::{
            Foundation::ERROR_SUCCESS,
            System::Registry::{
                RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, REG_DWORD,
                REG_VALUE_TYPE,
            },
        },
    };

    /// The tray variant currently applied: 0 unknown (before the first build), 1 dark
    /// taskbar, 2 light taskbar. WM_SETTINGCHANGE arrives for unrelated settings too, so
    /// a remembered variant suppresses no-op icon swaps.
    static TRAY_VARIANT: AtomicU8 = AtomicU8::new(0);

    fn variant(light: bool) -> u8 {
        u8::from(light) + 1
    }

    /// The next tray variant only when a built tray icon would actually change.
    fn variant_transition(current: u8, light: bool) -> Option<bool> {
        (current != 0 && current != variant(light)).then_some(light)
    }

    /// Called by the tray build once the icon for `light` is embedded.
    pub fn remember_tray_variant(light: bool) {
        TRAY_VARIANT.store(variant(light), Ordering::SeqCst);
    }

    /// Windows' "choose your default app mode": `AppsUseLightTheme` under
    /// `HKCU\...\Themes\Personalize`. Unreadable or missing values keep the dark variant,
    /// which is also what the app shows before the first successful read.
    pub fn apps_use_light_theme() -> bool {
        // SAFETY: opens `HKEY_CURRENT_USER` read-only with static UTF-16 literals, reads into a 4-byte buffer, and closes `key` before returning.
        unsafe {
            let mut key = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                None,
                KEY_QUERY_VALUE,
                &mut key,
            ) != ERROR_SUCCESS
            {
                return false;
            }
            let mut kind = REG_VALUE_TYPE(0);
            let mut data = [0u8; 4];
            let mut len = data.len() as u32;
            let read = RegQueryValueExW(
                key,
                w!("AppsUseLightTheme"),
                None,
                Some(&mut kind),
                Some(data.as_mut_ptr()),
                Some(&mut len),
            );
            // SAFETY: the key handle was opened by RegOpenKeyExW above and is closed once here.
            let _ = RegCloseKey(key);
            read == ERROR_SUCCESS && light_dword(kind, &data) == Some(true)
        }
    }

    /// `AppsUseLightTheme` is a REG_DWORD; a nonzero value means apps run light.
    fn light_dword(kind: REG_VALUE_TYPE, data: &[u8; 4]) -> Option<bool> {
        (kind == REG_DWORD).then(|| u32::from_le_bytes(*data) != 0)
    }

    pub fn on_settings_change(app: &AppHandle) {
        let Some(light) = variant_transition(TRAY_VARIANT.load(Ordering::SeqCst), apps_use_light_theme()) else {
            return;
        };
        if super::super::tray::apply_theme_variant(app, light) {
            remember_tray_variant(light);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn apps_use_light_theme_parses_the_dword_and_ignores_other_value_types() {
            assert_eq!(light_dword(REG_DWORD, &1u32.to_le_bytes()), Some(true));
            assert_eq!(light_dword(REG_DWORD, &0u32.to_le_bytes()), Some(false));
            assert_eq!(light_dword(REG_DWORD, &[2, 0, 0, 0]), Some(true));
            assert_eq!(
                light_dword(REG_VALUE_TYPE(1), &1u32.to_le_bytes()),
                None,
                "a non-DWORD value cannot decide the theme"
            );
        }

        #[test]
        fn the_tray_swaps_only_when_the_remembered_variant_really_changes() {
            assert_eq!(variant_transition(0, false), None, "no tray built yet: nothing to swap");
            assert_eq!(variant_transition(1, false), None, "dark to dark stays put");
            assert_eq!(variant_transition(2, true), None, "light to light stays put");
            assert_eq!(variant_transition(1, true), Some(true));
            assert_eq!(variant_transition(2, false), Some(false));
        }

        #[test]
        fn remembering_keeps_the_transition_space_stable() {
            remember_tray_variant(false);
            assert_eq!(variant_transition(TRAY_VARIANT.load(Ordering::SeqCst), true), Some(true));
            remember_tray_variant(true);
            assert_eq!(variant_transition(TRAY_VARIANT.load(Ordering::SeqCst), true), None);
            remember_tray_variant(false);
        }
    }
}

#[cfg(windows)]
pub use native::{apps_use_light_theme, on_settings_change, remember_tray_variant};
#[cfg(not(windows))]
pub fn apps_use_light_theme() -> bool {
    false
}
#[cfg(not(windows))]
pub fn remember_tray_variant(_light: bool) {}
#[cfg(not(windows))]
pub fn on_settings_change(_app: &tauri::AppHandle) {}
