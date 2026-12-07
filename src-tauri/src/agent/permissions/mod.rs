//! Human-in-the-loop approval state machine.
//!
//! The backend is the only authority on approvals. An approval is bound to one run, one tool call
//! and one validated parameter set (by hash); the frontend must echo the binding back when
//! deciding, so a button click can never authorise anything other than what was displayed. An
//! approval can be consumed exactly once, and rejected, expired or cancelled approvals can never
//! lead to execution.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::sync::oneshot;

use crate::error::AppError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Approve,
    Reject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalState {
    Pending,
    Approved,
    Rejected,
    Expired,
    Consumed,
    Cancelled,
}

impl ApprovalState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Expired => "expired",
            Self::Consumed => "consumed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ApprovalError {
    #[error("approval not found")]
    NotFound,
    #[error("approval is no longer pending ({0})")]
    NotPending(&'static str),
    #[error("approval has expired")]
    Expired,
    #[error("approval does not match the requested action")]
    BindingMismatch,
    #[error("approval was not granted ({0})")]
    NotGranted(&'static str),
}

impl From<ApprovalError> for AppError {
    fn from(e: ApprovalError) -> Self {
        AppError::Security(e.to_string())
    }
}

struct Entry {
    run_id: String,
    tool_call_id: String,
    params_hash: String,
    state: ApprovalState,
    expires_at_ms: i64,
    tx: Option<oneshot::Sender<Decision>>,
}

pub struct PendingApproval {
    pub id: String,
    pub expires_at_ms: i64,
    pub decision: oneshot::Receiver<Decision>,
}

pub struct ApprovalManager {
    ttl: Duration,
    entries: Mutex<HashMap<String, Entry>>,
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

impl ApprovalManager {
    pub fn new(ttl: Duration) -> Self {
        Self { ttl, entries: Mutex::new(HashMap::new()) }
    }

    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    /// Register a pending approval bound to (run, tool call, parameter hash).
    pub fn request(&self, run_id: &str, tool_call_id: &str, params_hash: &str) -> PendingApproval {
        let id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        let expires_at_ms = now_ms() + self.ttl.as_millis() as i64;
        self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(
            id.clone(),
            Entry {
                run_id: run_id.into(),
                tool_call_id: tool_call_id.into(),
                params_hash: params_hash.into(),
                state: ApprovalState::Pending,
                expires_at_ms,
                tx: Some(tx),
            },
        );
        PendingApproval { id, expires_at_ms, decision: rx }
    }

    /// Record the user's decision. The caller must echo the tool call id and parameter hash it
    /// was shown. Returns the resulting state.
    pub fn resolve(
        &self,
        approval_id: &str,
        tool_call_id: &str,
        params_hash: &str,
        decision: Decision,
    ) -> Result<ApprovalState, ApprovalError> {
        self.resolve_after(approval_id, tool_call_id, params_hash, decision, |_| Ok(()))
    }

    /// Commit the decision while its binding is locked, before waking the waiting action.
    pub fn resolve_after<E: From<ApprovalError>>(
        &self,
        approval_id: &str,
        tool_call_id: &str,
        params_hash: &str,
        decision: Decision,
        persist: impl FnOnce(ApprovalState) -> Result<(), E>,
    ) -> Result<ApprovalState, E> {
        let mut map = self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = map.get_mut(approval_id).ok_or(ApprovalError::NotFound)?;
        if entry.state != ApprovalState::Pending {
            return Err(ApprovalError::NotPending(entry.state.as_str()).into());
        }
        if now_ms() > entry.expires_at_ms {
            entry.state = ApprovalState::Expired;
            entry.tx = None;
            return Err(ApprovalError::Expired.into());
        }
        if entry.tool_call_id != tool_call_id || entry.params_hash != params_hash {
            return Err(ApprovalError::BindingMismatch.into());
        }
        let state = match decision {
            Decision::Approve => ApprovalState::Approved,
            Decision::Reject => ApprovalState::Rejected,
        };
        persist(state)?;
        entry.state = state;
        if let Some(tx) = entry.tx.take() {
            // The run may have been cancelled meanwhile; a closed receiver is not an error.
            let _ = tx.send(decision);
        }
        Ok(entry.state)
    }

    /// Spend an approved approval. Succeeds at most once, and only for the exact binding.
    pub fn consume(
        &self,
        approval_id: &str,
        run_id: &str,
        tool_call_id: &str,
        params_hash: &str,
    ) -> Result<(), ApprovalError> {
        let mut map = self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = map.get_mut(approval_id).ok_or(ApprovalError::NotFound)?;
        if entry.run_id != run_id || entry.tool_call_id != tool_call_id || entry.params_hash != params_hash {
            return Err(ApprovalError::BindingMismatch);
        }
        match entry.state {
            ApprovalState::Approved => {
                entry.state = ApprovalState::Consumed;
                Ok(())
            }
            other => Err(ApprovalError::NotGranted(other.as_str())),
        }
    }

    /// Mark a still-pending approval as expired (the run stopped waiting).
    pub fn expire(&self, approval_id: &str) {
        let mut map = self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(e) = map.get_mut(approval_id) {
            if e.state == ApprovalState::Pending {
                e.state = ApprovalState::Expired;
                e.tx = None;
            }
        }
    }

    /// Cancel one originating action without revoking its siblings.
    pub fn cancel(&self, approval_id: &str) {
        if let Some(entry) = self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_mut(approval_id)
        {
            if entry.state == ApprovalState::Pending {
                entry.state = ApprovalState::Cancelled;
                entry.tx = None;
            }
        }
    }

    /// Cancel every pending approval of a run (run cancelled or finished).
    pub fn cancel_run(&self, run_id: &str) -> Vec<String> {
        let mut cancelled = Vec::new();
        let mut map = self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for (id, e) in map.iter_mut().filter(|(_, e)| e.run_id == run_id) {
            if e.state == ApprovalState::Pending {
                e.state = ApprovalState::Cancelled;
                e.tx = None;
                cancelled.push(id.clone());
            }
        }
        cancelled
    }

    /// Drop finished entries of a run so the map does not grow without bound.
    pub fn forget_run(&self, run_id: &str) {
        self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|_, e| e.run_id != run_id);
    }

    pub fn run_id(&self, approval_id: &str) -> Option<String> {
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(approval_id)
            .map(|e| e.run_id.clone())
    }

    pub fn state(&self, approval_id: &str) -> Option<ApprovalState> {
        self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(approval_id).map(|e| e.state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mgr() -> ApprovalManager {
        ApprovalManager::new(Duration::from_secs(60))
    }

    #[tokio::test]
    async fn approve_then_consume_exactly_once() {
        let m = mgr();
        let p = m.request("run1", "call1", "hash1");
        assert_eq!(m.state(&p.id), Some(ApprovalState::Pending));
        assert_eq!(m.resolve(&p.id, "call1", "hash1", Decision::Approve), Ok(ApprovalState::Approved));
        assert_eq!(p.decision.await, Ok(Decision::Approve));

        assert!(m.consume(&p.id, "run1", "call1", "hash1").is_ok());
        assert_eq!(m.state(&p.id), Some(ApprovalState::Consumed));
        // A second execution attempt with the same approval must fail.
        assert_eq!(m.consume(&p.id, "run1", "call1", "hash1"), Err(ApprovalError::NotGranted("consumed")));
    }

    #[tokio::test]
    async fn rejected_approvals_can_never_be_consumed() {
        let m = mgr();
        let p = m.request("run1", "call1", "hash1");
        assert_eq!(m.resolve(&p.id, "call1", "hash1", Decision::Reject), Ok(ApprovalState::Rejected));
        assert_eq!(p.decision.await, Ok(Decision::Reject));
        assert_eq!(m.consume(&p.id, "run1", "call1", "hash1"), Err(ApprovalError::NotGranted("rejected")));
    }

    #[test]
    fn pending_approvals_cannot_be_consumed() {
        let m = mgr();
        let p = m.request("run1", "call1", "hash1");
        assert_eq!(m.consume(&p.id, "run1", "call1", "hash1"), Err(ApprovalError::NotGranted("pending")));
    }

    #[test]
    fn decision_must_match_the_displayed_binding() {
        let m = mgr();
        let p = m.request("run1", "call1", "hash1");
        assert_eq!(m.resolve(&p.id, "call1", "TAMPERED", Decision::Approve), Err(ApprovalError::BindingMismatch));
        assert_eq!(m.resolve(&p.id, "other-call", "hash1", Decision::Approve), Err(ApprovalError::BindingMismatch));
        assert_eq!(m.state(&p.id), Some(ApprovalState::Pending), "a failed binding check must not change state");
        assert_eq!(m.resolve("unknown", "call1", "hash1", Decision::Approve), Err(ApprovalError::NotFound));
    }

    #[test]
    fn consume_checks_the_run_and_parameters() {
        let m = mgr();
        let p = m.request("run1", "call1", "hash1");
        m.resolve(&p.id, "call1", "hash1", Decision::Approve).unwrap();
        assert_eq!(m.consume(&p.id, "run2", "call1", "hash1"), Err(ApprovalError::BindingMismatch));
        assert_eq!(m.consume(&p.id, "run1", "call1", "different-params"), Err(ApprovalError::BindingMismatch));
        assert!(m.consume(&p.id, "run1", "call1", "hash1").is_ok());
    }

    #[test]
    fn a_decision_can_only_be_made_once() {
        let m = mgr();
        let p = m.request("run1", "call1", "hash1");
        m.resolve(&p.id, "call1", "hash1", Decision::Reject).unwrap();
        assert_eq!(
            m.resolve(&p.id, "call1", "hash1", Decision::Approve),
            Err(ApprovalError::NotPending("rejected")),
            "a rejection cannot be flipped into an approval"
        );
    }

    #[tokio::test]
    async fn expired_approvals_never_execute() {
        let m = ApprovalManager::new(Duration::from_millis(20));
        let p = m.request("run1", "call1", "hash1");
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(m.resolve(&p.id, "call1", "hash1", Decision::Approve), Err(ApprovalError::Expired));
        assert_eq!(m.state(&p.id), Some(ApprovalState::Expired));
        assert_eq!(m.consume(&p.id, "run1", "call1", "hash1"), Err(ApprovalError::NotGranted("expired")));
        assert!(p.decision.await.is_err(), "the waiting run is released without a decision");
    }

    #[tokio::test]
    async fn cancelling_a_run_cancels_its_pending_approvals() {
        let m = mgr();
        let a = m.request("run1", "c1", "h1");
        let b = m.request("run1", "c2", "h2");
        let other = m.request("run2", "c3", "h3");
        assert_eq!(m.cancel_run("run1").len(), 2);
        assert_eq!(m.state(&a.id), Some(ApprovalState::Cancelled));
        assert_eq!(m.state(&other.id), Some(ApprovalState::Pending));
        assert!(a.decision.await.is_err());
        assert!(b.decision.await.is_err());
        assert_eq!(m.resolve(&a.id, "c1", "h1", Decision::Approve), Err(ApprovalError::NotPending("cancelled")));
    }

    #[test]
    fn forgetting_a_run_removes_its_entries() {
        let m = mgr();
        let p = m.request("run1", "c1", "h1");
        m.forget_run("run1");
        assert_eq!(m.state(&p.id), None);
    }
}
