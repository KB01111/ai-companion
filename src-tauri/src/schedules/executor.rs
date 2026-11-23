//! Executes only in the app/tray process, using backend-owned job proof and native Rig tools.
use super::*;
use crate::agent::{
    events::{AgentEvent, AgentEventPayload, EventSink},
    runtime::{jobs::CapabilityResult, AgentRuntime, StartRunRequest, UserMessageInput},
};
use std::sync::Arc;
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
                    crate::gated_toast(app, "Helios AI scheduled work", message);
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
/// Wakes the executor loop early. The loop sleeps up to the ceiling, so a schedule created,
/// resumed, edited or skipped meanwhile would otherwise fire up to 15 minutes late. `notify_one`
/// stores a permit, so a wake that lands before the loop starts waiting is not lost.
static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

pub fn wake() {
    WAKE.notify_one();
}

pub fn spawn(db: Db, runtime: AgentRuntime, app: tauri::AppHandle) {
    // Idle integration sessions expire on their own fixed tick, independent of schedule timing:
    // the schedule wait can stretch to its ceiling without slowing expiry down.
    {
        let runtime = runtime.clone();
        tauri::async_runtime::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(15));
            loop {
                tick.tick().await;
                runtime.integrations().expire_idle().await;
            }
        });
    }
    tauri::async_runtime::spawn(async move {
        loop {
            let schedules = list(&db).unwrap_or_default();
            let anchored = crate::storage::now_ms();
            let wait = next_wait(anchored, &schedules);
            let woken = tokio::select! {
                _ = tokio::time::sleep(wait) => false,
                _ = WAKE.notified() => true,
            };
            let now = crate::storage::now_ms();
            // A wall clock that jumped past the requested wait (with the same 60 s grace the
            // fixed 15 s sleep used) means the clock skipped — sleep/resume or a manual change —
            // so missed work asks for one explicit catch-up instead of silently firing.
            let requested = i64::try_from(wait.as_millis()).unwrap_or(i64::MAX);
            let slept = !woken && now.saturating_sub(anchored).saturating_sub(requested) > 60_000;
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
                        crate::gated_toast(&app, "Helios AI catch-up available", "Scheduled work was missed while this computer slept. Open Scheduled work to run one catch-up or skip it.");
                    }
                    if !s.catch_up {
                        let _ = start(db.clone(), runtime.clone(), s.id, false, Some(app.clone())).await;
                    }
                }
            }
        }
    });
}

/// Wait until the earliest live schedule is due, bounded on both sides: the floor keeps due
/// work, catch-up marks and fresh edits responsive, and the ceiling bounds how long a resume or
/// an overdue schedule can go unnoticed when nothing is due. Paused schedules never anchor it.
pub fn next_wait(now_ms: i64, schedules: &[Schedule]) -> std::time::Duration {
    const FLOOR_MS: u64 = 15_000;
    const CEILING_MS: u64 = 15 * 60 * 1000;
    let earliest = schedules.iter().filter(|s| !s.paused).map(|s| s.next_at).min().unwrap_or(i64::MAX);
    let until_due = earliest.saturating_sub(now_ms).max(0) as u64;
    std::time::Duration::from_millis(until_due.clamp(FLOOR_MS, CEILING_MS))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schedule(id: &str, next_at: i64, paused: bool) -> Schedule {
        Schedule {
            id: id.into(),
            conversation_id: "c".into(),
            title: "Check".into(),
            prompt: "Read status".into(),
            interval_minutes: 1,
            next_at,
            paused,
            catch_up: false,
            owner_window: "main".into(),
        }
    }

    #[test]
    fn the_wait_anchors_to_the_earliest_live_schedule_within_bounds() {
        let now = 1_000_000;
        assert_eq!(next_wait(now, &[]), std::time::Duration::from_secs(15 * 60), "nothing live sleeps to the ceiling");
        assert_eq!(
            next_wait(now, &[schedule("due", now, false)]),
            std::time::Duration::from_secs(15),
            "due work wakes at the floor"
        );
        assert_eq!(
            next_wait(now, &[schedule("overdue", now - 5 * 60 * 1000, false)]),
            std::time::Duration::from_secs(15),
            "a clock jump lands on the floor so catch-up is marked promptly"
        );
        assert_eq!(
            next_wait(now, &[schedule("soon", now + 2 * 60 * 1000, false)]),
            std::time::Duration::from_secs(2 * 60)
        );
        assert_eq!(
            next_wait(now, &[schedule("far", now + 60 * 60 * 1000, false)]),
            std::time::Duration::from_secs(15 * 60),
            "distant schedules wait only to the ceiling"
        );
        assert_eq!(
            next_wait(now, &[schedule("paused", now - 1, true), schedule("live", now + 30 * 1000, false)]),
            std::time::Duration::from_secs(30),
            "paused schedules never gate the wait"
        );
    }
}
