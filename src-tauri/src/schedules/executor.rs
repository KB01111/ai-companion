//! Executes only in the app/tray process, using backend-owned job proof and native Rig tools.
use super::*;
use crate::agent::{
    events::{AgentEvent, AgentEventPayload, EventSink},
    runtime::{jobs::CapabilityResult, AgentRuntime, StartRunRequest, UserMessageInput},
};
use std::sync::Arc;
use tauri_plugin_notification::NotificationExt;
use tauri_specta::Event;

struct Sink {
    db: Db,
    app: Option<tauri::AppHandle>,
    run: String,
    owner: String,
    done: tokio::sync::Notify,
}
impl EventSink for Sink {
    fn emit(&self, event: AgentEvent) {
        let status = match event.payload {
            AgentEventPayload::ToolApprovalRequired { .. } => Some("awaitingApproval"),
            AgentEventPayload::ToolStarted { .. } => Some("running"),
            AgentEventPayload::RunCompleted { .. } => Some("completed"),
            AgentEventPayload::RunCancelled { .. } => Some("cancelledInspect"),
            AgentEventPayload::RunFailed { .. } | AgentEventPayload::RunUnsaved { .. } => Some("failedInspect"),
            _ => None,
        };
        if let Some(state) = status {
            let _ = super::status(&self.db, &self.run, state);
            if let Some(app) = &self.app {
                let message = if state == "awaitingApproval" {
                    "Scheduled work needs exact approval. Open the owning chat or Scheduled work to inspect it."
                } else if state == "completed" {
                    "Scheduled work completed. Open the owning chat to review its result."
                } else {
                    "Scheduled work changed. Open Scheduled work to inspect it before repeating an action."
                };
                if state != "running" {
                    let _ = app.notification().builder().title("Helios AI scheduled work").body(message).show();
                }
            }
            if !["awaitingApproval", "running"].contains(&state) {
                self.done.notify_one();
            }
        }
        if let Some(app) = &self.app {
            let observation = crate::shared_state::AgentObservation { owner_window: self.owner.clone(), event };
            for label in ["main", "companion"] {
                let _ = observation.emit_to(app, label);
            }
        }
    }
}
pub async fn start(
    db: Db,
    runtime: AgentRuntime,
    id: String,
    catch_up: bool,
    app: Option<tauri::AppHandle>,
) -> AppResult<String> {
    let schedule = list(&db)?
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| AppError::NotFound("Schedule no longer exists.".into()))?;
    if schedule.paused {
        return Err(AppError::InvalidInput("Resume this schedule first.".into()));
    }
    let child_runtime = runtime.clone();
    let observer = app.clone().map(crate::commands::capabilities::observer);
    runtime.start_capability_job("scheduled-work",Some(schedule.conversation_id.clone()),observer,move |ctx|async move {
  let owned=ctx.clone();ctx.owned(async move {let ctx=owned;
  if ctx.token.is_cancelled(){return Err(AppError::InvalidInput("Scheduled work cancelled before its claim.".into()))}
  let claimed=ctx.blocking({let db=db.clone();let job=ctx.id().to_string();move||claim_for_job(&db,&id,crate::storage::now_ms(),catch_up,Some(&job))}).await?;
  let Some((s,run))=claimed else{return Ok(CapabilityResult::Connection{models:vec![]})};
  status(&db,&run.id,"running")?;
  let sink=Arc::new(Sink{db:db.clone(),app,run:run.id.clone(),owner:s.owner_window.clone(),done:tokio::sync::Notify::new()});
  let parent=db.with(|c|crate::storage::conversations::head(c,&s.conversation_id))?;
  let request=StartRunRequest{run_id:run.id.clone(),conversation_id:s.conversation_id,user_message:UserMessageInput{id:uuid::Uuid::new_v4().to_string(),parent_id:parent,text:s.prompt,parts:None},assistant_message_id:uuid::Uuid::new_v4().to_string(),frontend_tools:vec![],context:vec![]};
  if let Err(e)=ctx.agent_turn(request,sink.clone(),&s.owner_window).await {status(&db,&run.id,"failedInspect")?;return Err(e)}
  tokio::select!{_=ctx.token.cancelled()=>{child_runtime.cancel_run(&run.id);status(&db,&run.id,"cancelledInspect")?;},_=sink.done.notified()=>{}}
  Ok(CapabilityResult::Connection{models:vec![]})}).await
 }).await
}
pub fn spawn(db: Db, runtime: AgentRuntime, app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut previous = crate::storage::now_ms();
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
            let now = crate::storage::now_ms();
            let slept = now.saturating_sub(previous) > 60_000;
            previous = now;
            runtime.integrations().expire_idle().await;
            if let Ok(schedules) = list(&db) {
                for mut s in schedules {
                    if s.paused || s.next_at > now {
                        continue;
                    }
                    if slept && !s.catch_up {
                        s.catch_up = true;
                        let id = s.id.clone();
                        let marked=runtime.profile_operation(move|c|{c.execute("UPDATE local_schedules SET config_json=json_set(config_json,'$.catchUp',json('true')) WHERE id=?1",[id])?;Ok(())}).await;
                        if marked.is_err() {
                            continue;
                        }
                        let _=app.notification().builder().title("Helios AI catch-up available").body("Scheduled work was missed while this computer slept. Open Scheduled work to run one catch-up or skip it.").show();
                    }
                    if !s.catch_up {
                        let _ = start(db.clone(), runtime.clone(), s.id, false, Some(app.clone())).await;
                    }
                }
            }
        }
    });
}
