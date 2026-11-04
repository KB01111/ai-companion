//! Context editing is an explicit user action, never a model approval interface.
use crate::{
    agent::runtime::AgentRuntime,
    error::{AppError, CmdResult},
    settings::SettingsStore,
    storage::{context::*, models::ConversationSummary, Db},
};
use serde::Deserialize;
use specta::Type;
use std::sync::Arc;
use tauri::{AppHandle, State, WebviewWindow};

#[derive(Deserialize, Type)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ContextAction {
    SaveProject { id: Option<String>, title: String, instructions: String },
    DeleteProject { id: String },
    Configure { config: ChatConfig },
    SavePreset { preset: Preset },
    DeletePreset { id: String },
    AddKnowledge { asset_id: String },
    RemoveKnowledge { id: String },
    ProposeMemory { scope: String, body: String, source_message_id: Option<String> },
    ReviewMemory { id: String, status: String, body: Option<String>, expected_revision: i64 },
}
#[tauri::command]
#[specta::specta]
pub async fn get_context(db: State<'_, Db>, conversation_id: String) -> CmdResult<ContextState> {
    Ok(db.for_conversation(&conversation_id)?.call(move |c| state(c, &conversation_id)).await?)
}
#[tauri::command]
#[specta::specta]
pub async fn edit_context(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    conversation_id: String,
    action: ContextAction,
) -> CmdResult<ContextState> {
    let changed = conversation_id.clone();
    let mut tools: Vec<String> = runtime.tools().infos().into_iter().map(|t| t.name.to_string()).collect();
    tools.push("propose_memory".into());
    tools.extend(crate::agent::tools::automation::NAMES.map(str::to_string));
    tools.extend(runtime.integration_tools().iter().map(|t| t.name().to_string()));
    tools.extend(["generate_image", "edit_image"].map(str::to_string));
    tools.extend(
        [
            "app_set_theme",
            "app_set_window_mode",
            "app_open_settings",
            "app_new_conversation",
            "app_rename_conversation",
        ]
        .map(str::to_string),
    );
    let result = runtime
        .conversation_operation(conversation_id.clone(), move |c| {
            if conversation_id.starts_with("temporary-") && !matches!(action, ContextAction::Configure { .. }) {
                return Err(AppError::Security(
                    "Temporary chats cannot modify saved projects, presets or memories.".into(),
                ));
            }
            match action {
                ContextAction::SaveProject { id, title, instructions } => {
                    save_project(c, id.as_deref(), &title, &instructions)?;
                }
                ContextAction::DeleteProject { id } => delete_project(c, &id)?,
                ContextAction::Configure { config } => set_config(c, &conversation_id, config)?,
                ContextAction::SavePreset { preset } => {
                    save_preset(c, preset, &tools)?;
                }
                ContextAction::DeletePreset { id } => delete_preset(c, &id)?,
                ContextAction::AddKnowledge { asset_id } => {
                    add_knowledge(c, &conversation_id, &asset_id)?;
                }
                ContextAction::RemoveKnowledge { id } => remove_knowledge(c, &conversation_id, &id)?,
                ContextAction::ProposeMemory { scope, body, source_message_id } => {
                    propose_memory(c, &conversation_id, &scope, &body, source_message_id.as_deref())?;
                }
                ContextAction::ReviewMemory { id, status, body, expected_revision } => {
                    if !state(c, &conversation_id)?.memories.iter().any(|m| m.id == id) {
                        return Err(AppError::Security("Memory is outside this chat's authorized scope.".into()));
                    }
                    review_memory(c, &id, &status, body.as_deref(), expected_revision)?;
                }
            }
            state(c, &conversation_id)
        })
        .await?;
    crate::shared_state::SharedStateChanged::history(&app, &changed, false);
    Ok(result)
}
#[tauri::command]
#[specta::specta]
pub async fn create_temporary_chat(
    runtime: State<'_, AgentRuntime>,
    settings: State<'_, Arc<SettingsStore>>,
    caller: WebviewWindow,
) -> CmdResult<ConversationSummary> {
    let s = settings.get();
    Ok(runtime
        .create_temporary_conversation(caller.label().to_string(), s.default_provider.clone(), s.default_model.clone())
        .await?)
}
#[tauri::command]
#[specta::specta]
pub async fn close_temporary_chats(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    caller: WebviewWindow,
) -> CmdResult<()> {
    for id in runtime.close_temporary_chats(Some(caller.label())).await? {
        crate::shared_state::SharedStateChanged::history(&app, &id, true);
    }
    Ok(())
}
