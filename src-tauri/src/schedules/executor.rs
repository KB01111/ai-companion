//! Executes only in the app/tray process, using backend-owned job proof and native Rig tools.
use super::*;
use crate::agent::runtime::lanes::{self, Candidate, LanePolicy, LaneScheduler, Retry, Running};
use crate::agent::{
    events::{AgentEvent, AgentEventPayload, EventSink},
    runtime::{jobs::CapabilityResult, AgentRuntime, StartRunRequest, UserMessageInput},
};
use crate::storage::run_queue;
use std::sync::Arc;

/// Shortest the executor loop ever sleeps, so due work, catch-up marks and fresh edits stay responsive.
const WAIT_FLOOR_MS: u64 = 15_000;

#[derive(Clone, Copy)]
enum TerminalOutcome {
    Completed,
    Cancelled,
    Failed,
}

struct Sink {
    db: Db,
    app: Option<tauri::AppHandle>,
    run: String,
    owner: String,
    done: tokio::sync::Notify,
    terminal: std::sync::Mutex<Option<TerminalOutcome>>,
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
            if let Err(e) = super::status(&self.db, &self.run, state) {
                tracing::warn!(run=%self.run, state, error=%e, "could not record schedule run status");
            }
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
                let outcome = match state {
                    "completed" => TerminalOutcome::Completed,
                    "cancelledInspect" => TerminalOutcome::Cancelled,
                    _ => TerminalOutcome::Failed,
                };
                *self.terminal.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(outcome);
                self.done.notify_one();
            }
        }
        if let Some(app) = &self.app {
            let observation = crate::shared_state::AgentObservation { owner_window: self.owner.clone(), event };
            crate::shared_state::emit_to_windows(app, observation);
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
    start_queued(db, runtime, id, catch_up, app, None).await
}

/// Settles a run-queue entry when the job ends in any way, including being dropped before it first runs.
struct QueueSettle {
    db: Db,
    entry: Option<String>,
    token: tokio_util::sync::CancellationToken,
    outcome: Option<TerminalOutcome>,
}
impl QueueSettle {
    /// A method call, not a field write: closures capture disjoint fields, so writing `outcome`
    /// directly would copy the field and drop this guard as soon as the closure returned.
    fn finish_as(&mut self, outcome: TerminalOutcome) {
        self.outcome = Some(outcome);
    }
}
impl Drop for QueueSettle {
    fn drop(&mut self) {
        let Some(entry) = self.entry.take() else { return };
        let state = match self.outcome {
            Some(TerminalOutcome::Completed) => "done",
            Some(TerminalOutcome::Cancelled) => "cancelled",
            Some(TerminalOutcome::Failed) => "failed",
            None if self.token.is_cancelled() => "cancelled",
            None => "failed",
        };
        if let Err(e) = self.db.with(|c| run_queue::finish(c, &entry, state, crate::storage::now_ms(), None)) {
            tracing::warn!(entry=%entry, error=%e, "could not settle run queue entry");
        }
        // A finished item frees a running slot: let the queue admit the next one without waiting.
        wake();
    }
}

