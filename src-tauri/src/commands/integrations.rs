use crate::{
    agent::{
        permissions::Decision,
        runtime::{jobs::CapabilityResult, observation::ActiveRunSnapshot, AgentRuntime},
    },
    error::{AppError, CmdResult},
    integrations::{self, Connector},
    schedules::{self, Schedule, ScheduleRun},
    state::Secrets,
    storage::Db,
};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, State, WebviewWindow};

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorView {
    pub config: Connector,
    pub key_set: bool,
    pub state: String,
}
#[tauri::command]
#[specta::specta]
pub fn integration_state(
    db: State<'_, Db>,
    secrets: State<'_, Secrets>,
    runtime: State<'_, AgentRuntime>,
) -> CmdResult<Vec<ConnectorView>> {
    let registry = runtime.integrations();
    registry.load_keys(&db, &*secrets.0)?;
    Ok(integrations::list(&db)?
        .into_iter()
        .map(|c| {
            let key_set = integrations::credential(&c, &*secrets.0)?.is_some();
            let state = if !c.enabled {
                "revoked"
            } else if integrations::requires_credential(&c) && !key_set {
                "credentialRequired"
            } else if c.tools.is_empty() {
                "configured"
            } else {
                "toolsReady"
            }
            .into();
            Ok(ConnectorView { config: c, key_set, state })
        })
        .collect::<crate::error::AppResult<Vec<_>>>()?)
}
#[derive(Deserialize, Type)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum IntegrationAction {
    Save { config: Connector, key: Option<String> },
    Discover { id: String },
    DiscoverDokploy { id: String },
    Authorize { id: String },
    Revoke { id: String, remove: bool },
    Tool { id: String, name: String, enabled: bool },
}
#[tauri::command]
#[specta::specta]
pub async fn integration_action(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    db: State<'_, Db>,
    secrets: State<'_, Secrets>,
    action: IntegrationAction,
) -> CmdResult<String> {
    let registry = runtime.integrations();
    let db = db.inner().clone();
    let secrets = secrets.0.clone();
    Ok(runtime
        .start_capability_job("mcp-setup", None, Some(super::capabilities::observer(app)), move |ctx| async move {
            let token = ctx.token.clone();
            ctx.owned(async move {
                match action {
                    IntegrationAction::Save { config, key } => {
                        let id = config.id.clone();
                        registry.configure(&db, &*secrets, config, key)?;
                        registry.drain(None, Some(&id)).await?;
                    }
                    IntegrationAction::Discover { id } => {
                        registry.discover(&db, &*secrets, &id, &token).await?;
                        registry.drain(None, Some(&id)).await?;
                    }
                    IntegrationAction::DiscoverDokploy { id } => {
                        registry.discover_dokploy(&db, &*secrets, &id, &token).await?;
                        registry.drain(None, Some(&id)).await?;
                    }
                    IntegrationAction::Authorize { id } => {
                        registry.authorize(&db, &*secrets, &id, &token, crate::platform::windows::open_browser).await?;
                        registry.drain(None, Some(&id)).await?;
                    }
                    IntegrationAction::Revoke { id, remove } => registry.revoke(&db, &*secrets, &id, remove).await?,
                    IntegrationAction::Tool { id, name, enabled } => {
                        registry.permission(&db, &id, &name, enabled)?;
                        registry.drain(None, Some(&id)).await?;
                    }
                }
                Ok(())
            })
            .await?;
            Ok(CapabilityResult::Connection { models: vec![] })
        })
        .await?)
}
#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleState {
    pub schedules: Vec<Schedule>,
    pub runs: Vec<ScheduleRun>,
    pub active: Vec<ActiveRunSnapshot>,
}
#[tauri::command]
#[specta::specta]
pub fn schedule_state(db: State<'_, Db>, runtime: State<'_, AgentRuntime>) -> CmdResult<ScheduleState> {
    let runs = schedules::history(&db)?;
    let active = runs
        .iter()
        .filter_map(|r| runtime.active_run_snapshot(&r.conversation_id).filter(|s| s.run_id == r.id))
        .collect();
    Ok(ScheduleState { schedules: schedules::list(&db)?, runs, active })
}
#[derive(Deserialize, Type)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ScheduleAction {
    Save { schedule: Schedule },
    Pause { id: String, paused: bool },
    Delete { id: String },
    CatchUp { id: String },
    Skip { id: String },
    Cancel { id: String },
    Decide { id: String, approval_id: String, tool_call_id: String, params_hash: String, decision: Decision },
}
#[tauri::command]
#[specta::specta]
pub async fn schedule_action(
    app: AppHandle,
    caller: WebviewWindow,
    db: State<'_, Db>,
    runtime: State<'_, AgentRuntime>,
    action: ScheduleAction,
) -> CmdResult<()> {
    let db = db.inner().clone();
    match action {
        ScheduleAction::CatchUp { id } => {
            schedules::executor::start(db, runtime.inner().clone(), id, true, Some(app)).await?;
        }
        ScheduleAction::Cancel { id } => {
            let jobs = runtime.profile_operation(move |c| schedules::cancel_on(c, &id)).await?;
            for id in jobs {
                runtime.cancel_capability_job(&id);
            }
        }
        ScheduleAction::Decide { id, approval_id, tool_call_id, params_hash, decision } => {
            let r = schedules::history(&db)?
                .into_iter()
                .find(|r| r.id == id)
                .ok_or_else(|| AppError::NotFound("Scheduled run no longer exists.".into()))?;
            let snapshot = runtime
                .active_run_snapshot(&r.conversation_id)
                .filter(|s| s.run_id == r.id)
                .ok_or_else(|| AppError::Security("Scheduled run is no longer active.".into()))?;
            if !snapshot.approvals.iter().any(|p|matches!(p,crate::agent::events::AgentEventPayload::ToolApprovalRequired{approval_id:a,tool_call_id:t,params_hash:h,..} if a==&approval_id&&t==&tool_call_id&&h==&params_hash)){return Err(AppError::Security("Approval does not match this scheduled action.".into()).into())}
            runtime.resolve_approval(&approval_id, &tool_call_id, &params_hash, decision).await?;
        }
        other => {
            let owner = caller.label().to_string();
            runtime
                .profile_operation(move |c| {
                    // This operation holds lifecycle admission; the actual DB transaction uses the same connection.
                    match other {
                        ScheduleAction::Save { mut schedule } => {
                            schedule.owner_window = owner;
                            schedules::save_on(c, schedule)?;
                        }
                        ScheduleAction::Delete { id } => schedules::delete_on(c, &id)?,
                        ScheduleAction::Pause { id, paused } => {
                            let raw: String =
                                c.query_row("SELECT config_json FROM local_schedules WHERE id=?1", [&id], |r| {
                                    r.get(0)
                                })?;
                            let mut s: Schedule = serde_json::from_str(&raw)?;
                            s.paused = paused;
                            if !paused && s.next_at < crate::storage::now_ms() {
                                s.catch_up = true;
                            }
                            c.execute(
                                "UPDATE local_schedules SET config_json=?2 WHERE id=?1",
                                rusqlite::params![id, serde_json::to_string(&s)?],
                            )?;
                        }
                        ScheduleAction::Skip { id } => {
                            let raw: String =
                                c.query_row("SELECT config_json FROM local_schedules WHERE id=?1", [&id], |r| {
                                    r.get(0)
                                })?;
                            let mut s: Schedule = serde_json::from_str(&raw)?;
                            s.catch_up = false;
                            s.next_at = crate::storage::now_ms() + i64::from(s.interval_minutes) * 60_000;
                            schedules::save_on(c, s)?;
                        }
                        _ => {}
                    }
                    Ok(())
                })
                .await?;
            // The executor sleeps toward the earliest due schedule; tell it the set just changed.
            schedules::executor::wake();
        }
    }
    Ok(())
}
