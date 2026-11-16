//! Conversation CRUD, thread loading and per-conversation configuration.

use std::sync::Arc;

use tauri::{AppHandle, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::{
    agent::{
        providers::ProviderId,
        runtime::{valid_id, AgentRuntime},
        tools::ToolInfo,
    },
    error::{AppError, CmdResult},
    security::paths::Workspace,
    settings::SettingsStore,
    storage::{
        agent_profiles::{self, AgentProfileId},
        conversations, messages,
        models::{ConversationSummary, ModelSettings, ThreadSnapshot},
        Db,
    },
    windows::companion::WindowController,
};

fn check_id(id: &str) -> Result<(), AppError> {
    if valid_id(id) {
        Ok(())
    } else {
        Err(AppError::InvalidInput("invalid conversation id".into()))
    }
}

#[tauri::command]
#[specta::specta]
pub async fn list_conversations(db: State<'_, Db>, query: Option<String>) -> CmdResult<Vec<ConversationSummary>> {
    Ok(db.call(move |c| conversations::list(c, query.as_deref(), false)).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn conversation_page(
    db: State<'_, Db>,
    query: Option<String>,
    after: Option<String>,
) -> CmdResult<crate::storage::models::ConversationPage> {
    Ok(db.call(move |c| conversations::page(c, query.as_deref(), after.as_deref())).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn archived_conversation_page(
    db: State<'_, Db>,
    after: Option<String>,
) -> CmdResult<crate::storage::models::ConversationPage> {
    Ok(db.call(move |c| conversations::archived_page(c, after.as_deref())).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn set_conversation_archived(app: AppHandle, db: State<'_, Db>, id: String, archived: bool) -> CmdResult<()> {
    check_id(&id)?;
    let changed = id.clone();
    let db = db.for_conversation(&id)?;
    db.call(move |c| conversations::set_archived(c, &id, archived)).await?;
    crate::shared_state::SharedStateChanged::history(&app, &changed, false);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn set_conversation_pinned(app: AppHandle, db: State<'_, Db>, id: String, pinned: bool) -> CmdResult<()> {
    check_id(&id)?;
    let changed = id.clone();
    let db = db.for_conversation(&id)?;
    db.call(move |c| conversations::set_pinned(c, &id, pinned)).await?;
    crate::shared_state::SharedStateChanged::history(&app, &changed, false);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn select_branch(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    id: String,
    head_id: String,
) -> CmdResult<()> {
    check_id(&id)?;
    check_id(&head_id)?;
    runtime.select_branch(id.clone(), head_id).await?;
    crate::shared_state::SharedStateChanged::history(&app, &id, false);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn fork_conversation(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    id: String,
    head_id: String,
) -> CmdResult<ConversationSummary> {
    check_id(&id)?;
    check_id(&head_id)?;
    let fork = runtime.fork_conversation(id, head_id).await?;
    crate::shared_state::SharedStateChanged::history(&app, &fork.id, false);
    Ok(fork)
}

#[tauri::command]
#[specta::specta]
pub async fn load_branch_page(
    db: State<'_, Db>,
    runtime: State<'_, AgentRuntime>,
    id: String,
    head_id: Option<String>,
    before: Option<String>,
    limit: Option<u32>,
) -> CmdResult<crate::storage::models::BranchPage> {
    check_id(&id)?;
    let pending = runtime.unsaved_runs();
    let db = db.for_conversation(&id)?;
    let mut page = db
        .call(move |c| {
            messages::branch_page(c, &id, head_id.as_deref(), before.as_deref(), limit.unwrap_or(40) as usize)
        })
        .await?;
    for retained in pending {
        if retained.message.conversation_id == page.conversation.id {
            if let Some(existing) = page.messages.iter_mut().find(|m| m.id == retained.message.id) {
                let mut msg = retained.message;
                msg.created_at = existing.created_at;
                msg.status = crate::storage::models::MessageStatus::Error;
                msg.error = Some("Answer not saved. Retry save or discard the retained answer.".into());
                *existing = msg;
            }
        }
    }
    Ok(page)
}

#[tauri::command]
#[specta::specta]
pub async fn get_conversation(db: State<'_, Db>, id: String) -> CmdResult<ConversationSummary> {
    check_id(&id)?;
    let db = db.for_conversation(&id)?;
    Ok(db.call(move |c| conversations::get(c, &id)).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn create_conversation(
    app: AppHandle,
    caller: WebviewWindow,
    db: State<'_, Db>,
    settings: State<'_, Arc<SettingsStore>>,
    provider: Option<ProviderId>,
    model: Option<String>,
) -> CmdResult<ConversationSummary> {
    let current = settings.get();
    let provider = provider.map(|p| p.as_str().to_string());
    let id = uuid::Uuid::new_v4().to_string();
    let conv = db
        .call(move |c| {
            let (provider, model) = agent_profiles::new_conversation_model(
                c,
                AgentProfileId::Personal,
                provider.as_deref(),
                model.as_deref(),
                current.default_provider.as_deref(),
                current.default_model.as_deref(),
            )?;
            conversations::create(c, &id, provider.as_deref(), model.as_deref(), None)
        })
        .await?;
    crate::shared_state::SharedStateChanged::history(&app, &conv.id, false);
    let id = conv.id.clone();
    let main = caller.label() == crate::windows::companion::MAIN;
    settings
        .update(move |s| {
            if main {
                s.last_main_conversation_id = Some(id);
            } else {
                s.last_companion_conversation_id = Some(id);
            }
            Ok(())
        })
        .await?;
    Ok(conv)
}

#[tauri::command]
#[specta::specta]
pub async fn rename_conversation(app: AppHandle, db: State<'_, Db>, id: String, title: String) -> CmdResult<()> {
    check_id(&id)?;
    let changed = id.clone();
    let db = db.for_conversation(&id)?;
    db.call(move |c| conversations::rename(c, &id, &title)).await?;
    crate::shared_state::SharedStateChanged::history(&app, &changed, false);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn select_profile_conversation(
    app: AppHandle,
    caller: WebviewWindow,
    db: State<'_, Db>,
    settings: State<'_, Arc<SettingsStore>>,
    profile: AgentProfileId,
    current_conversation: Option<String>,
) -> CmdResult<ConversationSummary> {
    if let Some(id) = &current_conversation {
        check_id(id)?;
    }
    let owner = caller.label().to_string();
    let defaults = settings.get();
    let selected = db
        .call(move |conn| {
            agent_profiles::select_for_window(
                conn,
                &owner,
                profile,
                current_conversation.as_deref(),
                defaults.default_provider.as_deref(),
                defaults.default_model.as_deref(),
            )
        })
        .await?;
    crate::shared_state::SharedStateChanged::history(&app, &selected.id, false);
    // The existing active-view effect records lastMain/lastCompanion only after
    // the UI accepts this navigation. A late request must not overwrite it.
    Ok(selected)
}

#[tauri::command]
#[specta::specta]
pub async fn delete_conversation(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    settings: State<'_, Arc<SettingsStore>>,
    id: String,
) -> CmdResult<()> {
    check_id(&id)?;
    runtime.delete_conversation(&id).await?;
    crate::shared_state::SharedStateChanged::history(&app, &id, true);
    clear_deleted_selection(&settings, &id).await
}

async fn clear_deleted_selection(settings: &SettingsStore, id: &str) -> CmdResult<()> {
    let current = settings.get();
    if ![
        current.last_main_conversation_id.as_deref(),
        current.last_companion_conversation_id.as_deref(),
        current.last_conversation_id.as_deref(),
    ]
    .contains(&Some(id))
    {
        return Ok(());
    }
    settings
        .update(|s| {
            if s.last_main_conversation_id.as_deref() == Some(id) {
                s.last_main_conversation_id = None;
            }
            if s.last_companion_conversation_id.as_deref() == Some(id) {
                s.last_companion_conversation_id = None;
            }
            if s.last_conversation_id.as_deref() == Some(id) {
                s.last_conversation_id = None;
            }
            Ok(())
        })
        .await?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn load_thread(db: State<'_, Db>, runtime: State<'_, AgentRuntime>, id: String) -> CmdResult<ThreadSnapshot> {
    check_id(&id)?;
    let pending = runtime.unsaved_runs();
    let db = db.for_conversation(&id)?;
    let mut snapshot = db
        .call(move |c| {
            let conversation = conversations::get(c, &id)?;
            let messages = messages::list_for_conversation(c, &id)?;
            let head_id = conversations::head(c, &id)?;
            Ok(ThreadSnapshot { conversation, messages, head_id })
        })
        .await?;
    for retained in pending {
        if retained.message.conversation_id == snapshot.conversation.id {
            let mut msg = retained.message;
            msg.status = crate::storage::models::MessageStatus::Error;
            msg.error = Some("Answer not saved. Retry save or discard the retained answer.".into());
            if let Some(existing) = snapshot.messages.iter_mut().find(|m| m.id == msg.id) {
                msg.created_at = existing.created_at;
                *existing = msg;
            }
        }
    }
    Ok(snapshot)
}

#[tauri::command]
#[specta::specta]
pub async fn set_conversation_model(
    app: AppHandle,
    db: State<'_, Db>,
    settings: State<'_, Arc<SettingsStore>>,
    id: String,
    provider: ProviderId,
    model: String,
    model_settings: ModelSettings,
) -> CmdResult<ConversationSummary> {
    check_id(&id)?;
    let model = model.trim().to_string();
    let db = db.for_conversation(&id)?;
    if model.is_empty() || model.chars().count() > 200 || model.chars().any(|c| c.is_control()) {
        return Err(AppError::InvalidInput("the model identifier must be 1-200 printable characters".into()).into());
    }
    let (conv_id, name, m) = (id.clone(), provider.as_str().to_string(), model.clone());
    let conv = db
        .call(move |c| {
            conversations::set_model(c, &conv_id, &name, &m, &model_settings)?;
            conversations::get(c, &conv_id)
        })
        .await?;
    crate::shared_state::SharedStateChanged::history(&app, &id, false);
    // New conversations start with whatever was chosen last.
    settings
        .update(move |s| {
            s.default_provider = Some(provider.as_str().to_string());
            s.default_model = Some(model);
            Ok(())
        })
        .await?;
    Ok(conv)
}

/// Let the user choose the workspace folder for file tools. The native dialog is opened by the
/// backend, so the frontend can never supply an arbitrary path.
#[tauri::command]
#[specta::specta]
pub async fn pick_workspace(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    window: State<'_, Arc<WindowController>>,
    caller: WebviewWindow,
    id: String,
) -> CmdResult<Option<ConversationSummary>> {
    check_id(&id)?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let window = window.state(caller.label());
    let _dialog_guard = window.native_dialog();
    app.dialog().file().set_parent(&caller).set_title("Choose the workspace folder the assistant may use").pick_folder(
        move |picked| {
            let _ = tx.send(picked);
        },
    );
    let picked = rx.await.ok().flatten();

    let Some(path) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    let workspace = Workspace::open(&path)?;
    let stored = workspace.root().to_string_lossy().into_owned();
    let changed = runtime.set_workspace(&id, Some(stored)).await?;
    crate::shared_state::SharedStateChanged::history(&app, &id, false);
    Ok(Some(changed))
}

#[tauri::command]
#[specta::specta]
pub async fn clear_workspace(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    id: String,
) -> CmdResult<ConversationSummary> {
    check_id(&id)?;
    let changed = runtime.set_workspace(&id, None).await?;
    crate::shared_state::SharedStateChanged::history(&app, &id, false);
    Ok(changed)
}

#[tauri::command]
#[specta::specta]
pub fn list_tools(runtime: State<'_, AgentRuntime>) -> Vec<ToolInfo> {
    let mut tools = runtime.tools().infos();
    tools.extend(crate::agent::tools::automation::catalog());
    // Computer-use driver tools, so profiles with explicit grant lists can include them.
    tools.extend(crate::automation::drivers::catalog::all().into_iter().map(|t| ToolInfo {
        name: t.name.into(),
        description: t.description.into(),
        permission: t.permission,
    }));
    tools.extend(runtime.integration_tools().into_iter().filter(|t| t.available()).map(|t| ToolInfo {
        name: t.name().into(),
        description: t.description().into(),
        permission: t.spec().permission,
    }));
    tools
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::SettingsPatch;

    #[tokio::test]
    async fn deleting_unselected_conversation_does_not_write_settings() {
        let db = Db::open_in_memory().unwrap();
        let settings = SettingsStore::load(db.clone()).unwrap();
        settings
            .patch(SettingsPatch { last_main_conversation_id: Some("kept".into()), ..Default::default() })
            .await
            .unwrap();
        db.with(|c| {
            c.execute_batch(
                "CREATE TRIGGER fail_settings BEFORE INSERT ON settings BEGIN SELECT RAISE(FAIL, 'disk full'); END;",
            )?;
            Ok(())
        })
        .unwrap();
        clear_deleted_selection(&settings, "unselected").await.unwrap();
        assert_eq!(settings.get().last_main_conversation_id.as_deref(), Some("kept"));
    }

    #[tokio::test]
    async fn deletion_clears_each_matching_selection_and_preserves_others() {
        let db = Db::open_in_memory().unwrap();
        let settings = SettingsStore::load(db).unwrap();
        settings
            .patch(SettingsPatch {
                last_conversation_id: Some("deleted".into()),
                last_main_conversation_id: Some("deleted".into()),
                last_companion_conversation_id: Some("kept".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        clear_deleted_selection(&settings, "deleted").await.unwrap();
        assert_eq!(settings.get().last_conversation_id, None);
        assert_eq!(settings.get().last_main_conversation_id, None);
        assert_eq!(settings.get().last_companion_conversation_id.as_deref(), Some("kept"));
        clear_deleted_selection(&settings, "kept").await.unwrap();
        assert_eq!(settings.get().last_companion_conversation_id, None);
    }
}