async fn start_queued(
    db: Db,
    runtime: AgentRuntime,
    id: String,
    catch_up: bool,
    app: Option<tauri::AppHandle>,
    queue_entry: Option<String>,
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
    runtime
        .start_capability_job("scheduled-work", Some(schedule.conversation_id.clone()), observer, move |ctx| {
            // Created before the future first runs so a job cancelled at once still settles its queue entry.
            let mut settle =
                QueueSettle { db: db.clone(), entry: queue_entry, token: ctx.token.clone(), outcome: None };
            async move {
                let owned = ctx.clone();
                ctx.owned(async move {
                    let ctx = owned;
                    if ctx.token.is_cancelled() {
                        return Err(AppError::InvalidInput("Scheduled work cancelled before its claim.".into()));
                    }
                    let claimed = ctx
                        .blocking({
                            let db = db.clone();
                            let job = ctx.id().to_string();
                            move || claim_for_job(&db, &id, crate::storage::now_ms(), catch_up, Some(&job))
                        })
                        .await?;
                    let Some((s, run)) = claimed else {
                        settle.finish_as(TerminalOutcome::Completed);
                        return Ok(CapabilityResult::Connection { models: vec![] });
                    };
                    // Any failure after the claim must not leave the run 'claimed' (that blocks every future claim).
                    let outcome = async {
                        status(&db, &run.id, "running")?;
                        let sink = Arc::new(Sink {
                            db: db.clone(),
                            app,
                            run: run.id.clone(),
                            owner: s.owner_window.clone(),
                            done: tokio::sync::Notify::new(),
                            terminal: std::sync::Mutex::new(None),
                        });
                        let parent = db.with(|c| crate::storage::conversations::head(c, &s.conversation_id))?;
                        let request = StartRunRequest {
                            run_id: run.id.clone(),
                            conversation_id: s.conversation_id,
                            user_message: UserMessageInput {
                                id: uuid::Uuid::new_v4().to_string(),
                                parent_id: parent,
                                text: s.prompt,
                                parts: None,
                            },
                            assistant_message_id: uuid::Uuid::new_v4().to_string(),
                            frontend_tools: vec![],
                            context: vec![],
                        };
                        ctx.agent_turn(request, sink.clone(), &s.owner_window).await?;
                        let terminal = tokio::select! {
                            _=ctx.token.cancelled()=>{
                                child_runtime.cancel_run(&run.id);
                                status(&db,&run.id,"cancelledInspect")?;
                                TerminalOutcome::Cancelled
                            },
                            _=sink.done.notified()=>{
                                sink.terminal.lock().unwrap_or_else(std::sync::PoisonError::into_inner).unwrap_or(TerminalOutcome::Failed)
                            }
                        };
                        Ok::<TerminalOutcome, AppError>(terminal)
                    }
                    .await;
                    match outcome {
                        Err(e) => {
                            let _ = status(&db, &run.id, "failedInspect");
                            settle.finish_as(TerminalOutcome::Failed);
                            return Err(e);
                        }
                        Ok(terminal) => {
                            settle.finish_as(terminal);
                        }
                    }
                    Ok(CapabilityResult::Connection { models: vec![] })
                })
                .await
            }
        })
        .await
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
        let policy = LanePolicy::default();
        let mut scheduler = LaneScheduler::new();
        loop {
            let schedules = match list(&db) {
                Ok(v) => v,
                Err(e) => {
                    tracing::warn!(error=%e, "could not list schedules");
                    Vec::new()
                }
            };
            let anchored = crate::storage::now_ms();
            let mut wait = next_wait(anchored, &schedules);
            // Backing-off queue entries wake the loop at their own time, never later than the floor allows.
            if let Some(t) = db.with(|c| run_queue::list_active(c)).ok().and_then(|a| queued_wake(&a)) {
                let until = u64::try_from(t.saturating_sub(anchored)).unwrap_or(0).max(WAIT_FLOOR_MS);
                wait = wait.min(std::time::Duration::from_millis(until));
            }
            let woken = tokio::select! {
                _ = tokio::time::sleep(wait) => false,
                _ = WAKE.notified() => true,
            };
            let now = crate::storage::now_ms();
            // A wall clock that jumped past the requested wait (with the same 60 s grace the
            // fixed 15 s sleep used) means the clock skipped â€” sleep/resume or a manual change â€”
            // so missed work asks for one explicit catch-up instead of silently firing.
            let requested = i64::try_from(wait.as_millis()).unwrap_or(i64::MAX);
            let slept = !woken && now.saturating_sub(anchored).saturating_sub(requested) > 60_000;
            runtime.integrations().expire_idle().await;
            let schedules = match list(&db) {
                Ok(v) => v,
                Err(e) => {
                    tracing::warn!(error=%e, "could not list schedules");
                    Vec::new()
                }
            };
            {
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
                        enqueue_due(&db, &s, now, &policy);
                    }
                }
            }
            drain(&db, &runtime, &app, &mut scheduler, &policy).await;
        }
    });
}

