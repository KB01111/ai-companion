use crate::{
    agent::runtime::AgentRuntime,
    error::CmdResult,
    plugins::{self, fetch::Endpoints, InstallRequest, InstalledPlugin, MarketplacePreview},
    state::Secrets,
    storage::Db,
};
use serde::Deserialize;
use specta::Type;
use tauri::State;

/// Installed plugins with their stored compatibility reports. Reads only local state.
#[tauri::command]
#[specta::specta]
pub fn plugin_state(db: State<'_, Db>) -> CmdResult<Vec<InstalledPlugin>> {
    Ok(plugins::list_installed(&db)?)
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PluginPreviewRequest {
    pub url: String,
    pub reference: Option<String>,
}

/// Fetch a marketplace repository pinned to a commit SHA and report what would install. Nothing is stored.
#[tauri::command]
#[specta::specta]
pub async fn plugin_preview(request: PluginPreviewRequest) -> CmdResult<MarketplacePreview> {
    Ok(plugins::preview(&request.url, request.reference.as_deref(), &Endpoints::default()).await?)
}

#[derive(Deserialize, Type)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum PluginAction {
    Install { request: InstallRequest },
    SetEnabled { id: String, enabled: bool },
    Uninstall { id: String },
}

/// Install, enable/disable or uninstall. Returns human-readable notes (for example tool discovery results).
#[tauri::command]
#[specta::specta]
pub async fn plugin_action(
    runtime: State<'_, AgentRuntime>,
    db: State<'_, Db>,
    secrets: State<'_, Secrets>,
    action: PluginAction,
) -> CmdResult<Vec<String>> {
    let registry = runtime.integrations();
    let (db, secrets) = (db.inner().clone(), secrets.0.clone());
    // Credential-store access is only needed when connectors are created, discovered or re-enabled.
    // Disabling or uninstalling must keep working when the OS credential store is unavailable.
    if matches!(action, PluginAction::Install { .. } | PluginAction::SetEnabled { enabled: true, .. }) {
        registry.load_keys(&db, &*secrets)?;
    }
    Ok(match action {
        PluginAction::Install { request } => {
            plugins::install(&db, &registry, &secrets, &Endpoints::default(), request).await?
        }
        PluginAction::SetEnabled { id, enabled } => {
            plugins::set_enabled(&db, &registry, &secrets, &id, enabled).await?;
            vec![]
        }
        PluginAction::Uninstall { id } => {
            plugins::uninstall(&db, &registry, &secrets, &id).await?;
            vec![]
        }
    })
}
