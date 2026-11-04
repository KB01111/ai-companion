// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if helios_ai_lib::automation::native::helper_entry() {
        return;
    }
    helios_ai_lib::run();
}