/// Payload of a queued schedule start. Only an id: the live schedule is re-read at admission, so an
/// edit, pause or delete made while it waited always wins.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct QueuedSchedule {
    schedule_id: String,
}
const QUEUE_KIND: &str = "schedule";

fn enqueue_due(db: &Db, s: &Schedule, now: i64, policy: &LanePolicy) {
    let payload = match serde_json::to_string(&QueuedSchedule { schedule_id: s.id.clone() }) {
        Ok(p) => p,
        Err(_) => return,
    };
    // One entry per due occurrence: the claim advances `next_at`, so each occurrence enqueues once.
    let entry = run_queue::NewEntry {
        dedupe_key: format!("schedule:{}:{}", s.id, s.next_at),
        lane_id: s.conversation_id.clone(),
        kind: QUEUE_KIND.into(),
        priority: lanes::PRIORITY_SCHEDULED,
        payload_json: payload,
        not_before: now,
    };
    match db.with(|c| run_queue::enqueue(c, entry, now, policy.max_queued)) {
        Ok(run_queue::Enqueued::New(_) | run_queue::Enqueued::Duplicate) => {}
        Ok(run_queue::Enqueued::Full) => {
            tracing::warn!(schedule=%s.id, "run queue is full; scheduled start deferred until space frees")
        }
        Err(e) => tracing::warn!(schedule=%s.id, error=%e, "could not queue scheduled start"),
    }
}

/// Starts whatever the lane scheduler admits. Admission failures (busy chat, app-wide cap) back off
/// and retry; a start that keeps failing becomes an explicit catch-up so it is never silently lost.
async fn drain(
    db: &Db,
    runtime: &AgentRuntime,
    app: &tauri::AppHandle,
    scheduler: &mut LaneScheduler,
    policy: &LanePolicy,
) {
    let now = crate::storage::now_ms();
    let active = match db.with(|c| run_queue::list_active(c)) {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!(error=%e, "could not read the run queue");
            return;
        }
    };
    let running: Vec<Running> =
        active.iter().filter(|e| e.state == "running").map(|e| Running { lane_id: e.lane_id.clone() }).collect();
    let candidates: Vec<Candidate> = active
        .iter()
        .filter(|e| e.state == "queued")
        .map(|e| Candidate {
            id: e.id.clone(),
            lane_id: e.lane_id.clone(),
            priority: e.priority,
            not_before: e.not_before,
            created_at: e.created_at,
        })
        .collect();
    for id in scheduler.pick(policy, now, &running, &candidates) {
        let Some(entry) = active.iter().find(|e| e.id == id) else { continue };
        match db.with(|c| run_queue::mark_running(c, &id, now)) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) => {
                tracing::warn!(entry=%id, error=%e, "could not claim a queued start");
                continue;
            }
        }
        let attempts = entry.attempts.saturating_add(1);
        let settle = |state: &str, why: &str| {
            if let Err(e) = db.with(|c| run_queue::finish(c, &id, state, now, Some(why))) {
                tracing::warn!(entry=%id, error=%e, "could not settle run queue entry");
            }
        };
        let Ok(payload) = serde_json::from_str::<QueuedSchedule>(&entry.payload_json) else {
            settle("failed", "Queued start was unreadable.");
            continue;
        };
        let live = match list(db) {
            Ok(all) => all.into_iter().find(|s| s.id == payload.schedule_id),
            Err(e) => {
                tracing::warn!(entry=%id, schedule=%payload.schedule_id, error=%e, "could not read schedules while draining queue; will retry");
                if let Retry::At(not_before) = lanes::retry(policy, attempts, now) {
                    let _ = db.with(|c| run_queue::requeue(c, &id, not_before, now, &e.to_string()));
                } else {
                    settle("failed", "Could not read schedule configuration.");
                }
                continue;
            }
        };
        match live {
            None => {
                settle("cancelled", "Schedule no longer exists.");
                continue;
            }
            Some(s) if s.paused || s.catch_up => {
                settle("cancelled", "Schedule was paused or needs catch-up.");
                continue;
            }
            Some(_) => {}
        }
        match start_queued(
            db.clone(),
            runtime.clone(),
            payload.schedule_id.clone(),
            false,
            Some(app.clone()),
            Some(id.clone()),
        )
        .await
        {
            // The job now owns the entry and settles it when it ends.
            Ok(_) => {}
            Err(e) => match lanes::retry(policy, attempts, now) {
                Retry::At(not_before) => {
                    tracing::warn!(schedule=%payload.schedule_id, attempts, error=%e, "scheduled start was not admitted; will retry");
                    if let Err(e) = db.with(|c| run_queue::requeue(c, &id, not_before, now, &e.to_string())) {
                        tracing::warn!(entry=%id, error=%e, "could not requeue a scheduled start");
                    }
                }
                Retry::GiveUp => {
                    settle("failed", "Could not start after repeated attempts.");
                    mark_catch_up(runtime, &payload.schedule_id).await;
                    crate::gated_toast(app, "Helios AI scheduled work", "Scheduled work could not start because its chat stayed busy. Open Scheduled work to run it once or skip it.");
                }
            },
        }
    }
}

