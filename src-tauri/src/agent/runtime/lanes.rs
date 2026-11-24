//! Run-lane admission policy: which queued work may start now.
//!
//! A *lane* is one conversation (later: one task/thread). Work inside a lane is strictly ordered and
//! only one item per lane runs at a time, which keeps the "one operation per conversation" rule.
//! Across lanes the scheduler enforces a global running cap, priority classes and round-robin
//! fairness. It is pure: no clock, no I/O and no database, so every rule here is unit-tested, and the
//! caller owns persistence (`storage::run_queue`) and the actual start.
use std::collections::HashMap;

/// Interactive work is never gated by this scheduler; the constant exists so callers share one scale.
pub const PRIORITY_INTERACTIVE: u8 = 0;
pub const PRIORITY_SCHEDULED: u8 = 1;
pub const PRIORITY_BACKGROUND: u8 = 2;

/// Fairness history is bounded so a long-lived app cannot grow it without limit.
const MAX_LANE_HISTORY: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LanePolicy {
    /// Scheduler-managed work allowed to run at once. Keep this below the runtime's global run cap so
    /// scheduled work can never take every slot from the user.
    pub max_running: usize,
    /// Queued items held before new work is refused rather than silently dropped.
    pub max_queued: usize,
    /// Failed admissions tolerated before the item is abandoned and reported.
    pub max_attempts: u32,
    pub backoff_base_ms: i64,
    pub backoff_max_ms: i64,
}

impl Default for LanePolicy {
    fn default() -> Self {
        Self { max_running: 4, max_queued: 64, max_attempts: 8, backoff_base_ms: 15_000, backoff_max_ms: 15 * 60_000 }
    }
}

/// A queued item as the scheduler sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub id: String,
    pub lane_id: String,
    pub priority: u8,
    pub not_before: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub lane_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retry {
    /// Try again no earlier than this wall-clock time.
    At(i64),
    GiveUp,
}

#[derive(Debug, Default)]
pub struct LaneScheduler {
    /// Admission sequence number of each lane's most recent admission; lanes never admitted rank first.
    last_admitted: HashMap<String, u64>,
    sequence: u64,
}

impl LaneScheduler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ids to start now, in start order. Never exceeds the running cap, never starts a lane that is
    /// already running, never reorders items inside a lane, and ranks lanes by priority, then by who
    /// has waited longest since their last admission, then by age.
    pub fn pick(&mut self, policy: &LanePolicy, now: i64, running: &[Running], queued: &[Candidate]) -> Vec<String> {
        let slots = policy.max_running.saturating_sub(running.len());
        if slots == 0 || queued.is_empty() {
            return Vec::new();
        }
        // The head of a lane is its highest-priority, then oldest item. Later items wait behind it even
        // while it is backing off: per-lane order is a guarantee, not a hint.
        let mut heads: HashMap<&str, &Candidate> = HashMap::new();
        for item in queued {
            match heads.get(item.lane_id.as_str()) {
                Some(head)
                    if (head.priority, head.created_at, &head.id) <= (item.priority, item.created_at, &item.id) => {}
                _ => {
                    heads.insert(item.lane_id.as_str(), item);
                }
            }
        }
        let mut ready: Vec<&Candidate> = heads
            .into_values()
            .filter(|c| c.not_before <= now && !running.iter().any(|r| r.lane_id == c.lane_id))
            .collect();
        ready.sort_by_key(|c| {
            (c.priority, self.last_admitted.get(&c.lane_id).copied().unwrap_or(0), c.created_at, c.id.clone())
        });
        let chosen: Vec<&Candidate> = ready.into_iter().take(slots).collect();
        for item in &chosen {
            self.sequence += 1;
            self.last_admitted.insert(item.lane_id.clone(), self.sequence);
        }
        self.trim_history();
        chosen.into_iter().map(|c| c.id.clone()).collect()
    }

    fn trim_history(&mut self) {
        if self.last_admitted.len() <= MAX_LANE_HISTORY {
            return;
        }
        let mut by_age: Vec<(u64, String)> = self.last_admitted.iter().map(|(k, v)| (*v, k.clone())).collect();
        by_age.sort();
        for (_, lane) in by_age.into_iter().take(self.last_admitted.len() - MAX_LANE_HISTORY / 2) {
            self.last_admitted.remove(&lane);
        }
    }
}

