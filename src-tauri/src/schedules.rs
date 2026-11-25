//! Durable, opt-in local work. A claim is committed before any execution can start.
pub mod executor;
use crate::{
    error::{AppError, AppResult},
    storage::Db,
};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    pub id: String,
    pub conversation_id: String,
    pub title: String,
    pub prompt: String,
    pub interval_minutes: u32,
    pub next_at: i64,
    pub paused: bool,
    pub catch_up: bool,
    pub(crate) owner_window: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleRun {
    pub id: String,
    pub schedule_id: String,
    pub conversation_id: String,
    pub status: String,
    pub created_at: i64,
}
pub fn list(db: &Db) -> AppResult<Vec<Schedule>> {
    db.with(|c| {
        let mut q = c.prepare("SELECT id, config_json FROM local_schedules ORDER BY id")?;
        let rows = q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(id, raw)| match serde_json::from_str::<Schedule>(&raw) {
                Ok(s) => Some(s),
                Err(_) => {
                    tracing::warn!(schedule_row = %id, "skipping unreadable schedule row");
                    None
                }
            })
            .collect())
    })
}
pub fn save(db: &Db, s: Schedule) -> AppResult<()> {
    db.with(|c| save_on(c, s))
}
pub fn save_on(c: &rusqlite::Connection, s: Schedule) -> AppResult<()> {
    if uuid::Uuid::parse_str(&s.id).is_err()
        || s.conversation_id.starts_with("temporary-")
        || s.title.trim().is_empty()
        || s.title.len() > 100
        || s.prompt.trim().is_empty()
        || s.prompt.len() > 16000
        || !(1..=525600).contains(&s.interval_minutes)
        || s.next_at < 0
        || !["main", "companion"].contains(&s.owner_window.as_str())
    {
        return Err(AppError::InvalidInput(
            "Choose a saved chat, title, prompt, future time and interval of 1–525600 minutes.".into(),
        ));
    }
    crate::storage::conversations::get(c, &s.conversation_id)?;
    if crate::storage::context::is_library(c, &s.conversation_id)? {
        return Err(AppError::Security("Project libraries cannot be scheduled.".into()));
    }
    let active:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM schedule_runs WHERE schedule_id=?1 AND status IN ('claimed','running','awaitingApproval'))",[&s.id],|r|r.get(0))?;
    if active {
        return Err(AppError::InvalidInput("Cancel the active schedule run before editing.".into()));
    }
    c.execute("INSERT INTO local_schedules VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET conversation_id=excluded.conversation_id,config_json=excluded.config_json",params![s.id,s.conversation_id,serde_json::to_string(&s)?])?;
    Ok(())
}
pub fn claim(db: &Db, id: &str, now: i64, catch_up: bool) -> AppResult<Option<(Schedule, ScheduleRun)>> {
    claim_for_job(db, id, now, catch_up, None)
}
pub(crate) fn claim_for_job(
    db: &Db,
    id: &str,
    now: i64,
    catch_up: bool,
    job: Option<&str>,
) -> AppResult<Option<(Schedule, ScheduleRun)>> {
    db.with(|c| {let tx=c.transaction()?;
 let raw:Option<String>=tx.query_row("SELECT config_json FROM local_schedules WHERE id=?1",[id],|r|r.get(0)).optional()?;
 let Some(raw)=raw else{return Ok(None)};let mut s:Schedule=serde_json::from_str(&raw)?;
 if s.paused || s.next_at>now || (s.catch_up && !catch_up) || (catch_up && !s.catch_up) {return Ok(None)}
 let active:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM schedule_runs WHERE schedule_id=?1 AND status IN ('claimed','running','awaitingApproval'))",[id],|r|r.get(0))?;
 if active {return Ok(None)}
 let run=ScheduleRun{id:uuid::Uuid::new_v4().to_string(),schedule_id:id.into(),conversation_id:s.conversation_id.clone(),status:"claimed".into(),created_at:now};
 let inserted=tx.execute("INSERT OR IGNORE INTO schedule_runs(id,schedule_id,conversation_id,due_at,status,created_at,job_id) VALUES(?1,?2,?3,?4,'claimed',?5,?6)",params![run.id,id,s.conversation_id,s.next_at,now,job])?;
 if inserted==0 {return Ok(None)}
 s.next_at=now.checked_add(i64::from(s.interval_minutes)*60_000).ok_or_else(||AppError::InvalidInput("Schedule time overflow.".into()))?;s.catch_up=false;
 tx.execute("UPDATE local_schedules SET config_json=?2 WHERE id=?1",params![id,serde_json::to_string(&s)?])?;tx.commit()?;Ok(Some((s,run))) })
}
pub fn cancel_on(c: &rusqlite::Connection, id: &str) -> AppResult<Vec<String>> {
    let updated = c.execute(
        "UPDATE local_schedules SET config_json=json_set(config_json,'$.paused',json('true')) WHERE id=?1",
        [id],
    )?;
    if updated == 0 {
        return Err(AppError::NotFound("Schedule no longer exists.".into()));
    }
    let mut q=c.prepare("SELECT job_id FROM schedule_runs WHERE schedule_id=?1 AND job_id IS NOT NULL AND status IN ('claimed','running','awaitingApproval')")?;
    let rows = q.query_map([id], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
    Ok(rows)
}
pub fn recover(db: &Db, now: i64) -> AppResult<()> {
    db.with(|c|{c.execute("UPDATE local_schedules SET config_json=json_set(config_json,'$.paused',json('true')) WHERE id IN (SELECT schedule_id FROM schedule_runs WHERE status IN ('claimed','running','awaitingApproval'))",[])?;c.execute("UPDATE schedule_runs SET status='interruptedInspect' WHERE status IN ('claimed','running','awaitingApproval')",[])?;Ok(())})?;
    for mut s in list(db)? {
        if !s.paused && s.next_at <= now {
            s.catch_up = true;
            save(db, s)?;
        }
    }
    Ok(())
}
pub fn history(db: &Db) -> AppResult<Vec<ScheduleRun>> {
    db.with(|c| {let mut q=c.prepare("SELECT id,schedule_id,conversation_id,status,created_at FROM schedule_runs WHERE status IN ('claimed','running','awaitingApproval') OR id IN (SELECT id FROM schedule_runs ORDER BY created_at DESC LIMIT 100) ORDER BY created_at DESC")?;
 let rows=q.query_map([],|r|Ok(ScheduleRun{id:r.get(0)?,schedule_id:r.get(1)?,conversation_id:r.get(2)?,status:r.get(3)?,created_at:r.get(4)?}))?.collect::<Result<Vec<_>,_>>()?;Ok(rows)})
}
pub fn status(db: &Db, id: &str, status: &str) -> AppResult<()> {
    db.with(|c|{if status.ends_with("Inspect"){c.execute("UPDATE local_schedules SET config_json=json_set(config_json,'$.paused',json('true')) WHERE id=(SELECT schedule_id FROM schedule_runs WHERE id=?1)",[id])?;}c.execute("UPDATE schedule_runs SET status=?2 WHERE id=?1",params![id,status])?;Ok(())})
}
pub fn delete_on(c: &rusqlite::Connection, id: &str) -> AppResult<()> {
    let active:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM schedule_runs WHERE schedule_id=?1 AND status IN ('claimed','running','awaitingApproval'))",[id],|r|r.get(0))?;
    if active {
        return Err(AppError::InvalidInput("Cancel the active schedule run before deleting.".into()));
    }
    c.execute("DELETE FROM local_schedules WHERE id=?1", [id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Db, Schedule) {
        let db = Db::open_in_memory().unwrap();
        let owner = db.with(|c| crate::storage::conversations::create(c, "schedule-chat", None, None, None)).unwrap();
        let s = Schedule {
            id: uuid::Uuid::new_v4().to_string(),
            conversation_id: owner.id,
            title: "Check".into(),
            prompt: "Read status".into(),
            interval_minutes: 1,
            next_at: 60_000,
            paused: false,
            catch_up: false,
            owner_window: "main".into(),
        };
        (db, s)
    }
    #[test]
    fn durable_claim_advances_past_all_misses_and_cannot_duplicate() {
        let (db, s) = fixture();
        save(&db, s.clone()).unwrap();
        assert!(claim(&db, &s.id, 60_000, false).unwrap().is_some());
        assert!(claim(&db, &s.id, 60_000, false).unwrap().is_none());
        assert_eq!(list(&db).unwrap()[0].next_at, 120_000);
    }
    #[test]
    fn downtime_requires_one_explicit_catch_up_and_pause_prevents_work() {
        let (db, mut s) = fixture();
        s.catch_up = true;
        save(&db, s.clone()).unwrap();
        assert!(claim(&db, &s.id, 600_000, false).unwrap().is_none());
        assert!(claim(&db, &s.id, 600_000, true).unwrap().is_some());
        assert!(claim(&db, &s.id, 600_000, true).unwrap().is_none());
        status(&db, &history(&db).unwrap()[0].id, "completed").unwrap();
        let mut s = list(&db).unwrap().remove(0);
        s.paused = true;
        save(&db, s.clone()).unwrap();
        assert!(claim(&db, &s.id, 1_000_000, false).unwrap().is_none());
    }
    #[test]
    fn temporary_and_unknown_owners_never_become_saved_schedules() {
        let (db, mut s) = fixture();
        s.conversation_id = "temporary-closed".into();
        assert!(save(&db, s.clone()).is_err());
        s.conversation_id = "missing".into();
        assert!(save(&db, s).is_err());
    }
    #[test]
    fn restart_marks_claim_uncertain_and_pauses_without_replay() {
        let (db, s) = fixture();
        save(&db, s.clone()).unwrap();
        claim(&db, &s.id, 60_000, false).unwrap().unwrap();
        recover(&db, 700_000).unwrap();
        assert!(list(&db).unwrap()[0].paused);
        assert_eq!(history(&db).unwrap()[0].status, "interruptedInspect");
        assert!(claim(&db, &s.id, 700_000, true).unwrap().is_none());
    }
    #[test]
    fn cancel_is_bound_to_exact_schedule_even_when_chats_are_shared() {
        let (db, a) = fixture();
        save(&db, a.clone()).unwrap();
        let mut b = a.clone();
        b.id = uuid::Uuid::new_v4().to_string();
        save(&db, b.clone()).unwrap();
        claim_for_job(&db, &a.id, 60_000, false, Some("backend-job-a")).unwrap().unwrap();
        assert!(db.with(|c| cancel_on(c, &b.id)).unwrap().is_empty());
        assert_eq!(db.with(|c| cancel_on(c, &a.id)).unwrap(), vec!["backend-job-a"]);
        assert!(claim(&db, &b.id, 60_000, false).unwrap().is_none());
    }
    #[test]
    fn one_unreadable_row_does_not_hide_valid_schedules() {
        let (db, s) = fixture();
        save(&db, s.clone()).unwrap();
        db.with(|c| {
            c.execute("INSERT INTO local_schedules VALUES(?1,?2,?3)", params!["bad", s.conversation_id, "{not json"])?;
            Ok(())
        })
        .unwrap();
        let listed = list(&db).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, s.id);
        assert!(!matches!(claim(&db, "bad", 60_000, false), Ok(Some(_))));
    }
}
