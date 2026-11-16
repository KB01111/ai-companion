use crate::{
    agent::runtime::{jobs::CapabilityResult, AgentRuntime},
    automation::{self, Action, ActionPreview, AutomationView, NativeTarget},
    error::{AppError, CmdResult},
    storage::{recovery::DataProfile, Db},
};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, State};
#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AutomationState {
    pub target: Option<AutomationView>,
    pub runtime_installed: bool,
    pub runtime_version: String,
}
#[tauri::command]
#[specta::specta]
pub fn automation_state(
    runtime: State<'_, AgentRuntime>,
    db: State<'_, Db>,
    profile: State<'_, DataProfile>,
    conversation_id: String,
) -> CmdResult<AutomationState> {
    db.for_conversation(&conversation_id)?;
    Ok(AutomationState {
        target: runtime.automation().view(&conversation_id),
        runtime_installed: automation::runtime::location(&profile.0).join("chrome-win64/chrome.exe").is_file(),
        runtime_version: automation::runtime::manifest().version.clone(),
    })
}
#[tauri::command]
#[specta::specta]
pub async fn automation_windows(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    db: State<'_, Db>,
    conversation_id: String,
) -> CmdResult<Vec<NativeTarget>> {
    db.for_conversation(&conversation_id)?;
    let registry = runtime.automation();
    let (tx, rx) = tokio::sync::oneshot::channel();
    runtime
        .start_capability_job(
            "automation-targets",
            Some(conversation_id),
            Some(super::capabilities::observer(app)),
            move |ctx| async move {
                let token = ctx.token.clone();
                let result = ctx
                    .owned(async move {
                        let targets = automation::native::list(&token).await?;
                        if token.is_cancelled() {
                            return Err(automation::failed());
                        }
                        registry.remember_targets(targets.clone());
                        Ok(targets)
                    })
                    .await;
                let failed = result.is_err();
                let _ = tx.send(result);
                if failed {
                    return Err(automation::failed());
                }
                Ok(CapabilityResult::Connection { models: vec![] })
            },
        )
        .await?;
    Ok(rx.await.map_err(|_| automation::failed())??)
}
#[derive(Deserialize, Type)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum AutomationControl {
    Install,
    StartBrowser { url: String },
    GrantWindow { target: NativeTarget },
    Observe,
    Stop,
    Decide { id: String, hash: String, approve: bool },
}
#[tauri::command]
#[specta::specta]
pub async fn automation_control(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    db: State<'_, Db>,
    profile: State<'_, DataProfile>,
    conversation_id: String,
    action: AutomationControl,
) -> CmdResult<String> {
    db.for_conversation(&conversation_id)?;
    let registry = runtime.automation();
    if matches!(action, AutomationControl::Stop) {
        runtime.stop_automation(&conversation_id).await?;
        return Ok("stopped".into());
    }
    let owner = conversation_id.clone();
    let profile = profile.0.clone();
    let owned_db = db.for_conversation(&conversation_id)?;
    Ok(runtime
        .start_capability_job(
            "automation",
            Some(conversation_id),
            Some(super::capabilities::observer(app)),
            move |ctx| async move {
                let token = ctx.token.clone();
                ctx.owned(async move {
                    match action {
                        AutomationControl::Install => automation::runtime::install(&profile, &token).await?,
                        AutomationControl::StartBrowser { url } => {
                            let mut browser = automation::browser::Browser::start(&profile, &url, &token).await?;
                            if token.is_cancelled() {
                                use automation::Driver;
                                browser.close().await;
                                return Err(automation::failed());
                            }
                            registry.grant(&owner, automation::allowed_url(&url)?, Box::new(browser)).await?;
                            registry.observe(&owner, &token).await?;
                        }
                        AutomationControl::GrantWindow { target } => {
                            registry.validate_target(&target)?;
                            if token.is_cancelled() {
                                return Err(automation::failed());
                            }
                            let identity = format!(
                                "{} · PID{} · {} · HWND{}",
                                target.title, target.pid, target.created, target.window
                            );
                            registry.grant(&owner, identity, Box::new(automation::native::Native { target })).await?;
                            registry.observe(&owner, &token).await?;
                        }
                        AutomationControl::Observe => {
                            registry.observe(&owner, &token).await?;
                        }
                        AutomationControl::Decide { id, hash, approve } => {
                            let subject = owner.clone();
                            let detail = serde_json::json!({"approvalId":id,"hash":hash,"approved":approve});
                            owned_db
                                .call(move |c| {
                                    crate::storage::audit::log(c, "automation-decision", None, Some(&subject), detail)
                                })
                                .await?;
                            registry.decide(&owner, &id, &hash, approve, &token).await?;
                        }
                        AutomationControl::Stop => return Err(AppError::InvalidInput("Already stopped.".into())),
                    }
                    Ok(())
                })
                .await?;
                Ok(CapabilityResult::Connection { models: vec![] })
            },
        )
        .await?)
}
/// The pinned computer-use drivers and whether each is installed.
#[tauri::command]
#[specta::specta]
pub fn computer_drivers(profile: State<'_, DataProfile>) -> CmdResult<Vec<automation::drivers::DriverStatus>> {
    Ok(automation::drivers::status(&profile.0))
}

#[derive(Deserialize, Type)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum DriverAction {
    /// Download the pinned release from GitHub, verify every file and install it.
    Install { id: automation::drivers::DriverId },
    /// Stop this driver's active process trees without stopping unrelated chats.
    ForceExit { id: automation::drivers::DriverId },
    /// Delete the driver and its private home folder.
    Remove { id: automation::drivers::DriverId },
}

#[tauri::command]
#[specta::specta]
pub async fn computer_driver_action(
    profile: State<'_, DataProfile>,
    runtime: State<'_, AgentRuntime>,
    action: DriverAction,
) -> CmdResult<Vec<automation::drivers::DriverStatus>> {
    let profile = profile.0.clone();
    let sessions = runtime.driver_sessions();
    let id = match &action {
        DriverAction::Install { id } | DriverAction::ForceExit { id } | DriverAction::Remove { id } => *id,
    };
    let _operation = sessions.lock_driver(id).await;
    match action {
        DriverAction::Install { id } => {
            automation::drivers::install::install(&profile, id, &tokio_util::sync::CancellationToken::new()).await?;
            sessions.allow(id);
        }
        DriverAction::ForceExit { id } => sessions.force_exit(id).await,
        DriverAction::Remove { id } => {
            let removal = sessions.begin_removal(id).await;
            automation::drivers::install::remove(&profile, id)?;
            removal.keep_blocked();
        }
    }
    Ok(automation::drivers::status(&profile))
}

#[tauri::command]
#[specta::specta]
pub fn automation_preview(
    runtime: State<'_, AgentRuntime>,
    db: State<'_, Db>,
    conversation_id: String,
    action: Action,
) -> CmdResult<ActionPreview> {
    db.for_conversation(&conversation_id)?;
    Ok(runtime.automation().preview(&conversation_id, action)?)
}