/// Exponential backoff for an item whose admission just failed `attempts` times (1 = first failure).
pub fn retry(policy: &LanePolicy, attempts: u32, now: i64) -> Retry {
    if attempts >= policy.max_attempts {
        return Retry::GiveUp;
    }
    let shift = attempts.saturating_sub(1).min(20);
    let delay = policy.backoff_base_ms.saturating_mul(1i64 << shift).min(policy.backoff_max_ms);
    Retry::At(now.saturating_add(delay))
}

/// Earliest time any queued item becomes eligible, so a loop can sleep exactly until then.
pub fn earliest_eligible(queued: &[Candidate]) -> Option<i64> {
    queued.iter().map(|c| c.not_before).min()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, lane: &str, priority: u8, created_at: i64) -> Candidate {
        Candidate { id: id.into(), lane_id: lane.into(), priority, not_before: 0, created_at }
    }
    fn lane(l: &str) -> Running {
        Running { lane_id: l.into() }
    }
    fn policy(max_running: usize) -> LanePolicy {
        LanePolicy { max_running, ..LanePolicy::default() }
    }

    #[test]
    fn never_exceeds_the_running_cap_counting_work_already_running() {
        let mut s = LaneScheduler::new();
        let queued: Vec<_> = (0..6).map(|i| item(&format!("q{i}"), &format!("l{i}"), 1, i)).collect();
        assert_eq!(s.pick(&policy(4), 100, &[], &queued).len(), 4);
        assert_eq!(s.pick(&policy(4), 100, &[lane("a"), lane("b"), lane("c")], &queued).len(), 1);
        assert!(s.pick(&policy(4), 100, &[lane("a"), lane("b"), lane("c"), lane("d")], &queued).is_empty());
        assert!(s.pick(&policy(0), 100, &[], &queued).is_empty());
    }

    #[test]
    fn one_item_per_lane_and_never_a_lane_that_is_already_running() {
        let mut s = LaneScheduler::new();
        let queued = vec![item("a1", "a", 1, 1), item("a2", "a", 1, 2), item("b1", "b", 1, 3)];
        assert_eq!(s.pick(&policy(8), 10, &[], &queued), vec!["a1", "b1"]);
        assert_eq!(s.pick(&policy(8), 10, &[lane("a")], &queued), vec!["b1"]);
    }

    #[test]
    fn items_inside_a_lane_keep_order_even_when_the_head_is_backing_off() {
        let mut s = LaneScheduler::new();
        let mut head = item("a1", "a", 1, 1);
        head.not_before = 1_000;
        let queued = vec![head, item("a2", "a", 1, 2)];
        assert!(s.pick(&policy(4), 500, &[], &queued).is_empty(), "a2 must not jump the backing-off a1");
        assert_eq!(s.pick(&policy(4), 1_000, &[], &queued), vec!["a1"]);
    }

    #[test]
    fn a_higher_priority_item_becomes_its_lane_head() {
        let mut s = LaneScheduler::new();
        let queued = vec![
            item("old-background", "a", PRIORITY_BACKGROUND, 1),
            item("new-scheduled", "a", PRIORITY_SCHEDULED, 9),
        ];
        assert_eq!(s.pick(&policy(4), 10, &[], &queued), vec!["new-scheduled"]);
    }

    #[test]
    fn priority_classes_win_across_lanes_when_slots_are_scarce() {
        let mut s = LaneScheduler::new();
        let queued = vec![item("bg", "a", PRIORITY_BACKGROUND, 1), item("sch", "b", PRIORITY_SCHEDULED, 5)];
        assert_eq!(s.pick(&policy(1), 10, &[], &queued), vec!["sch"]);
    }

    #[test]
    fn items_not_yet_eligible_are_skipped() {
        let mut s = LaneScheduler::new();
        let mut later = item("later", "a", 1, 1);
        later.not_before = 50;
        let queued = vec![later, item("now", "b", 1, 2)];
        assert_eq!(s.pick(&policy(4), 10, &[], &queued), vec!["now"]);
    }

    #[test]
    fn a_lane_that_keeps_requeueing_cannot_starve_the_others() {
        let mut s = LaneScheduler::new();
        let p = policy(1);
        let mut admitted = Vec::new();
        // Lane "busy" always has the oldest item; "b" and "c" wait with newer ones.
        for round in 0..6 {
            let queued =
                vec![item(&format!("busy{round}"), "busy", 1, 0), item("b1", "b", 1, 10), item("c1", "c", 1, 11)];
            let queued: Vec<_> = queued.into_iter().filter(|c| !admitted.contains(&c.id)).collect();
            let picked = s.pick(&p, 100, &[], &queued);
            admitted.extend(picked);
        }
        assert!(admitted.contains(&"b1".to_string()) && admitted.contains(&"c1".to_string()), "{admitted:?}");
        let first_b = admitted.iter().position(|i| i == "b1").unwrap();
        assert!(first_b <= 2, "b waited too long: {admitted:?}");
    }

    #[test]
    fn equal_lanes_alternate_instead_of_repeating_the_oldest() {
        let mut s = LaneScheduler::new();
        let queued = vec![item("a1", "a", 1, 1), item("b1", "b", 1, 2)];
        assert_eq!(s.pick(&policy(1), 10, &[], &queued), vec!["a1"]);
        assert_eq!(s.pick(&policy(1), 10, &[], &queued), vec!["b1"]);
        assert_eq!(s.pick(&policy(1), 10, &[], &queued), vec!["a1"]);
    }

    #[test]
    fn backoff_doubles_is_capped_and_gives_up() {
        let p = LanePolicy { max_attempts: 4, backoff_base_ms: 1_000, backoff_max_ms: 3_500, ..LanePolicy::default() };
        assert_eq!(retry(&p, 1, 100), Retry::At(1_100));
        assert_eq!(retry(&p, 2, 100), Retry::At(2_100));
        assert_eq!(retry(&p, 3, 100), Retry::At(3_600), "capped at the maximum delay");
        assert_eq!(retry(&p, 4, 100), Retry::GiveUp);
        assert_eq!(retry(&LanePolicy::default(), u32::MAX - 1, i64::MAX), Retry::GiveUp, "no overflow");
        let wide = LanePolicy { max_attempts: u32::MAX, ..LanePolicy::default() };
        assert!(matches!(retry(&wide, 4_000_000, i64::MAX), Retry::At(t) if t == i64::MAX), "saturates, never panics");
    }

    #[test]
    fn earliest_eligible_reports_the_soonest_not_before() {
        let mut a = item("a", "a", 1, 1);
        a.not_before = 90;
        let mut b = item("b", "b", 1, 2);
        b.not_before = 40;
        assert_eq!(earliest_eligible(&[a, b]), Some(40));
        assert_eq!(earliest_eligible(&[]), None);
    }

    #[test]
    fn fairness_history_stays_bounded() {
        let mut s = LaneScheduler::new();
        for i in 0..(MAX_LANE_HISTORY + 50) {
            let queued = vec![item(&format!("i{i}"), &format!("lane{i}"), 1, i as i64)];
            assert_eq!(s.pick(&policy(1), 10, &[], &queued).len(), 1);
        }
        assert!(s.last_admitted.len() <= MAX_LANE_HISTORY);
    }
}
