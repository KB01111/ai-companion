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

impl SharedStateChanged {
    pub fn broadcast(&self, app: &AppHandle) {
        for label in [MAIN, COMPANION] {
            let _ = self.emit_to(app, label);
        }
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
        for label in [MAIN, COMPANION] {
            let _ = observation.emit_to(&self.app, label);
        }
    }
}