/// Turns an unstartable occurrence into the existing explicit catch-up, never a silent skip.
async fn mark_catch_up(runtime: &AgentRuntime, id: &str) {
    let id = id.to_string();
    let marked = runtime
        .profile_operation(move |c| {
            c.execute(
                "UPDATE local_schedules SET config_json=json_set(config_json,'$.catchUp',json('true')) WHERE id=?1",
                [id],
            )?;
            Ok(())
        })
        .await;
    if let Err(e) = marked {
        tracing::warn!(error=%e, "could not mark a schedule for catch-up");
    }
}

/// Wait until the earliest live schedule is due, bounded on both sides: the floor keeps due
/// work, catch-up marks and fresh edits responsive, and the ceiling bounds how long a resume or
/// an overdue schedule can go unnoticed when nothing is due. Paused schedules never anchor it.
pub fn next_wait(now_ms: i64, schedules: &[Schedule]) -> std::time::Duration {
    const CEILING_MS: u64 = 15 * 60 * 1000;
    let earliest = schedules.iter().filter(|s| !s.paused).map(|s| s.next_at).min().unwrap_or(i64::MAX);
    let until_due = earliest.saturating_sub(now_ms).max(0) as u64;
    std::time::Duration::from_millis(until_due.clamp(WAIT_FLOOR_MS, CEILING_MS))
}

