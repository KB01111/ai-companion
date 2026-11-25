//! Committed invalidations contain metadata only, never provider credentials.
use crate::{
    agent::events::AgentEvent,
    settings::AppSettings,
    windows::companion::{COMPANION, MAIN},
};
use serde::Serialize;
use specta::Type;
use tauri::AppHandle;
use tauri_specta::Event;

#[derive(Debug, Clone, Serialize, Type, Event)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum SharedStateChanged {
    // Boxed: settings are far larger than the other variants. Serializes identically.
    Settings { revision: u64, settings: Box<AppSettings> },
    Providers,
    History { conversation_id: String, deleted: bool },
    Unsaved,
}

/// Emit a typed event to the main and companion windows, from the main thread.
///
/// `emit_to` called on a worker thread locks Tauri's list of webviews and then waits for the main
/// thread to run the script in each. The main thread, answering an IPC request from a page, needs
/// that same lock, so each waits for the other for good: the window stops responding and every
/// command hangs (seen in the stacks of a hung process). Emitting on the main thread has no wait.
/// Events keep their order because the main thread's queue is first in, first out.
pub fn emit_to_windows<E>(app: &AppHandle, event: E)
where
    E: Event + Serialize + Clone + Send + 'static,
{
    let handle = app.clone();
    // An error only means the app is already exiting.
    let _ = app.run_on_main_thread(move || {
        for label in [MAIN, COMPANION] {
            let _ = event.emit_to(&handle, label);
        }
    });
}

impl SharedStateChanged {
    pub fn broadcast(&self, app: &AppHandle) {
        emit_to_windows(app, self.clone());
    }
    pub fn history(app: &AppHandle, id: &str, deleted: bool) {
        Self::History { conversation_id: id.into(), deleted }.broadcast(app);
    }
}

#[derive(Debug, Clone, Serialize, Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct AgentObservation {
    pub owner_window: String,
    pub event: AgentEvent,
}

pub struct WindowRunSink {
    pub app: AppHandle,
    pub owner_window: String,
    pub channel: tauri::ipc::Channel<AgentEvent>,
}

impl crate::agent::events::EventSink for WindowRunSink {
    fn emit(&self, event: AgentEvent) {
        let _ = self.channel.send(event.clone());
        let observation = AgentObservation { owner_window: self.owner_window.clone(), event };
        emit_to_windows(&self.app, observation);
    }
}
