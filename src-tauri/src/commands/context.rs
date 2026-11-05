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
    DeclareNativeAudio { enabled: bool },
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
    let result = edit_context_owned(&runtime, conversation_id, action).await?;
    crate::shared_state::SharedStateChanged::history(&app, &changed, false);
    Ok(result)
}

async fn edit_context_owned(
    runtime: &AgentRuntime,
    conversation_id: String,
    action: ContextAction,
) -> crate::error::AppResult<ContextState> {
    let mut tools: Vec<String> = runtime.tools().infos().into_iter().map(|t| t.name.to_string()).collect();
    tools.push("propose_memory".into());
    tools.extend(crate::agent::tools::automation::NAMES.map(str::to_string));
    tools.extend(runtime.integration_tools().iter().map(|t| t.name().to_string()));
    tools.extend(["generate_image", "edit_image", "run_python_analysis"].map(str::to_string));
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
    runtime
        .conversation_operation(conversation_id.clone(), move |c| {
            if conversation_id.starts_with("temporary-")
                && !matches!(action, ContextAction::Configure { .. } | ContextAction::DeclareNativeAudio { .. })
            {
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
                ContextAction::DeclareNativeAudio { enabled } => {
                    let conv = crate::storage::conversations::get(c, &conversation_id)?;
                    let provider = conv
                        .provider
                        .as_deref()
                        .and_then(crate::agent::providers::ProviderId::parse)
                        .ok_or_else(|| AppError::InvalidInput("Choose a provider and model first.".into()))?;
                    let model =
                        conv.model.as_deref().ok_or_else(|| AppError::InvalidInput("Choose a model first.".into()))?;
                    let endpoints = crate::agent::providers::endpoint_overrides(c)?;
                    let mut settings = conv.model_settings;
                    settings.native_audio = if enabled {
                        Some(crate::audio_input::declaration(
                            provider,
                            model,
                            endpoints.get(provider.as_str()).map(String::as_str),
                        )?)
                    } else {
                        None
                    };
                    crate::storage::conversations::set_model(c, &conversation_id, provider.as_str(), model, &settings)?;
                }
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
        .await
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

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn audio_declaration_command_binds_current_endpoint_model_and_expires_after_changes() {
        use crate::{
            agent::providers::ProviderId,
            storage::{conversations, kv},
        };
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            conversations::create(c, "audio", Some("openai"), Some("local-audio"), None)?;
            kv::set(c, "providerEndpoints", &serde_json::json!({"openai":"http://127.0.0.1:1234/v1"}))?;
            Ok(())
        })
        .unwrap();
        let runtime = AgentRuntime::new(
            db.clone(),
            Arc::new(crate::security::secrets::MemoryStore::default()),
            Arc::new(crate::agent::tools::ToolRegistry::builtin()),
            None,
            crate::agent::runtime::RuntimeConfig::default(),
        );
        edit_context_owned(&runtime, "audio".into(), ContextAction::DeclareNativeAudio { enabled: true })
            .await
            .unwrap();
        db.with(|c| {
            let conv = conversations::get(c, "audio")?;
            assert!(crate::audio_input::native_route(
                ProviderId::OpenAi,
                "local-audio",
                Some("http://127.0.0.1:1234/v1"),
                conv.model_settings.native_audio.as_deref()
            ));
            assert!(!crate::audio_input::native_route(
                ProviderId::OpenAi,
                "local-audio",
                Some("http://127.0.0.1:5678/v1"),
                conv.model_settings.native_audio.as_deref()
            ));
            conversations::set_model(c, "audio", "openai", "different-model", &conv.model_settings)?;
            assert!(conversations::get(c, "audio")?.model_settings.native_audio.is_none());
            Ok(())
        })
        .unwrap();
    }
    #[tokio::test]
    async fn preset_command_accepts_python_catalog_without_enabling_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("companion.db")).unwrap();
        db.with(|c| {
            crate::storage::conversations::create(c, "preset", None, None, None)?;
            Ok(())
        })
        .unwrap();
        let runtime = AgentRuntime::new(
            db,
            Arc::new(crate::security::secrets::MemoryStore::default()),
            Arc::new(crate::agent::tools::ToolRegistry::builtin()),
            None,
            crate::agent::runtime::RuntimeConfig::default(),
        );
        let state = edit_context_owned(
            &runtime,
            "preset".into(),
            ContextAction::SavePreset {
                preset: Preset {
                    id: String::new(),
                    name: "Future analysis".into(),
                    instructions: String::new(),
                    tools: vec!["run_python_analysis".into()],
                    provider: None,
                    model: None,
                    knowledge_ids: vec![],
                },
            },
        )
        .await
        .unwrap();
        assert!(state.presets.iter().any(|p| p.name == "Future analysis" && p.tools == ["run_python_analysis"]));
        assert!(!crate::analysis::usable(dir.path()));
    }
}