/// When the earliest waiting queue entry becomes eligible, if any entry is waiting.
fn queued_wake(active: &[run_queue::QueueEntry]) -> Option<i64> {
    active.iter().filter(|e| e.state == "queued").map(|e| e.not_before).min()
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

    fn states(db: &Db) -> Vec<String> {
        db.with(|c| {
            let mut q = c.prepare("SELECT state FROM run_queue ORDER BY created_at, id")?;
            let rows = q.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .unwrap()
    }

    #[test]
    fn a_due_occurrence_is_queued_once_and_the_next_occurrence_is_a_new_entry() {
        let db = Db::open_in_memory().unwrap();
        let policy = LanePolicy::default();
        let s = schedule("s1", 1_000, false);
        enqueue_due(&db, &s, 1_000, &policy);
        enqueue_due(&db, &s, 1_015, &policy);
        assert_eq!(states(&db), vec!["queued"], "the same due time must not queue twice");
        enqueue_due(&db, &schedule("s1", 61_000, false), 61_000, &policy);
        assert_eq!(states(&db).len(), 2);
        let active = db.with(|c| run_queue::list_active(c)).unwrap();
        assert!(active
            .iter()
            .all(|e| e.lane_id == "c" && e.kind == "schedule" && e.priority == lanes::PRIORITY_SCHEDULED));
        assert_eq!(queued_wake(&active), Some(1_000));
    }

    #[test]
    fn a_full_queue_defers_instead_of_dropping_or_growing() {
        let db = Db::open_in_memory().unwrap();
        let policy = LanePolicy { max_queued: 2, ..LanePolicy::default() };
        for i in 0..4 {
            enqueue_due(&db, &schedule(&format!("s{i}"), 1_000, false), 1_000, &policy);
        }
        assert_eq!(states(&db).len(), 2);
    }

    #[test]
    fn the_settle_guard_records_how_the_job_ended() {
        let db = Db::open_in_memory().unwrap();
        let policy = LanePolicy::default();
        for i in 0..3 {
            enqueue_due(&db, &schedule(&format!("s{i}"), 1_000 + i, false), 1_000 + i, &policy);
        }
        let ids: Vec<String> = db.with(|c| run_queue::list_active(c)).unwrap().into_iter().map(|e| e.id).collect();
        for id in &ids {
            assert!(db.with(|c| run_queue::mark_running(c, id, 2_000)).unwrap());
        }
        let guard = |entry: &str, token: tokio_util::sync::CancellationToken| QueueSettle {
            db: db.clone(),
            entry: Some(entry.to_string()),
            token,
            outcome: None,
        };
        let mut finished = guard(&ids[0], tokio_util::sync::CancellationToken::new());
        finished.finish_as(TerminalOutcome::Completed);
        drop(finished);
        let failed = guard(&ids[1], tokio_util::sync::CancellationToken::new());
        drop(failed);
        let token = tokio_util::sync::CancellationToken::new();
        let cancelled = guard(&ids[2], token.clone());
        token.cancel();
        drop(cancelled);
        assert_eq!(states(&db), vec!["done", "failed", "cancelled"]);
    }

    /// Mirrors how `start_queued` hands the guard to its job: built in the closure, used inside nested
    /// async blocks. It must live until the job's future finishes, or be settled if that future is
    /// dropped without ever running (a job cancelled at once).
    #[tokio::test]
    async fn the_guard_outlives_the_closure_and_settles_when_the_job_never_starts() {
        let db = Db::open_in_memory().unwrap();
        let policy = LanePolicy::default();
        for i in 0..2 {
            enqueue_due(&db, &schedule(&format!("s{i}"), 1_000 + i, false), 1_000, &policy);
        }
        let ids: Vec<String> = db.with(|c| run_queue::list_active(c)).unwrap().into_iter().map(|e| e.id).collect();
        for id in &ids {
            assert!(db.with(|c| run_queue::mark_running(c, id, 2_000)).unwrap());
        }
        let job = |entry: String| {
            let mut settle = QueueSettle {
                db: db.clone(),
                entry: Some(entry),
                token: tokio_util::sync::CancellationToken::new(),
                outcome: None,
            };
            async move { settle.finish_as(TerminalOutcome::Completed) }
        };
        let finishing = job(ids[0].clone());
        assert_eq!(states(&db), vec!["running", "running"], "the closure returning must not settle the entry");
        finishing.await;
        assert_eq!(states(&db), vec!["done", "running"]);
        drop(job(ids[1].clone()));
        assert_eq!(states(&db), vec!["done", "failed"]);
    }

    #[test]
    fn a_restart_interrupts_started_work_but_keeps_waiting_work_queued() {
        let db = Db::open_in_memory().unwrap();
        let policy = LanePolicy::default();
        enqueue_due(&db, &schedule("s1", 1_000, false), 1_000, &policy);
        enqueue_due(&db, &schedule("s2", 1_001, false), 1_001, &policy);
        let first = db.with(|c| run_queue::list_active(c)).unwrap()[0].id.clone();
        assert!(db.with(|c| run_queue::mark_running(c, &first, 1_002)).unwrap());
        assert_eq!(db.with(|c| run_queue::recover(c, 2_000)).unwrap(), 1);
        assert_eq!(states(&db), vec!["interrupted", "queued"]);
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
