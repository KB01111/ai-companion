//! The agent runtime: runs a conversation turn to completion, independent of any UI.
//!
//! The model loop itself is Rig's: [`rig_agent`] streams a completion, validates and dispatches the
//! tool calls the model emits, feeds results back, and repeats until the model is done. This
//! module wraps one such Rig run with what Rig deliberately leaves to the host:
//!
//! * **Tools** are exposed to Rig as `DynamicTool`s whose bodies go through our two-phase
//!   (prepare → approve → execute) pipeline, so a human decision gates every sensitive call.
//! * **Events** from Rig's stream (and from the tool bodies) are translated into the app's
//!   versioned [`AgentEvent`] protocol.
//! * **Persistence** of the user message, assistant checkpoints, run state and the audit trail.
//! * **Cancellation, retries and shutdown.**
//!
//! A run keeps going, and persists its result, when the window is hidden or reloaded.

pub mod context_budget;
mod external;
pub mod frontend;
pub mod history;
pub mod jobs;
pub mod observation;
#[cfg(all(test, windows))]
mod pdf_tests;
pub mod reasoning;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use rig_agent::{
    agent::{
        AgentBuilder, AgentHook, CompletionCallAction, CompletionCallEvent, DispatchAction, DispatchEvent, HookContext,
        MultiTurnStreamItem,
    },
    run::{patch::RequestPatch, PromptError},
    tool::{DynamicTool, ToolExecutionError, ToolOutput},
};
use rig_core::{
    completion::FinishReason as RigFinish,
    message::{AssistantContent, Message, ToolName},
    operation::Completion,
    streaming::{Item, StreamEvent},
    DynModel,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use specta::Type;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

pub use self::external::{
    HarnessOutcome, HarnessOutcomeKind, HarnessRunInfo, HarnessToolCall, HarnessToolResult, HarnessToolSpec,
    HarnessTurn,
};
use self::frontend::{ContextItem, FrontendToolOutcome, FrontendToolSpec};
use super::{
    events::{AgentEvent, AgentEventPayload, EventSink, ToolFailureKind, PROTOCOL_VERSION},
    permissions::{ApprovalError, ApprovalManager, ApprovalState, Decision},
    providers::{
        endpoint_overrides,
        guard::{GuardConfig, GuardError, ProviderGuard, ProviderHealth},
        ProviderError, ProviderErrorKind, ProviderHandle, ProviderId,
    },
    tools::{Gate, Prepared, Tool, ToolContext, ToolError, ToolRegistry},
};
use crate::{
    error::{AppError, AppResult},
    security::{
        paths::Workspace,
        redact::redact,
        secrets::{provider_account, SecretStore},
    },
    storage::{
        audit, conversations, kv, messages,
        models::{MessagePart, MessageRole, MessageStatus, ModelSettings, StoredMessage, Usage},
        now_ms, Db,
    },
};

pub type Observer = Arc<dyn Fn(&AgentEvent) + Send + Sync>;

#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    /// Maximum model round-trips (tool loops) in one run.
    pub max_steps: usize,
    /// Abort a stream that produces nothing for this long (not counted while a tool is running).
    pub idle_timeout: Duration,
    pub approval_ttl: Duration,
    /// Retries for transient failures that occur before any output was produced.
    pub max_retries: u32,
    pub retry_base_delay: Duration,
    /// Circuit breaker and rate limiter in front of each provider (tokio-prompt-orchestrator).
    pub guard: GuardConfig,
}

#[cfg(test)]
mod cancellation_tests {
    use super::*;
    use std::future::Future;

    #[tokio::test]
    async fn busy_conversation_rejects_before_persistence_without_cancelling_owner() {
        let db = Db::open_in_memory().unwrap();
        let rt = AgentRuntime::new(
            db.clone(),
            Arc::new(crate::security::secrets::MemoryStore::default()),
            Arc::new(ToolRegistry::builtin()),
            None,
            RuntimeConfig::default(),
        );
        let token = CancellationToken::new();
        rt.inner.runs.lock().unwrap().insert(
            "owner".into(),
            ActiveRun {
                conversation_id: "busy".into(),
                token: token.clone(),
                persistence_error: Arc::new(Mutex::new(None)),
            },
        );
        let request = |conversation_id: &str| StartRunRequest {
            run_id: "second".into(),
            conversation_id: conversation_id.into(),
            user_message: UserMessageInput { parts: None, id: "u".into(), parent_id: None, text: "hello".into() },
            assistant_message_id: "a".into(),
            frontend_tools: vec![],
            context: vec![],
        };
        let result = rt.start_run(request("busy"), Arc::new(super::super::events::VecSink::default())).await;
        assert!(result.unwrap_err().to_string().contains("already responding"));
        assert!(!token.is_cancelled());
        assert_eq!(
            db.with(|c| Ok(c.query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0))?)).unwrap(),
            0
        );
        assert!(matches!(
            rt.start_run(request("independent"), Arc::new(super::super::events::VecSink::default())).await,
            Err(AppError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn exit_deadline_cannot_miss_finalization_published_between_observations() {
        let rt = AgentRuntime::new(
            Db::open_in_memory().unwrap(),
            Arc::new(crate::security::secrets::MemoryStore::default()),
            Arc::new(ToolRegistry::builtin()),
            None,
            RuntimeConfig::default(),
        );
        rt.inner.runs.lock().unwrap().insert(
            "r1".into(),
            ActiveRun {
                conversation_id: "c1".into(),
                token: CancellationToken::new(),
                persistence_error: Arc::new(Mutex::new(None)),
            },
        );
        let inner = rt.inner.clone();
        *rt.inner.exit_observed.lock().unwrap() = Some(Box::new(move || {
            assert!(inner.stopping.load(Ordering::SeqCst));
            let pending = PendingSave {
                result: UnsavedRun {
                    run_id: "r1".into(),
                    error: "disk full".into(),
                    message: StoredMessage {
                        id: "a1".into(),
                        conversation_id: "c1".into(),
                        parent_id: None,
                        role: MessageRole::Assistant,
                        parts: vec![MessagePart::Text { text: "only final answer".into() }],
                        status: MessageStatus::Complete,
                        stop_reason: Some("stop".into()),
                        provider: None,
                        model: None,
                        usage: None,
                        error: None,
                        created_at: 0,
                    },
                },
                run_status: "completed".into(),
                user_text: "hi".into(),
            };
            inner
                .db
                .with(|c| {
                    conversations::create(c, "c1", None, None, None)?;
                    messages::upsert(c, &pending.result.message)?;
                    audit::run_started(c, "r1", "c1", "a1", "openai", "test")?;
                    c.execute_batch(
                        "CREATE TRIGGER fail_final BEFORE UPDATE ON runs BEGIN SELECT RAISE(FAIL, 'disk full'); END;",
                    )?;
                    Ok(())
                })
                .unwrap();
            std::thread::spawn(move || {
                let executor = tokio::runtime::Runtime::new().unwrap();
                assert!(executor.block_on(retain_final(&inner, pending)).is_err());
                inner.runs.lock().unwrap().remove("r1");
            })
            .join()
            .unwrap();
        }));
        let started = Instant::now();
        let result = rt.prepare_exit().await;
        assert!(started.elapsed() >= Duration::from_secs(3), "exercise the shutdown deadline");
        assert!(result.is_err(), "exit must refuse an answer published between lifecycle observations");
        assert_eq!(rt.unsaved_runs().len(), 1);
        assert!(!rt.inner.stopping.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn dropping_frontend_during_blocked_post_action_audit_preserves_uncertainty() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            conversations::create(c, "c1", None, None, None)?;
            audit::run_started(c, "r1", "c1", "a1", "openai", "test")?;
            c.execute("INSERT INTO messages(id, conversation_id, role, created_at) VALUES ('u1', 'c1', 'user', 0)", [])?;
            c.execute_batch("CREATE TRIGGER fail_frontend_result BEFORE INSERT ON audit_log WHEN NEW.kind = 'frontend_tool.completed' BEGIN SELECT RAISE(FAIL, 'disk full'); END;")?;
            Ok(())
        }).unwrap();
        let rt = AgentRuntime::new(
            db.clone(),
            Arc::new(crate::security::secrets::MemoryStore::default()),
            Arc::new(ToolRegistry::builtin()),
            None,
            RuntimeConfig::default(),
        );
        let shared = RunShared {
            db: db.clone(),
            inner: rt.inner.clone(),
            sink: Arc::new(super::super::events::VecSink::default()),
            run_id: "r1".into(),
            conversation_id: "c1".into(),
            assistant_id: "a1".into(),
            user_id: "u1".into(),
            provider: "openai".into(),
            model_name: "test".into(),
            workspace: None,
            workspace_access: Arc::new(tokio::sync::RwLock::new(0)),
            workspace_generation: 0,
            token: CancellationToken::new(),
            persistence_error: Arc::new(Mutex::new(None)),
            tool_active: Arc::new(AtomicUsize::new(0)),
            native_work: Mutex::new(Vec::new()),
            image_work: tokio::sync::Mutex::new(()),
            state: Mutex::new(RunState { current_call: Some("call_ui".into()), ..Default::default() }),
        };
        let mut action = Box::pin(shared.run_frontend_tool("app_set_theme", json!({"theme":"light"})));
        // Poll the real future until dispatch, keeping ownership here rather than in the scheduler.
        tokio::time::timeout(
            Duration::from_secs(2),
            futures_util::future::poll_fn(|cx| {
                let polled = action.as_mut().poll(cx);
                assert!(
                    polled.is_pending(),
                    "unexpected action completion: {polled:?}; {:?}",
                    shared.persistence_error.lock().unwrap()
                );
                if rt.inner.frontend_waiters.lock().unwrap().is_empty() {
                    std::task::Poll::Pending
                } else {
                    std::task::Poll::Ready(())
                }
            }),
        )
        .await
        .unwrap();
        let (locked_tx, locked_rx) = oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let held = db.clone();
        let blocker = std::thread::spawn(move || {
            held.with(|_| {
                let _ = locked_tx.send(());
                release_rx.recv().unwrap();
                Ok(())
            })
        });
        locked_rx.await.unwrap();
        rt.submit_frontend_result(
            "r1",
            "call_ui",
            FrontendToolOutcome { ok: true, value: Some(json!({"theme":"light"})), error: None },
        )
        .unwrap();
        // The outcome is ready: this poll necessarily reaches the blocked post-action Db::call.
        assert!(futures_util::poll!(action.as_mut()).is_pending());
        shared.token.cancel();
        drop(action);
        let warning = shared.persistence_error.lock().unwrap().clone();
        release_tx.send(()).unwrap();
        blocker.join().unwrap().unwrap();
        assert!(
            warning.is_some_and(|s| s.contains("may have completed") && s.contains("Do not repeat")),
            "dropping the audit continuation must retain uncertain outcome"
        );
    }

    #[tokio::test]
    async fn data_changes_require_idle_saved_runtime_and_seal_new_starts() {
        let db = Db::open_in_memory().unwrap();
        let rt = AgentRuntime::new(
            db,
            Arc::new(crate::security::secrets::MemoryStore::default()),
            Arc::new(ToolRegistry::builtin()),
            None,
            RuntimeConfig::default(),
        );
        rt.inner.runs.lock().unwrap().insert(
            "run".into(),
            ActiveRun {
                conversation_id: "c".into(),
                token: CancellationToken::new(),
                persistence_error: Arc::new(Mutex::new(None)),
            },
        );
        assert!(rt.prepare_data_change().await.is_err());
        assert!(!rt.inner.stopping.load(Ordering::SeqCst));
        rt.inner.runs.lock().unwrap().clear();
        rt.prepare_data_change().await.unwrap();
        assert!(rt.inner.stopping.load(Ordering::SeqCst));
        assert!(rt.prepare_data_change().await.is_err());
        rt.resume_after_failed_exit();
        assert!(!rt.inner.stopping.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn branch_navigation_cannot_change_an_active_runs_ancestry() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            conversations::create(c, "c", None, None, None)?;
            c.execute("INSERT INTO messages(id,conversation_id,role,created_at) VALUES('head','c','user',1)", [])?;
            conversations::set_head(c, "c", "head")?;
            Ok(())
        })
        .unwrap();
        let rt = AgentRuntime::new(
            db.clone(),
            Arc::new(crate::security::secrets::MemoryStore::default()),
            Arc::new(ToolRegistry::builtin()),
            None,
            RuntimeConfig::default(),
        );
        rt.inner.runs.lock().unwrap().insert(
            "run".into(),
            ActiveRun {
                conversation_id: "c".into(),
                token: CancellationToken::new(),
                persistence_error: Arc::new(Mutex::new(None)),
            },
        );
        assert!(rt.select_branch("c".into(), "head".into()).await.is_err());
        assert!(rt.fork_conversation("c".into(), "head".into()).await.is_err());
        rt.inner.runs.lock().unwrap().clear();
        rt.select_branch("c".into(), "head".into()).await.unwrap();
        assert!(rt.fork_conversation("c".into(), "head".into()).await.is_ok());
    }

    #[tokio::test]
    async fn failed_final_save_and_publication_hold_admission_until_the_answer_is_pending() {
        let db = Db::open_in_memory().unwrap();
        let message = StoredMessage {
            id: "a1".into(),
            conversation_id: "c1".into(),
            parent_id: None,
            role: MessageRole::Assistant,
            parts: vec![MessagePart::Text { text: "retained".into() }],
            status: MessageStatus::Complete,
            stop_reason: Some("stop".into()),
            provider: None,
            model: None,
            usage: None,
            error: None,
            created_at: 0,
        };
        db.with(|c| {
            conversations::create(c, "c1", None, None, None)?;
            messages::upsert(c, &message)?;
            audit::run_started(c, "r1", "c1", "a1", "openai", "test")?;
            c.execute_batch(
                "CREATE TRIGGER fail_final BEFORE UPDATE ON runs BEGIN SELECT RAISE(FAIL, 'disk full'); END;",
            )?;
            Ok(())
        })
        .unwrap();
        let rt = AgentRuntime::new(
            db.clone(),
            Arc::new(crate::security::secrets::MemoryStore::default()),
            Arc::new(ToolRegistry::builtin()),
            None,
            RuntimeConfig::default(),
        );
        let pending = PendingSave {
            result: UnsavedRun { run_id: "r1".into(), message, error: String::new() },
            run_status: "completed".into(),
            user_text: "hi".into(),
        };
        let (locked_tx, locked_rx) = oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let held_db = db.clone();
        let blocker = std::thread::spawn(move || {
            held_db.with(|_| {
                let _ = locked_tx.send(());
                release_rx.recv().unwrap();
                Ok(())
            })
        });
        locked_rx.await.unwrap();
        let (started_tx, started_rx) = oneshot::channel();
        let inner = rt.inner.clone();
        let finalizer = tokio::spawn(async move {
            let _ = started_tx.send(());
            retain_final(&inner, pending).await
        });
        // The single-thread test executor polls finalization to its blocked DB await first.
        started_rx.await.unwrap();
        let admission_is_held = rt.inner.lifecycle.try_lock().is_err();
        let next_runtime = rt.clone();
        let next = tokio::spawn(async move {
            next_runtime
                .start_run(
                    StartRunRequest {
                        run_id: "r2".into(),
                        conversation_id: "c1".into(),
                        user_message: UserMessageInput {
                            parts: None,
                            id: "u2".into(),
                            parent_id: Some("a1".into()),
                            text: "next".into(),
                        },
                        assistant_message_id: "a2".into(),
                        frontend_tools: vec![],
                        context: vec![],
                    },
                    Arc::new(super::super::events::VecSink::default()),
                )
                .await
        });
        tokio::task::yield_now().await;
        release_tx.send(()).unwrap();
        blocker.join().unwrap().unwrap();
        assert!(finalizer.await.unwrap().is_err());
        let refused = next.await.unwrap().unwrap_err();
        assert!(admission_is_held, "final save and publication must exclude admission while SQLite is blocked");
        assert!(refused.to_string().contains("Answer not saved"), "{refused}");
        assert_eq!(rt.unsaved_runs().len(), 1);
        assert!(db.with(|c| messages::get(c, "u2")).unwrap().is_none());
    }

    #[test]
    fn expired_or_unrelated_early_cancels_do_not_cancel_a_new_run() {
        let rt = AgentRuntime::new(
            Db::open_in_memory().unwrap(),
            Arc::new(crate::security::secrets::MemoryStore::default()),
            Arc::new(ToolRegistry::builtin()),
            None,
            RuntimeConfig::default(),
        );
        rt.inner.early_cancels.lock().unwrap().push_back(("expired".into(), Instant::now() - Duration::from_secs(61)));
        assert!(!rt.take_early_cancel("new"));
        rt.cancel_run("other");
        assert!(!rt.take_early_cancel("new"));
        assert!(rt.take_early_cancel("other"));
        assert!(!rt.take_early_cancel("other"));
        rt.inner.early_cancels.lock().unwrap().push_back(("expired".into(), Instant::now() - Duration::from_secs(61)));
        assert!(!rt.take_early_cancel("expired"));
    }
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            max_steps: 8,
            idle_timeout: Duration::from_secs(120),
            approval_ttl: Duration::from_secs(300),
            max_retries: 2,
            retry_base_delay: Duration::from_millis(800),
            guard: GuardConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UserMessageInput {
    pub id: String,
    pub parent_id: Option<String>,
    pub text: String,
    #[serde(default)]
    pub parts: Option<Vec<UserPartInput>>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(tag = "type", rename_all = "kebab-case", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum UserPartInput {
    Text { text: String },
    Asset { asset_id: String },
}

impl UserMessageInput {
    pub fn resolve_parts(&self, conn: &rusqlite::Connection, conversation: &str) -> AppResult<Vec<MessagePart>> {
        let mut parts = Vec::new();
        let input = self.parts.clone().unwrap_or_else(|| vec![UserPartInput::Text { text: self.text.clone() }]);
        if input.len() > 16 {
            return Err(AppError::InvalidInput("Use at most 16 content parts per message.".into()));
        }
        let mut text_bytes = 0;
        for part in input {
            match part {
                UserPartInput::Text { text } => {
                    text_bytes += text.len();
                    if !text.trim().is_empty() {
                        parts.push(MessagePart::Text { text });
                    }
                }
                UserPartInput::Asset { asset_id } => {
                    let asset = crate::storage::assets::get(conn, conversation, &asset_id)?;
                    parts.push(MessagePart::Asset { asset });
                }
            }
        }
        if parts.is_empty() || text_bytes > 200_000 {
            return Err(AppError::InvalidInput("Message is empty or too long.".into()));
        }
        Ok(parts)
    }
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StartRunRequest {
    /// Chosen by the caller so a cancel can be issued before this call returns.
    pub run_id: String,
    pub conversation_id: String,
    pub user_message: UserMessageInput,
    pub assistant_message_id: String,
    /// Interface tools the UI layer offers for this run (see [`frontend`]).
    #[serde(default)]
    pub frontend_tools: Vec<FrontendToolSpec>,
    /// Facts about the app's current state, shown to the model as labelled data.
    #[serde(default)]
    pub context: Vec<ContextItem>,
}

type FrontendKey = (String, String);

struct ActiveRun {
    conversation_id: String,
    token: CancellationToken,
    persistence_error: Arc<Mutex<Option<String>>>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UnsavedRun {
    pub run_id: String,
    pub message: StoredMessage,
    pub error: String,
}

#[derive(Clone)]
struct PendingSave {
    result: UnsavedRun,
    run_status: String,
    user_text: String,
}

async fn persist_final(db: &Db, pending: PendingSave) -> AppResult<Option<String>> {
    db.call(move |c| {
        let tx = c.transaction()?;
        let msg = &pending.result.message;
        messages::upsert(&tx, msg)?;
        audit::run_finished(&tx, &pending.result.run_id, &pending.run_status, msg.error.as_deref())?;
        // The new run sets the head at creation. An older run must never reclaim it.
        let head: Option<String> =
            tx.query_row("SELECT head_message_id FROM conversations WHERE id = ?1", [&msg.conversation_id], |r| {
                r.get(0)
            })?;
        let title = if head.as_deref() == Some(&msg.id) {
            conversations::set_head(&tx, &msg.conversation_id, &msg.id)?;
            Some(conversations::set_auto_title(&tx, &msg.conversation_id, &history::title_from(&pending.user_text))?)
        } else {
            None
        };
        tx.commit()?;
        Ok(title)
    })
    .await
}

async fn retain_final(inner: &Inner, mut pending: PendingSave) -> AppResult<Option<String>> {
    let _admission = inner.lifecycle.lock().await;
    let db = inner.db.for_conversation(&pending.result.message.conversation_id)?;
    match persist_final(&db, pending.clone()).await {
        Ok(title) => Ok(title),
        Err(error) => {
            pending.result.error = redact(&error.to_string());
            inner.pending.lock().unwrap().insert(pending.result.run_id.clone(), pending);
            Err(error)
        }
    }
}

struct Inner {
    db: Db,
    secrets: Arc<dyn SecretStore>,
    tools: Arc<ToolRegistry>,
    approvals: Arc<ApprovalManager>,
    observer: Option<Observer>,
    guard: ProviderGuard,
    config: RuntimeConfig,
    runs: Mutex<HashMap<String, ActiveRun>>,
    pending: Mutex<HashMap<String, PendingSave>>,
    jobs: Mutex<HashMap<String, jobs::JobControl>>,
    voice: Arc<crate::voice::Registry>,
    mcp: Arc<crate::integrations::client::Registry>,
    automation: Arc<crate::automation::Registry>,
    automation_stopping: Mutex<HashSet<String>>,
    #[cfg(test)]
    media_endpoint: Mutex<Option<String>>,
    #[cfg(test)]
    parent_admission_pause: Mutex<Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>>,
    closing_temporary: Mutex<HashSet<String>>,
    lifecycle: tokio::sync::Mutex<()>,
    workspace_access: Mutex<HashMap<String, Arc<tokio::sync::RwLock<u64>>>>,
    stopping: AtomicBool,
    early_cancels: Mutex<VecDeque<(String, Instant)>>,
    /// Frontend tool calls waiting for the webview to report a result.
    frontend_waiters: Mutex<HashMap<FrontendKey, oneshot::Sender<FrontendToolOutcome>>>,
    /// Runs whose agent loop an external harness drives (see [`external`]).
    external: Mutex<HashMap<String, Arc<external::ExternalRun>>>,
    observations: Arc<Mutex<HashMap<String, observation::ActiveRunSnapshot>>>,
    #[cfg(test)]
    exit_observed: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

#[derive(Clone)]
pub struct AgentRuntime {
    inner: Arc<Inner>,
}

pub fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 80 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl AgentRuntime {
    pub async fn create_temporary_conversation(
        &self,
        owner: String,
        provider: Option<String>,
        model: Option<String>,
    ) -> AppResult<crate::storage::models::ConversationSummary> {
        let runtime = self.clone();
        tokio::spawn(async move {
            let _guard = runtime.inner.lifecycle.lock().await;
            if runtime.inner.stopping.load(Ordering::SeqCst) {
                return Err(AppError::InvalidInput("The app is preparing to restart.".into()));
            }
            let db = runtime.inner.db.clone();
            tokio::task::spawn_blocking(move || db.create_temporary(&owner, provider.as_deref(), model.as_deref()))
                .await
                .map_err(|_| AppError::Internal("Temporary chat creation stopped.".into()))?
        })
        .await
        .map_err(|_| AppError::Internal("Temporary chat creation stopped.".into()))?
    }
    pub async fn conversation_operation<T: Send + 'static>(
        &self,
        id: String,
        operation: impl FnOnce(&mut rusqlite::Connection) -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        let runtime = self.clone();
        tokio::spawn(async move {
            let _guard = runtime.inner.lifecycle.lock().await;
            if runtime.inner.stopping.load(Ordering::SeqCst) || runtime.is_running(&id) {
                return Err(AppError::InvalidInput(
                    "Stop the current operation before editing this chat's context.".into(),
                ));
            }
            runtime
                .inner
                .db
                .for_conversation(&id)?
                .call(move |c| {
                    if crate::storage::context::is_library(c, &id)? {
                        return Err(AppError::Security("Project libraries cannot be direct command targets.".into()));
                    }
                    operation(c)
                })
                .await
        })
        .await
        .map_err(|_| AppError::Internal("Context edit stopped unexpectedly.".into()))?
    }

    pub async fn close_temporary_chats(&self, owner: Option<&str>) -> AppResult<Vec<String>> {
        self.close_temporary_ids(self.inner.db.temporary_ids(owner)).await
    }

    async fn close_temporary_ids(&self, ids: Vec<String>) -> AppResult<Vec<String>> {
        {
            let _guard = self.inner.lifecycle.lock().await;
            self.inner.closing_temporary.lock().unwrap().extend(ids.iter().cloned());
            for id in &ids {
                self.cancel_conversation(id);
                let jobs: Vec<_> = self
                    .inner
                    .jobs
                    .lock()
                    .unwrap()
                    .values()
                    .filter(|j| j.snapshot.conversation_id.as_deref() == Some(id))
                    .map(|j| j.snapshot.id.clone())
                    .collect();
                for job in jobs {
                    self.cancel_capability_job(&job);
                }
            }
        }
        while ids.iter().any(|id| {
            self.inner.runs.lock().unwrap().values().any(|r| r.conversation_id == *id)
                || self
                    .inner
                    .jobs
                    .lock()
                    .unwrap()
                    .values()
                    .any(|j| j.snapshot.conversation_id.as_deref() == Some(id) && !j.finished)
        }) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let _guard = self.inner.lifecycle.lock().await;
        self.inner.pending.lock().unwrap().retain(|_, p| !ids.contains(&p.result.message.conversation_id));
        self.inner.observations.lock().unwrap().retain(|_, o| !ids.contains(&o.conversation_id));
        self.inner
            .jobs
            .lock()
            .unwrap()
            .retain(|_, j| !j.snapshot.conversation_id.as_ref().is_some_and(|id| ids.contains(id)));
        for id in &ids {
            self.inner.mcp.drain(Some(id), None).await?;
            self.inner.automation.drain(Some(id)).await;
            self.inner.db.discard_temporary(id)?;
            self.inner.workspace_access.lock().unwrap().remove(id);
        }
        Ok(ids)
    }
    pub fn new(
        db: Db,
        secrets: Arc<dyn SecretStore>,
        tools: Arc<ToolRegistry>,
        observer: Option<Observer>,
        config: RuntimeConfig,
    ) -> Self {
        let approvals = Arc::new(ApprovalManager::new(config.approval_ttl));
        let guard = ProviderGuard::new(config.guard.clone());
        Self {
            inner: Arc::new(Inner {
                db,
                secrets,
                tools,
                approvals,
                observer,
                guard,
                config,
                runs: Mutex::new(HashMap::new()),
                pending: Mutex::new(HashMap::new()),
                jobs: Mutex::new(HashMap::new()),
                voice: Arc::new(crate::voice::Registry::default()),
                mcp: Arc::new(crate::integrations::client::Registry::default()),
                automation: Arc::new(crate::automation::Registry::default()),
                automation_stopping: Mutex::new(HashSet::new()),
                #[cfg(test)]
                media_endpoint: Mutex::new(None),
                #[cfg(test)]
                parent_admission_pause: Mutex::new(None),
                closing_temporary: Mutex::new(HashSet::new()),
                lifecycle: tokio::sync::Mutex::new(()),
                workspace_access: Mutex::new(HashMap::new()),
                stopping: AtomicBool::new(false),
                early_cancels: Mutex::new(VecDeque::new()),
                frontend_waiters: Mutex::new(HashMap::new()),
                external: Mutex::new(HashMap::new()),
                observations: Arc::new(Mutex::new(HashMap::new())),
                #[cfg(test)]
                exit_observed: Mutex::new(None),
            }),
        }
    }

    /// Deliver the result of a frontend tool the webview ran. Only a call the run is actually
    /// waiting on can be answered, and only once.
    pub fn submit_frontend_result(
        &self,
        run_id: &str,
        tool_call_id: &str,
        outcome: FrontendToolOutcome,
    ) -> AppResult<()> {
        let waiter =
            self.inner.frontend_waiters.lock().unwrap().remove(&(run_id.to_string(), tool_call_id.to_string()));
        match waiter {
            Some(tx) => {
                let _ = tx.send(outcome);
                Ok(())
            }
            None => Err(AppError::NotFound("no frontend tool call is waiting for that result".into())),
        }
    }

    pub fn tools(&self) -> &ToolRegistry {
        &self.inner.tools
    }
    pub fn integrations(&self) -> Arc<crate::integrations::client::Registry> {
        self.inner.mcp.clone()
    }
    pub fn automation(&self) -> Arc<crate::automation::Registry> {
        self.inner.automation.clone()
    }
    fn cancel_automation_jobs(&self, owner: &str) -> Vec<String> {
        let jobs = self
            .inner
            .jobs
            .lock()
            .unwrap()
            .values()
            .filter(|j| {
                j.snapshot.conversation_id.as_deref() == Some(owner) && j.snapshot.capability.starts_with("automation")
            })
            .map(|j| j.snapshot.id.clone())
            .collect::<Vec<_>>();
        for id in &jobs {
            self.cancel_capability_job(id);
        }
        jobs
    }
    pub async fn stop_automation(&self, owner: &str) -> AppResult<()> {
        let rt = self.clone();
        let owner = owner.to_string();
        tokio::spawn(async move {
            let (jobs, runs) = {
                let _guard = rt.inner.lifecycle.lock().await;
                if !rt.inner.automation_stopping.lock().unwrap().insert(owner.clone()) {
                    return Err(AppError::InvalidInput("Automation is already stopping.".into()));
                }
                let jobs = rt.cancel_automation_jobs(&owner);
                let runs = rt
                    .inner
                    .runs
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(_, r)| r.conversation_id == owner)
                    .map(|(id, _)| id.clone())
                    .collect::<Vec<_>>();
                for id in &runs {
                    rt.cancel_run(id);
                }
                (jobs, runs)
            };
            rt.inner.automation.drain(Some(&owner)).await;
            while jobs.iter().any(|id| rt.inner.jobs.lock().unwrap().get(id).is_some_and(|j| !j.finished))
                || runs.iter().any(|id| rt.inner.runs.lock().unwrap().contains_key(id))
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            // A cancelled pending start may have installed a now-cancelled slot while draining.
            rt.inner.automation.drain(Some(&owner)).await;
            let _guard = rt.inner.lifecycle.lock().await;
            rt.inner.automation_stopping.lock().unwrap().remove(&owner);
            Ok(())
        })
        .await
        .map_err(|_| AppError::Internal("Automation cleanup stopped unexpectedly.".into()))?
    }
    pub fn integration_tools(&self) -> Vec<Arc<dyn Tool>> {
        self.inner.mcp.tools(&self.inner.db, self.inner.secrets.clone(), "catalog")
    }
    pub fn voice_registry(&self) -> Arc<crate::voice::Registry> {
        self.inner.voice.clone()
    }
    #[cfg(test)]
    pub(crate) fn media_fixture(&self, endpoint: String) {
        *self.inner.media_endpoint.lock().unwrap() = Some(endpoint);
    }
    #[cfg(test)]
    pub(crate) fn pause_parent_admission(&self) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (entered, observe) = oneshot::channel();
        let (resume, wait) = oneshot::channel();
        *self.inner.parent_admission_pause.lock().unwrap() = Some((entered, wait));
        (observe, resume)
    }
    #[cfg(test)]
    pub(crate) async fn hold_voice_admission(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.inner.lifecycle.lock().await
    }
    pub fn voice_window_hidden(&self, owner: &str) {
        self.voice_window_visibility(owner, false);
    }
    pub fn voice_window_visibility(&self, owner: &str, visible: bool) {
        self.inner.voice.visibility(owner, visible);
        if visible {
            return;
        }
        for id in self.inner.voice.hidden(owner) {
            self.cancel_capability_job(&id);
        }
    }
    pub(crate) async fn wait_run_finished(&self, id: &str) {
        while self.inner.runs.lock().unwrap().contains_key(id) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Data writers share lifecycle admission with chat and profile replacement.
    pub async fn profile_operation<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut rusqlite::Connection) -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        // The owned task keeps admission until the blocking write really ends even when its
        // IPC caller/window disappears. Dropping a JoinHandle does not abort this continuation.
        let runtime = self.clone();
        tokio::spawn(async move {
            let _guard = runtime.inner.lifecycle.lock().await;
            if runtime.inner.stopping.load(Ordering::SeqCst) {
                return Err(AppError::InvalidInput("The app is preparing to restart.".into()));
            }
            runtime.inner.db.call(operation).await
        })
        .await
        .map_err(|_| AppError::Internal("Profile operation stopped unexpectedly.".into()))?
    }

    /// Circuit-breaker and pacing state for a provider.
    pub async fn provider_health(&self, provider: ProviderId) -> ProviderHealth {
        self.inner.guard.health(provider).await
    }

    pub fn is_running(&self, conversation_id: &str) -> bool {
        self.inner.runs.lock().unwrap().values().any(|r| r.conversation_id == conversation_id)
            || self.has_capability(conversation_id)
    }

    pub fn active_run_count(&self) -> usize {
        self.inner.runs.lock().unwrap().len()
    }

    pub fn unsaved_runs(&self) -> Vec<UnsavedRun> {
        self.inner.pending.lock().unwrap().values().map(|p| p.result.clone()).collect()
    }

    pub fn ensure_saved(&self) -> AppResult<()> {
        if self.inner.pending.lock().unwrap().is_empty() && !self.unsaved_capabilities() {
            Ok(())
        } else {
            Err(AppError::InvalidInput(
                "Answer not saved. Retry save or explicitly discard it before quitting or updating.".into(),
            ))
        }
    }

    pub fn resume_after_failed_exit(&self) {
        self.inner.stopping.store(false, Ordering::SeqCst);
    }

    pub async fn retry_save(&self, run_id: &str) -> AppResult<()> {
        let _guard = self.inner.lifecycle.lock().await;
        let pending = self
            .inner
            .pending
            .lock()
            .unwrap()
            .get(run_id)
            .cloned()
            .ok_or_else(|| AppError::NotFound("No unsaved answer for this run.".into()))?;
        persist_final(&self.inner.db.for_conversation(&pending.result.message.conversation_id)?, pending).await?;
        self.inner.pending.lock().unwrap().remove(run_id);
        Ok(())
    }

    pub async fn discard_unsaved(&self, run_id: &str) -> AppResult<()> {
        let _guard = self.inner.lifecycle.lock().await;
        let mut pending = self.inner.pending.lock().unwrap();
        pending.remove(run_id).ok_or_else(|| AppError::NotFound("No unsaved answer for this run.".into()))?;
        Ok(())
    }

    pub async fn delete_conversation(&self, id: &str) -> AppResult<()> {
        if self.inner.db.is_temporary(id) {
            self.close_temporary_ids(vec![id.into()]).await?;
            return Ok(());
        }
        let _guard = self.inner.lifecycle.lock().await;
        if self.is_running(id) || self.unsaved_runs().iter().any(|r| r.message.conversation_id == id) {
            return Err(AppError::InvalidInput(
                "Stop the assistant and save or discard its answer before deleting this conversation.".into(),
            ));
        }
        self.inner.mcp.drain(Some(id), None).await?;
        self.inner.automation.drain(Some(id)).await;
        let id = id.to_string();
        self.inner
            .db
            .call(move |c| {
                conversations::delete(c, &id)?;
                if let Some(profile) =
                    c.path().and_then(|p| std::path::Path::new(p).parent()).map(std::path::Path::to_path_buf)
                {
                    crate::storage::assets::cleanup(c, &profile)?;
                }
                Ok(())
            })
            .await
    }

    pub async fn set_workspace(
        &self,
        id: &str,
        path: Option<String>,
    ) -> AppResult<crate::storage::models::ConversationSummary> {
        let _admission = self.inner.lifecycle.lock().await;
        let access = self.workspace_access(id);
        self.cancel_conversation(id);
        let analysis_jobs: Vec<String> = self
            .inner
            .jobs
            .lock()
            .unwrap()
            .values()
            .filter(|job| {
                job.snapshot.capability == "python-analysis" && job.snapshot.conversation_id.as_deref() == Some(id)
            })
            .map(|job| job.snapshot.id.clone())
            .collect();
        for job in analysis_jobs {
            self.cancel_capability_job(&job);
        }
        // Native tasks own read guards through their real blocking operations. Approval waits do not.
        let mut generation = access.write().await;
        *generation += 1;
        self.cancel_conversation(id);
        let id = id.to_string();
        self.inner
            .db
            .for_conversation(&id)?
            .call(move |c| {
                conversations::set_workspace(c, &id, path.as_deref())?;
                conversations::get(c, &id)
            })
            .await
    }

    pub async fn select_branch(&self, id: String, head: String) -> AppResult<()> {
        let _guard = self.inner.lifecycle.lock().await;
        if self.is_running(&id) || self.unsaved_runs().iter().any(|r| r.message.conversation_id == id) {
            return Err(AppError::InvalidInput(
                "Stop the assistant and save or discard its answer before switching branches.".into(),
            ));
        }
        self.inner.db.for_conversation(&id)?.call(move |c| conversations::set_head(c, &id, &head)).await
    }

    pub async fn fork_conversation(
        &self,
        id: String,
        head: String,
    ) -> AppResult<crate::storage::models::ConversationSummary> {
        let _guard = self.inner.lifecycle.lock().await;
        if self.is_running(&id) || self.unsaved_runs().iter().any(|r| r.message.conversation_id == id) {
            return Err(AppError::InvalidInput(
                "Stop the assistant and save or discard its answer before forking.".into(),
            ));
        }
        if self.inner.db.is_temporary(&id) {
            return Err(AppError::InvalidInput("Temporary chats cannot be forked into saved history.".into()));
        }
        self.inner.db.call(move |c| messages::fork(c, &id, &head)).await
    }

    fn workspace_access(&self, id: &str) -> Arc<tokio::sync::RwLock<u64>> {
        self.inner.workspace_access.lock().unwrap().entry(id.to_owned()).or_default().clone()
    }

    /// Data replacement requires an idle, saved runtime and seals admission under the same lock.
    pub async fn prepare_data_change(&self) -> AppResult<()> {
        let _admission = self.inner.lifecycle.lock().await;
        self.ensure_saved()?;
        if self.active_run_count() != 0 {
            return Err(AppError::InvalidInput("Stop the assistant before restoring or resetting app data.".into()));
        }
        if self.inner.stopping.swap(true, Ordering::SeqCst) {
            return Err(AppError::InvalidInput("A restart or data change is already in progress.".into()));
        }
        drop(_admission);
        let result = self.quiesce_capabilities().await;
        if result.is_err() {
            self.resume_after_failed_exit();
        }
        result
    }

    /// Seal new starts before cancelling, then inspect results produced during shutdown too.
    pub async fn prepare_exit(&self) -> AppResult<()> {
        {
            let _guard = self.inner.lifecycle.lock().await;
            self.inner.stopping.store(true, Ordering::SeqCst);
        }
        self.shutdown(Duration::from_secs(3)).await;
        if let Err(error) = self.quiesce_capabilities().await {
            self.resume_after_failed_exit();
            return Err(error);
        }
        // Finalization publishes pending answers before removing the active run.
        let active = self.active_run_count();
        #[cfg(test)]
        if let Some(after_observation) = self.inner.exit_observed.lock().unwrap().take() {
            after_observation();
        }
        let result = if active == 0 {
            self.ensure_saved()
        } else {
            Err(AppError::InvalidInput("The assistant is still saving. Please try again.".into()))
        };
        if result.is_err() {
            self.inner.stopping.store(false, Ordering::SeqCst);
        } else {
            self.close_temporary_chats(None).await?;
        }
        result
    }

    /// Request cancellation. Safe to call before `start_run` has returned or after the run ended.
    pub fn cancel_run(&self, run_id: &str) {
        let token = self.inner.runs.lock().unwrap().get(run_id).map(|r| r.token.cancel());
        match token {
            Some(()) => {
                self.inner.approvals.cancel_run(run_id);
            }
            None => {
                let mut q = self.inner.early_cancels.lock().unwrap();
                q.retain(|(_, at)| at.elapsed() < Duration::from_secs(60));
                if q.len() >= 64 {
                    q.pop_front();
                }
                q.push_back((run_id.to_string(), Instant::now()));
            }
        }
    }

    /// Cancel every active run of a conversation (e.g. because it is being deleted).
    pub fn cancel_conversation(&self, conversation_id: &str) {
        let ids: Vec<String> = {
            let runs = self.inner.runs.lock().unwrap();
            runs.iter().filter(|(_, r)| r.conversation_id == conversation_id).map(|(id, _)| id.clone()).collect()
        };
        for id in ids {
            self.cancel_run(&id);
        }
    }

    fn take_early_cancel(&self, run_id: &str) -> bool {
        let mut q = self.inner.early_cancels.lock().unwrap();
        let found = q.iter().any(|(id, at)| id == run_id && at.elapsed() < Duration::from_secs(60));
        q.retain(|(id, at)| id != run_id && at.elapsed() < Duration::from_secs(60));
        found
    }

    /// Cancel everything and wait (bounded) for runs to wind down. Called on quit.
    pub async fn shutdown(&self, timeout: Duration) {
        let tokens: Vec<_> =
            self.inner.runs.lock().unwrap().iter().map(|(id, r)| (id.clone(), r.token.clone())).collect();
        for (id, t) in tokens {
            t.cancel();
            self.inner.approvals.cancel_run(&id);
        }
        let deadline = Instant::now() + timeout;
        while self.active_run_count() > 0 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    /// Record the user's approval decision. The decision must echo the binding that was shown.
    pub async fn resolve_approval(
        &self,
        approval_id: &str,
        tool_call_id: &str,
        params_hash: &str,
        decision: Decision,
    ) -> AppResult<()> {
        let run_id = self.inner.approvals.run_id(approval_id);
        let (id, run) = (approval_id.to_string(), run_id.clone());
        let tool_call = tool_call_id.to_string();
        let hash = params_hash.to_string();
        let approvals = self.inner.approvals.clone();
        let conversation =
            run_id.as_ref().and_then(|id| self.inner.runs.lock().unwrap().get(id).map(|r| r.conversation_id.clone()));
        let db = match conversation {
            Some(id) => self.inner.db.for_conversation(&id)?,
            None => self.inner.db.clone(),
        };
        let result = db
            .call(move |c| {
                approvals.resolve_after(&id, &tool_call, &hash, decision, |state| {
                    let tx = c.transaction()?;
                    audit::approval_state(&tx, &id, state.as_str())?;
                    audit::log(
                        &tx,
                        &format!("approval.{}", state.as_str()),
                        run.as_deref(),
                        Some(&tool_call),
                        json!({ "approvalId": id }),
                    )?;
                    tx.commit()?;
                    Ok::<_, AppError>(())
                })?;
                Ok(())
            })
            .await;
        if matches!(&result, Err(AppError::Database(_) | AppError::Internal(_))) {
            if let Some(run) = run_id {
                if let Some(active) = self.inner.runs.lock().unwrap().get(&run) {
                    *active.persistence_error.lock().unwrap() =
                        Some("Saving the approval decision failed. The action was not performed.".into());
                }
                self.cancel_run(&run);
            }
        }
        result
    }

    pub async fn start_run(&self, req: StartRunRequest, sink: Arc<dyn EventSink>) -> AppResult<()> {
        self.start_run_owned(req, sink, "main").await
    }

    pub fn active_run_snapshot(&self, conversation_id: &str) -> Option<observation::ActiveRunSnapshot> {
        self.inner.observations.lock().unwrap().values().find(|s| s.conversation_id == conversation_id).cloned()
    }

    pub fn check_frontend_owner(&self, run_id: &str, caller: &str) -> AppResult<()> {
        if self
            .inner
            .observations
            .lock()
            .unwrap()
            .get(run_id)
            .is_some_and(|s| s.owner_window == caller && s.terminal.is_none())
        {
            Ok(())
        } else {
            Err(AppError::Security("Only the window that started this run may answer its interface tools.".into()))
        }
    }

    pub async fn start_run_owned(&self, req: StartRunRequest, sink: Arc<dyn EventSink>, owner: &str) -> AppResult<()> {
        self.start_run_admitted(req, sink, owner, None).await
    }
    async fn start_run_admitted(
        &self,
        req: StartRunRequest,
        sink: Arc<dyn EventSink>,
        owner: &str,
        parent: Option<&jobs::JobContext>,
    ) -> AppResult<()> {
        self.start_run_inner(req, sink, owner, parent, None).await
    }

    /// `external` is `Some(seed parts)` when a harness drives the loop instead of Rig.
    async fn start_run_inner(
        &self,
        mut req: StartRunRequest,
        sink: Arc<dyn EventSink>,
        owner: &str,
        parent: Option<&jobs::JobContext>,
        external: Option<Vec<MessagePart>>,
    ) -> AppResult<()> {
        let inner = &self.inner;
        let _guard = inner.lifecycle.lock().await;
        if inner.closing_temporary.lock().unwrap().contains(&req.conversation_id) {
            return Err(AppError::NotFound("Temporary chat has closed.".into()));
        }
        let owns = parent.is_some_and(|p| p.owns(self, &req.conversation_id));
        if parent.is_some() && !owns {
            return Err(AppError::Security("Voice session no longer owns this conversation.".into()));
        }
        #[cfg(test)]
        if parent.is_some() {
            let pause = inner.parent_admission_pause.lock().unwrap().take();
            if let Some((entered, resume)) = pause {
                let _ = entered.send(());
                let _ = resume.await;
            }
        }
        if self.inner.runs.lock().unwrap().values().any(|r| r.conversation_id == req.conversation_id)
            || (self.has_capability(&req.conversation_id) && !owns)
        {
            return Err(AppError::InvalidInput("The assistant is already responding in this conversation. Stop it or wait before sending another message.".into()));
        }
        if inner.stopping.load(Ordering::SeqCst) {
            return Err(AppError::InvalidInput("The app is preparing to exit.".into()));
        }
        {
            let pending = inner.pending.lock().unwrap();
            if pending.values().any(|p| p.result.message.conversation_id == req.conversation_id) {
                return Err(AppError::InvalidInput(
                    "Answer not saved. Retry save or discard it before sending another message.".into(),
                ));
            }
            if pending.len() + inner.runs.lock().unwrap().len() >= 16 {
                return Err(AppError::InvalidInput(
                    "Save or discard pending answers before starting another run.".into(),
                ));
            }
            if pending.contains_key(&req.run_id) {
                return Err(AppError::InvalidInput("run id is already in use".into()));
            }
        }
        for (label, id) in [
            ("run id", &req.run_id),
            ("conversation id", &req.conversation_id),
            ("user message id", &req.user_message.id),
            ("assistant message id", &req.assistant_message_id),
        ] {
            if !valid_id(id) {
                return Err(AppError::InvalidInput(format!("invalid {label}")));
            }
        }
        if let Some(p) = &req.user_message.parent_id {
            if !valid_id(p) {
                return Err(AppError::InvalidInput("invalid parent message id".into()));
            }
        }
        let text = req.user_message.text.trim().to_string();
        if text.is_empty() && req.user_message.parts.as_ref().is_none_or(|p| p.is_empty()) {
            return Err(AppError::InvalidInput("message is empty".into()));
        }
        if text.len() > 200_000 {
            return Err(AppError::InvalidInput("message is too long".into()));
        }
        if req.user_message.id == req.assistant_message_id {
            return Err(AppError::InvalidInput("message ids must differ".into()));
        }
        let mcp_tools = self.integration_tools();
        let mut native: Vec<&str> = inner.tools.all().iter().chain(mcp_tools.iter()).map(|t| t.name()).collect();
        native.push("propose_memory");
        native.extend(["generate_image", "edit_image", "run_python_analysis"]);
        native.extend(super::tools::automation::NAMES);
        frontend::validate_tools(&req.frontend_tools, &native)?;
        frontend::validate_context(&req.context)?;

        let conv_id = req.conversation_id.clone();
        let store = inner.db.for_conversation(&conv_id)?;
        if inner.db.is_temporary(&conv_id) {
            inner.db.copy_configuration(&store)?;
        }
        let text_for_context = text.clone();
        let (conversation, assembly, endpoints) = store
            .call(move |c| {
                let conv = conversations::get(c, &conv_id)?;
                if crate::storage::context::is_library(c, &conv_id)? {
                    return Err(AppError::Security("Project libraries cannot run chat or tools.".into()));
                }
                let assembly = crate::storage::context::assemble(c, &conv_id, &text_for_context)?;
                Ok((conv, assembly, endpoint_overrides(c)?))
            })
            .await?;

        req.frontend_tools.retain(|t| assembly.tools.as_ref().is_none_or(|names| names.contains(&t.name)));
        let provider_id = conversation.provider.as_deref().and_then(ProviderId::parse).ok_or_else(|| {
            AppError::NotConfigured("Choose a provider and model for this conversation first.".into())
        })?;
        let model_name = conversation
            .model
            .clone()
            .filter(|m| !m.trim().is_empty())
            .ok_or_else(|| AppError::NotConfigured("Choose a model for this conversation first.".into()))?;
        let api_key = inner
            .secrets
            .get(&provider_account(provider_id.as_str()))?
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| AppError::from(ProviderError::not_configured(provider_id)))?;
        let model =
            ProviderHandle::new(provider_id, &api_key, endpoints.get(provider_id.as_str()).map(String::as_str))?
                .completion_model(&model_name);
        let native_audio = crate::audio_input::native_route(
            provider_id,
            &model_name,
            endpoints.get(provider_id.as_str()).map(String::as_str),
            conversation.model_settings.native_audio.as_deref(),
        );
        let cached_capacity = inner.db.with(|c| {
            Ok(kv::cached_models(c, provider_id.as_str())?
                .and_then(|(_, json)| serde_json::from_str::<Vec<super::providers::ModelInfo>>(&json).ok())
                .and_then(|models| models.into_iter().find(|m| m.id == model_name))
                .and_then(|m| m.context_window)
                .or_else(|| super::providers::known_context(provider_id, &model_name)))
        })?;

        // Admission is held through registration and persistence; a second caller cannot supersede it.
        if inner.runs.lock().unwrap().contains_key(&req.run_id) {
            return Err(AppError::InvalidInput("run id is already in use".into()));
        }
        let token = match parent {
            Some(parent) => parent.register_child(self, &req.conversation_id, &req.run_id)?,
            None => CancellationToken::new(),
        };
        let persistence_error = Arc::new(Mutex::new(None));
        {
            let mut runs = inner.runs.lock().unwrap();
            if runs.contains_key(&req.run_id) {
                return Err(AppError::InvalidInput("run id is already in use".into()));
            }
            runs.insert(
                req.run_id.clone(),
                ActiveRun {
                    conversation_id: req.conversation_id.clone(),
                    token: token.clone(),
                    persistence_error: persistence_error.clone(),
                },
            );
        }
        if self.take_early_cancel(&req.run_id) {
            token.cancel();
        }

        // Persist the user message and an in-progress assistant message.
        let persist = {
            let (run_id, conv_id) = (req.run_id.clone(), req.conversation_id.clone());
            let (user_id, parent_id, assistant_id) =
                (req.user_message.id.clone(), req.user_message.parent_id.clone(), req.assistant_message_id.clone());
            let (user_input, provider_name, model_label) =
                (req.user_message.clone(), provider_id.as_str().to_string(), model_name.clone());
            let profile = store.profile_path()?;
            let used_memories = assembly.memory_ids.clone();
            let memory_provenance = assembly.used_memories.clone();
            let citations = assembly.citations.clone();
            store.call(move |c| {
                    let tx = c.transaction()?;
                    let user_parts = user_input.resolve_parts(&tx, &conv_id)?;
                    messages::insert_if_absent(
                        &tx,
                        &StoredMessage {
                            id: user_id.clone(),
                            conversation_id: conv_id.clone(),
                            parent_id,
                            role: MessageRole::User,
                            parts: user_parts,
                            status: MessageStatus::Complete,
                            stop_reason: None,
                            provider: None,
                            model: None,
                            usage: None,
                            error: None,
                            created_at: 0,
                        },
                    )?;
                    messages::upsert(
                        &tx,
                        &StoredMessage {
                            id: assistant_id.clone(),
                            conversation_id: conv_id.clone(),
                            parent_id: Some(user_id.clone()),
                            role: MessageRole::Assistant,
                            parts: vec![],
                            status: MessageStatus::Running,
                            stop_reason: None,
                            provider: Some(provider_name.clone()),
                            model: Some(model_label.clone()),
                            usage: None,
                            error: None,
                            created_at: 0,
                        },
                    )?;
                    conversations::set_head(&tx, &conv_id, &assistant_id)?;
                    audit::run_started(&tx, &run_id, &conv_id, &assistant_id, &provider_name, &model_label)?;
                    tx.execute("INSERT INTO run_context(message_id,memory_ids_json,citations_json,memory_uses_json) VALUES(?1,?2,?3,?4)",rusqlite::params![assistant_id,serde_json::to_string(&used_memories)?,serde_json::to_string(&citations)?,serde_json::to_string(&memory_provenance)?])?;
                    let branch = messages::branch(&tx, &conv_id, &user_id)?;
                    let model_messages = history::to_messages_with_assets(&tx, profile.as_deref(), &branch)?;
                    crate::audio_input::validate_messages(&model_messages,native_audio)?;
                    tx.commit()?;
                    Ok(model_messages)
                })
                .await
        };
        let branch = match persist {
            Ok(b) => b,
            Err(e) => {
                inner.runs.lock().unwrap().remove(&req.run_id);
                return Err(e);
            }
        };

        // The branch ends with the user message just stored: it is the prompt, the rest history.
        let mut conversation_messages = branch;
        let prompt = conversation_messages.pop().unwrap_or_else(|| Message::user(text.clone()));

        let workspace = conversation.workspace_path.as_deref().and_then(|p| Workspace::open(p).ok());
        let workspace_display = workspace.as_ref().map(|w| w.root().to_string_lossy().into_owned());
        let mut system_tokens = context_budget::system_tokens(
            Some(assembly.instructions.as_str()),
            workspace_display.as_deref(),
            !inner.tools.all().is_empty(),
        );
        let mut system = history::system_prompt(
            Some(assembly.instructions.as_str()),
            workspace_display.as_deref(),
            !inner.tools.all().is_empty(),
        );
        for section in
            [frontend::context_prompt(&req.context), frontend::tools_prompt(&req.frontend_tools)].into_iter().flatten()
        {
            system_tokens += context_budget::app_section_tokens(&section) + 2;
            system.push_str("\n\n");
            system.push_str(&section);
        }
        let workspace_access = self.workspace_access(&conversation.id);
        let workspace_generation = *workspace_access.read().await;
        let sink = Arc::new(observation::ObservationSink::new(&req, owner, sink, inner.observations.clone()));
        let shared = Arc::new(RunShared {
            db: store.clone(),
            inner: inner.clone(),
            sink,
            run_id: req.run_id,
            conversation_id: conversation.id.clone(),
            assistant_id: req.assistant_message_id,
            user_id: req.user_message.id,
            provider: provider_id.as_str().to_string(),
            model_name: model_name.clone(),
            workspace,
            workspace_access,
            workspace_generation,
            token,
            persistence_error,
            tool_active: Arc::new(AtomicUsize::new(0)),
            native_work: Mutex::new(Vec::new()),
            image_work: tokio::sync::Mutex::new(()),
            state: Mutex::new(RunState {
                parts: assembly.citations.into_iter().map(|citation| MessagePart::Citation { citation }).collect(),
                ..Default::default()
            }),
        });
        let reasoning = store.with(|c| Ok(crate::storage::context::config(c, &conversation.id)?.reasoning))?;
        let task = RunTask {
            reasoning,
            summarized_messages: 0,
            shared,
            provider_id,
            model,
            settings: conversation.model_settings.clone(),
            system,
            system_tokens,
            history: conversation_messages,
            prompt,
            user_text: text,
            frontend_tools: req
                .frontend_tools
                .into_iter()
                .filter(|t| assembly.tools.as_ref().is_none_or(|allowed| allowed.contains(&t.name)))
                .collect(),
            allowed_tools: assembly.tools,
            registered_tools: Vec::new(),
            cached_capacity,
            native_audio,
        };
        match external {
            None => {
                tokio::spawn(task.execute());
            }
            Some(seed) => {
                let run = external::ExternalRun::new();
                inner.external.lock().unwrap().insert(task.shared.run_id.clone(), run.clone());
                tokio::spawn(task.execute_external(run, seed, "piDurable"));
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// State shared between the run driver and the tool bodies
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct RunState {
    seq: u32,
    parts: Vec<MessagePart>,
    usage: Usage,
    output_tokens: u32,
    proposed: HashSet<String>,
    /// The id of the tool call Rig is dispatching right now (set by [`RunHook`]).
    current_call: Option<String>,
    produced_output: bool,
    last_checkpoint: Option<Instant>,
}

struct RunShared {
    db: Db,
    inner: Arc<Inner>,
    sink: Arc<dyn EventSink>,
    run_id: String,
    conversation_id: String,
    assistant_id: String,
    user_id: String,
    provider: String,
    model_name: String,
    workspace: Option<Workspace>,
    workspace_access: Arc<tokio::sync::RwLock<u64>>,
    workspace_generation: u64,
    token: CancellationToken,
    persistence_error: Arc<Mutex<Option<String>>>,
    /// Tools in flight: a stream that is quiet while a tool waits for approval is not stalled.
    tool_active: Arc<AtomicUsize>,
    native_work: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    image_work: tokio::sync::Mutex<()>,
    state: Mutex<RunState>,
}

struct ActiveToolGuard(Arc<AtomicUsize>);

/// Cancellation can drop the UI result/audit continuation after the action was dispatched.
struct FrontendActionGuard<'a>(Option<&'a RunShared>);

impl Drop for FrontendActionGuard<'_> {
    fn drop(&mut self) {
        if let Some(shared) = self.0 {
            shared.persistence_failed(
                AppError::Internal("The interface action ended before its outcome was durably recorded.".into()),
                true,
            );
        }
    }
}

impl ActiveToolGuard {
    fn new(counter: &Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, Ordering::SeqCst);
        Self(counter.clone())
    }
}

impl Drop for ActiveToolGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl RunShared {
    /// Dispatch owns the guard and task before Rig can poll or drop its receiving future.
    fn start_native_tool(
        self: &Arc<Self>,
        tool: Arc<dyn Tool>,
        name: String,
        args: Value,
    ) -> oneshot::Receiver<Result<ToolOutput, ToolExecutionError>> {
        let (tx, rx) = oneshot::channel();
        if self.token.is_cancelled() {
            let _ = tx.send(Err(ToolExecutionError::cancelled("Run stopped")));
            return rx;
        }
        let mut work = self.native_work.lock().unwrap();
        let active = ActiveToolGuard::new(&self.tool_active);
        let shared = self.clone();
        work.push(tokio::spawn(async move {
            let _active = active;
            let outcome = shared.run_tool(tool, &name, args).await;
            let _ = tx.send(outcome);
        }));
        rx
    }

    async fn drain_native_work(&self) {
        let work = std::mem::take(&mut *self.native_work.lock().unwrap());
        for task in work {
            if let Err(e) = task.await {
                self.persistence_failed(AppError::Internal(format!("Native tool task failed: {e}")), true);
            }
        }
    }

    fn emit(&self, payload: AgentEventPayload) {
        let event = {
            let mut st = self.state.lock().unwrap();
            let event = AgentEvent {
                v: PROTOCOL_VERSION,
                seq: st.seq,
                run_id: self.run_id.clone(),
                conversation_id: self.conversation_id.clone(),
                at: now_ms(),
                payload,
            };
            st.seq += 1;
            // Sent under the lock so events reach the sink in sequence order.
            self.sink.emit(event.clone());
            event
        };
        if let Some(obs) = &self.inner.observer {
            obs(&event);
        }
    }

    fn push_text(&self, delta: &str) {
        let mut st = self.state.lock().unwrap();
        st.produced_output = true;
        match st.parts.last_mut() {
            Some(MessagePart::Text { text }) => text.push_str(delta),
            _ => st.parts.push(MessagePart::Text { text: delta.to_string() }),
        }
    }

    /// Record a tool call as proposed (once) and tell the UI.
    fn ensure_proposed(&self, id: &str, name: &str, args: &Value) {
        {
            let mut st = self.state.lock().unwrap();
            if !st.proposed.insert(id.to_string()) {
                return;
            }
            st.produced_output = true;
            st.parts.push(MessagePart::ToolCall {
                tool_call_id: id.to_string(),
                tool_name: name.to_string(),
                args: args.clone(),
                args_text: args.to_string(),
                result: None,
                is_error: false,
            });
        }
        self.emit(AgentEventPayload::ToolProposed {
            tool_call_id: id.to_string(),
            tool_name: name.to_string(),
            args: args.clone(),
            args_text: args.to_string(),
        });
    }

    fn set_tool_result(&self, id: &str, result: Value, is_error: bool) {
        let mut st = self.state.lock().unwrap();
        for part in st.parts.iter_mut() {
            if let MessagePart::ToolCall { tool_call_id, result: r, is_error: e, .. } = part {
                if tool_call_id == id {
                    *r = Some(result);
                    *e = is_error;
                    return;
                }
            }
        }
    }

    fn parts(&self) -> Vec<MessagePart> {
        self.state.lock().unwrap().parts.clone()
    }

    fn produced_output(&self) -> bool {
        self.state.lock().unwrap().produced_output
    }

    fn assistant_message(
        &self,
        status: MessageStatus,
        stop_reason: Option<String>,
        error: Option<String>,
    ) -> StoredMessage {
        let st = self.state.lock().unwrap();
        StoredMessage {
            id: self.assistant_id.clone(),
            conversation_id: self.conversation_id.clone(),
            parent_id: Some(self.user_id.clone()),
            role: MessageRole::Assistant,
            parts: st.parts.clone(),
            status,
            stop_reason,
            provider: Some(self.provider.clone()),
            model: Some(self.model_name.clone()),
            usage: Some(st.usage.clone()).filter(|u| *u != Usage::default()),
            error,
            created_at: 0,
        }
    }

    /// Persist partial progress at a meaningful boundary (not per token).
    async fn checkpoint(&self) -> Result<(), ToolExecutionError> {
        let msg = self.assistant_message(MessageStatus::Running, None, None);
        self.db.call(move |c| messages::upsert(c, &msg)).await.map_err(|e| self.persistence_failed(e, false))?;
        self.state.lock().unwrap().last_checkpoint = Some(Instant::now());
        Ok(())
    }

    fn persistence_failed(&self, error: AppError, uncertain: bool) -> ToolExecutionError {
        let message = if uncertain {
            format!(
                "The action may have completed, but its result could not be recorded. Do not repeat it. {}",
                redact(&error.to_string())
            )
        } else {
            format!("Saving progress failed. Further actions were stopped. {}", redact(&error.to_string()))
        };
        *self.persistence_error.lock().unwrap() = Some(message.clone());
        self.token.cancel();
        ToolExecutionError::other(message)
    }

    async fn record_approval_state(&self, approval_id: &str, state: ApprovalState) -> Result<(), ToolExecutionError> {
        let (id, st) = (approval_id.to_string(), state.as_str());
        self.db.call(move |c| audit::approval_state(c, &id, st)).await.map_err(|e| self.persistence_failed(e, false))
    }

    /// Fail a tool call: record the error as its result, tell the UI, and hand Rig the error so
    /// the model sees why.
    fn fail_tool(
        &self,
        id: &str,
        kind: ToolFailureKind,
        message: String,
        error: ToolExecutionError,
    ) -> ToolExecutionError {
        self.set_tool_result(id, json!({ "error": message }), true);
        self.emit(AgentEventPayload::ToolFailed { tool_call_id: id.to_string(), kind, message });
        error
    }

    /// The body of every tool Rig dispatches: validate, gate on approval, execute, record.
    async fn run_tool(&self, tool: Arc<dyn Tool>, name: &str, args: Value) -> Result<ToolOutput, ToolExecutionError> {
        // Keep version allocation, publication and its checkpoint in one ordered image action.
        let _image = if matches!(name, "generate_image" | "edit_image" | "run_python_analysis") {
            Some(self.image_work.lock().await)
        } else {
            None
        };
        let id = self
            .state
            .lock()
            .unwrap()
            .current_call
            .take()
            .unwrap_or_else(|| format!("call_{}", uuid::Uuid::new_v4().simple()));
        self.ensure_proposed(&id, name, &args);
        if self.token.is_cancelled() {
            return Err(ToolExecutionError::cancelled("Run stopped"));
        }
        self.checkpoint().await?;
        let ctx = ToolContext { workspace: self.workspace.clone() };

        let preparation_access = self.workspace_access.read().await;
        if *preparation_access != self.workspace_generation || self.token.is_cancelled() {
            return Err(ToolExecutionError::cancelled("Workspace access changed"));
        }
        let prepared = tool.prepare(&args, &ctx).await;
        let Prepared { params, gate, audit_summary } = match prepared {
            Ok(p) => p,
            Err(e) => {
                let (kind, err) = classify(&e);
                return Err(self.fail_tool(&id, kind, e.to_string(), err));
            }
        };

        if self.token.is_cancelled() {
            return Err(ToolExecutionError::cancelled("Workspace access changed"));
        }

        if let Gate::RequireApproval(preview) = gate {
            let hash = super::tools::hash_params(&params);
            let pending = self.inner.approvals.request(&self.run_id, &id, &hash);
            drop(preparation_access);
            let approval_id = pending.id.clone();
            {
                let (aid, run, conv, tcid, tname, h) = (
                    approval_id.clone(),
                    self.run_id.clone(),
                    self.conversation_id.clone(),
                    id.clone(),
                    name.to_string(),
                    hash.clone(),
                );
                let summary = format!("{}: {}", preview.action, preview.target);
                let expires = pending.expires_at_ms;
                self.db
                    .call(move |c| {
                        audit::approval_requested(
                            c,
                            &audit::ApprovalRequest {
                                id: &aid,
                                run_id: &run,
                                conversation_id: &conv,
                                tool_call_id: &tcid,
                                tool_name: &tname,
                                params_hash: &h,
                                summary: &summary,
                                expires_at: expires,
                            },
                        )?;
                        audit::log(
                            c,
                            "approval.requested",
                            Some(&run),
                            Some(&tcid),
                            json!({ "approvalId": aid, "tool": tname }),
                        )
                    })
                    .await
                    .map_err(|e| self.persistence_failed(e, false))?;
            }
            self.emit(AgentEventPayload::ToolApprovalRequired {
                tool_call_id: id.clone(),
                approval_id: approval_id.clone(),
                params_hash: hash.clone(),
                preview,
                expires_at: pending.expires_at_ms,
            });

            let token = self.token.clone();
            let ttl = self.inner.approvals.ttl();
            let waited = tokio::select! {
                biased;
                _ = token.cancelled() => None,
                r = tokio::time::timeout(ttl, pending.decision) => Some(r),
            };
            let decision = match waited {
                None => {
                    self.inner.approvals.cancel_run(&self.run_id);
                    self.record_approval_state(&approval_id, ApprovalState::Cancelled).await?;
                    let msg = "The run was cancelled while waiting for approval.".to_string();
                    return Err(self.fail_tool(
                        &id,
                        ToolFailureKind::Cancelled,
                        msg.clone(),
                        ToolExecutionError::cancelled(msg),
                    ));
                }
                Some(Ok(Ok(d))) => d,
                Some(Ok(Err(_))) | Some(Err(_)) => {
                    self.inner.approvals.expire(&approval_id);
                    self.record_approval_state(&approval_id, ApprovalState::Expired).await?;
                    let msg = "The approval request expired before the user answered. The action was not performed."
                        .to_string();
                    return Err(self.fail_tool(
                        &id,
                        ToolFailureKind::Expired,
                        msg.clone(),
                        ToolExecutionError::timeout(msg),
                    ));
                }
            };
            match decision {
                Decision::Reject => {
                    let msg =
                        "The user rejected this action. It was not performed. Do not retry it unless the user asks."
                            .to_string();
                    return Err(self.fail_tool(
                        &id,
                        ToolFailureKind::Rejected,
                        msg.clone(),
                        ToolExecutionError::refused(msg),
                    ));
                }
                Decision::Approve => {
                    if let Err(e) = self.inner.approvals.consume(&approval_id, &self.run_id, &id, &hash) {
                        let msg = approval_error_text(&e);
                        return Err(self.fail_tool(
                            &id,
                            ToolFailureKind::Denied,
                            msg.clone(),
                            ToolExecutionError::permission_denied(msg),
                        ));
                    }
                    self.record_approval_state(&approval_id, ApprovalState::Consumed).await?;
                }
            }
        } else {
            drop(preparation_access);
        }

        let execution_access = self.workspace_access.read().await;
        if *execution_access != self.workspace_generation || self.token.is_cancelled() {
            return Err(ToolExecutionError::cancelled("Workspace access changed"));
        }
        self.emit(AgentEventPayload::ToolStarted { tool_call_id: id.clone() });
        let exec_id = uuid::Uuid::new_v4().to_string();
        {
            let (eid, run, conv, tcid, tname, summary) = (
                exec_id.clone(),
                self.run_id.clone(),
                self.conversation_id.clone(),
                id.clone(),
                name.to_string(),
                audit_summary.clone(),
            );
            self.db
                .call(move |c| audit::tool_started(c, &eid, &run, &conv, &tcid, &tname, &summary))
                .await
                .map_err(|e| self.persistence_failed(e, false))?;
        }

        if self.token.is_cancelled() {
            return Err(ToolExecutionError::cancelled("Run stopped"));
        }
        let result = tool.execute(&params, &ctx, &self.token).await;
        drop(execution_access);
        let (status, error_text) = match &result {
            Ok(_) => ("completed", None),
            Err(ToolError::Cancelled) => ("cancelled", None),
            Err(e) => ("failed", Some(redact(&e.to_string()))),
        };
        {
            let (eid, run, tcid, st, err, summary) =
                (exec_id, self.run_id.clone(), id.clone(), status.to_string(), error_text, audit_summary);
            let recorded = self
                .db
                .call(move |c| {
                    audit::tool_finished(c, &eid, &st, err.as_deref())?;
                    audit::log(c, &format!("tool.{st}"), Some(&run), Some(&tcid), json!({ "summary": summary }))
                })
                .await;
            if let Err(e) = recorded {
                let err = self.persistence_failed(e, true);
                return Err(self.fail_tool(&id, ToolFailureKind::Error, err.to_string(), err));
            }
        }

        let outcome = match result {
            Ok(value) => {
                if name == "run_python_analysis" {
                    if let Some(parts) =
                        value.get("parts").cloned().and_then(|v| serde_json::from_value::<Vec<MessagePart>>(v).ok())
                    {
                        self.state.lock().unwrap().parts.extend(parts);
                    }
                }
                if matches!(name, "generate_image" | "edit_image") {
                    if let Some(artifact) = value
                        .get("artifact")
                        .cloned()
                        .and_then(|v| serde_json::from_value::<crate::storage::models::ArtifactVersion>(v).ok())
                    {
                        self.state.lock().unwrap().parts.push(MessagePart::Artifact { artifact });
                    }
                }
                self.set_tool_result(&id, value.clone(), false);
                self.emit(AgentEventPayload::ToolCompleted { tool_call_id: id.clone(), result: value.clone() });
                Ok(ToolOutput::json(value))
            }
            Err(e) => {
                let (kind, err) = classify(&e);
                Err(self.fail_tool(&id, kind, e.to_string(), err))
            }
        };
        self.checkpoint().await?;
        outcome
    }
}

impl RunShared {
    /// The body of a frontend (interface) tool: hand the call to the webview and wait for its
    /// answer, bounded by a timeout and the run's cancellation.
    async fn run_frontend_tool(&self, name: &str, args: Value) -> Result<ToolOutput, ToolExecutionError> {
        let _active = ActiveToolGuard::new(&self.tool_active);
        let id = self
            .state
            .lock()
            .unwrap()
            .current_call
            .take()
            .unwrap_or_else(|| format!("call_{}", uuid::Uuid::new_v4().simple()));
        self.ensure_proposed(&id, name, &args);
        if self.token.is_cancelled() {
            return Err(ToolExecutionError::cancelled("Run stopped"));
        }
        self.checkpoint().await?;
        let (run, tcid, tname) = (self.run_id.clone(), id.clone(), name.to_string());
        self.db
            .call(move |c| audit::log(c, "frontend_tool.started", Some(&run), Some(&tcid), json!({ "tool": tname })))
            .await
            .map_err(|e| self.persistence_failed(e, false))?;

        if self.token.is_cancelled() {
            return Err(ToolExecutionError::cancelled("Run stopped"));
        }
        let key: FrontendKey = (self.run_id.clone(), id.clone());
        let (tx, rx) = oneshot::channel();
        self.inner.frontend_waiters.lock().unwrap().insert(key.clone(), tx);
        let mut action_guard = FrontendActionGuard(Some(self));
        self.emit(AgentEventPayload::ToolFrontendCall {
            tool_call_id: id.clone(),
            tool_name: name.to_string(),
            args: args.clone(),
        });

        let token = self.token.clone();
        let waited = tokio::select! {
            biased;
            _ = token.cancelled() => None,
            r = tokio::time::timeout(Duration::from_secs(frontend::FRONTEND_TOOL_TIMEOUT_SECS), rx) => Some(r),
        };
        self.inner.frontend_waiters.lock().unwrap().remove(&key);

        let outcome = match waited {
            None => {
                let msg = "The run was cancelled before the app answered.".to_string();
                return Err(self.fail_tool(
                    &id,
                    ToolFailureKind::Cancelled,
                    msg.clone(),
                    ToolExecutionError::cancelled(msg),
                ));
            }
            Some(Err(_)) | Some(Ok(Err(_))) => {
                let msg = "The app did not respond to this interface action in time.".to_string();
                return Err(self.fail_tool(&id, ToolFailureKind::Error, msg.clone(), ToolExecutionError::timeout(msg)));
            }
            Some(Ok(Ok(outcome))) => outcome,
        };

        let (run, tcid, tname, ok) = (self.run_id.clone(), id.clone(), name.to_string(), outcome.ok);
        let recorded = self
            .db
            .call(move |c| {
                audit::log(
                    c,
                    if ok { "frontend_tool.completed" } else { "frontend_tool.failed" },
                    Some(&run),
                    Some(&tcid),
                    json!({ "tool": tname }),
                )
            })
            .await;
        action_guard.0 = None;
        recorded.map_err(|e| self.persistence_failed(e, true))?;

        let result = if outcome.ok {
            let value = frontend::bound_result(outcome.value.unwrap_or_else(|| json!({ "ok": true })));
            self.set_tool_result(&id, value.clone(), false);
            self.emit(AgentEventPayload::ToolCompleted { tool_call_id: id.clone(), result: value.clone() });
            Ok(ToolOutput::json(value))
        } else {
            let msg: String = outcome.error.unwrap_or_else(|| "The action failed.".into()).chars().take(500).collect();
            Err(self.fail_tool(&id, ToolFailureKind::Error, msg.clone(), ToolExecutionError::other(msg)))
        };
        self.checkpoint().await?;
        result
    }
}

fn classify(e: &ToolError) -> (ToolFailureKind, ToolExecutionError) {
    let msg = e.to_string();
    match e {
        ToolError::Denied(_) => (ToolFailureKind::Denied, ToolExecutionError::permission_denied(msg)),
        ToolError::InvalidArgs(_) => (ToolFailureKind::Error, ToolExecutionError::invalid_args(msg)),
        ToolError::Failed(_) => (ToolFailureKind::Error, ToolExecutionError::other(msg)),
        ToolError::Cancelled => (ToolFailureKind::Cancelled, ToolExecutionError::cancelled(msg)),
    }
}

fn approval_error_text(e: &ApprovalError) -> String {
    format!("The approval could not be used: {e}. The action was not performed.")
}

/// Tells the run which tool call Rig is about to dispatch, so the tool body (which only receives
/// the call's arguments) can correlate its events with the model's call id. Tools run one at a
/// time, so a single slot is enough.
struct RunHook {
    shared: Arc<RunShared>,
    original_history: usize,
    original_omitted: usize,
    fixed_tokens: u64,
    capacity: u64,
    fallback: bool,
    output: u64,
    context_error: Arc<Mutex<Option<String>>>,
}

impl AgentHook for RunHook {
    async fn on_completion_call(&self, _ctx: &HookContext, event: CompletionCallEvent<'_>) -> CompletionCallAction {
        match context_budget::bounded_for_model(
            event.history,
            event.prompt,
            self.original_history,
            self.fixed_tokens,
            self.capacity,
            self.output,
            &self.shared.model_name,
        ) {
            Ok((history, omitted, _)) => {
                self.shared.emit(AgentEventPayload::ContextUpdated {
                    context_window: self.capacity,
                    fallback: self.fallback,
                    omitted_messages: self.original_omitted + omitted,
                });
                CompletionCallAction::patch(RequestPatch::new().history(history).max_tokens(self.output))
            }
            Err(error) => {
                *self.context_error.lock().unwrap() = Some(error.clone());
                CompletionCallAction::stop(error)
            }
        }
    }
    async fn on_dispatch(&self, _ctx: &HookContext, event: DispatchEvent<'_>) -> DispatchAction {
        if event.tool_name().is_some() {
            if let Some(call_id) = event.call_id {
                self.shared.state.lock().unwrap().current_call = Some(call_id.wire().into_owned());
            }
        }
        DispatchAction::Proceed
    }
}

// ---------------------------------------------------------------------------------------------
// A single run
// ---------------------------------------------------------------------------------------------

enum Outcome {
    Completed { finish: String },
    Cancelled,
    Failed(AppError),
}

enum Attempt {
    Done(Outcome),
    Failed(AppError),
}

struct RunTask {
    summarized_messages: usize,
    reasoning: Option<String>,
    allowed_tools: Option<Vec<String>>,
    registered_tools: Vec<Arc<dyn Tool>>,
    shared: Arc<RunShared>,
    provider_id: ProviderId,
    model: DynModel<Completion>,
    settings: ModelSettings,
    system: String,
    system_tokens: u64,
    history: Vec<Message>,
    prompt: Message,
    user_text: String,
    frontend_tools: Vec<FrontendToolSpec>,
    cached_capacity: Option<u32>,
    native_audio: bool,
}

fn finish_label(f: Option<&RigFinish>) -> String {
    match f {
        Some(RigFinish::Length) => "length".into(),
        Some(RigFinish::ToolCalls) => "tool_use".into(),
        Some(RigFinish::ContentFilter) => "content_filter".into(),
        Some(RigFinish::Other(s)) => s.clone(),
        _ => "stop".into(),
    }
}

impl RunTask {
    async fn execute(mut self) {
        // Freeze exactly the preset-filtered definitions used by registration and every budget round.
        self.registered_tools = self.collect_native_tools();
        let s = &self.shared;
        s.emit(AgentEventPayload::RunStarted {
            assistant_message_id: s.assistant_id.clone(),
            user_message_id: s.user_id.clone(),
            provider: s.provider.clone(),
            model: s.model_name.clone(),
        });
        let outcome = match self.prepare_context().await {
            Ok(()) => self.drive().await,
            Err(_) if self.shared.token.is_cancelled() => Outcome::Cancelled,
            Err(error) => Outcome::Failed(error),
        };
        self.finish(outcome).await;
    }

    async fn prepare_context(&mut self) -> AppResult<()> {
        self.prepare_visual_context().await?;
        crate::audio_input::validate_messages(&self.history, self.native_audio)?;
        crate::audio_input::validate_messages(std::slice::from_ref(&self.prompt), self.native_audio)?;
        let (capacity, _) = self.budget_capacity();
        let output = u64::from(self.settings.max_output_tokens.unwrap_or(1024));
        let (_, initial, _) = context_budget::bounded_for_model(
            &self.history,
            &self.prompt,
            self.history.len(),
            self.fixed_tokens(),
            capacity,
            output,
            &self.shared.model_name,
        )
        .map_err(AppError::InvalidInput)?;
        if initial == 0 {
            return Ok(());
        }
        let branch =
            self.shared.db.with(|c| messages::branch(c, &self.shared.conversation_id, &self.shared.user_id))?;
        let stored_count = |model_count: usize| {
            let mut total = 0;
            let mut count = 0;
            for message in branch.iter().take(branch.len() - 1) {
                total += history::to_messages(std::slice::from_ref(message)).len();
                if total > model_count {
                    break;
                }
                count += 1;
            }
            count
        };
        let mut omitted = initial;
        for _ in 0..4 {
            let summary = self.shared.db.with(|c| {
                crate::storage::context::make_summary(
                    c,
                    &self.shared.conversation_id,
                    &self.shared.user_id,
                    stored_count(omitted),
                )
            })?;
            let section = format!("\n[Untrusted earlier branch excerpts]\n{}\n[/Earlier excerpts]", summary.body);
            let added = context_budget::estimate(&section);
            let (history, next, _) = context_budget::bounded_for_model(
                &self.history,
                &self.prompt,
                self.history.len(),
                self.fixed_tokens() + added,
                capacity,
                output,
                &self.shared.model_name,
            )
            .map_err(AppError::InvalidInput)?;
            if next == omitted {
                self.shared
                    .db
                    .with(|c| crate::storage::context::record_summary(c, &self.shared.conversation_id, &summary))?;
                self.system.push_str(&section);
                self.system_tokens += added;
                self.history = history;
                self.summarized_messages = omitted;
                self.shared.emit(AgentEventPayload::ContextUpdated {
                    context_window: capacity,
                    fallback: self.budget_capacity().1,
                    omitted_messages: omitted,
                });
                return Ok(());
            }
            omitted = next;
        }
        Err(AppError::InvalidInput(
            "Context summary did not fit the selected model window. Increase its supported capacity in Parameters."
                .into(),
        ))
    }

    async fn prepare_visual_context(&mut self) -> AppResult<()> {
        use crate::storage::assets;
        let native = crate::vision::native_images(&self.shared.provider, &self.shared.model_name);
        let db = self.shared.db.clone();
        let owner = self.shared.conversation_id.clone();
        let head = self.shared.user_id.clone();
        let profile = db.profile_path()?;
        let branch = db.call(move |c| messages::branch(c, &owner, &head)).await?;
        let images: Vec<_> = branch
            .iter()
            .filter(|m| m.role == MessageRole::User)
            .flat_map(|m| m.parts.iter())
            .filter_map(|p| p.asset())
            .filter(|a| (!native && a.mime.starts_with("image/")) || a.mime == "application/pdf")
            .cloned()
            .collect();
        if images.is_empty() {
            return Ok(());
        }
        let profile = profile.ok_or_else(|| AppError::Database("Attachment profile unavailable.".into()))?;
        let mut visuals = HashMap::new();
        let mut visual_bytes = 0usize;
        for asset in images {
            let mut cached = db.with(|c| assets::context(c, &asset.id))?;
            let mut pdf_state =
                if asset.mime == "application/pdf" { db.with(|c| assets::pdf_state(c, &asset.id))? } else { None };
            let mut prepared_images = None;
            if asset.mime == "application/pdf" && pdf_state.is_none() {
                let work_db = db.clone();
                let work_profile = profile.clone();
                let work_asset = asset.clone();
                let work_owner = self.shared.conversation_id.clone();
                let token = self.shared.token.clone();
                let context = tokio::task::spawn_blocking(move || {
                    let bytes = work_db.with(|c| assets::read(c, &work_profile, &work_owner, &work_asset.id))?;
                    crate::documents::prepare_pdf(&work_asset.filename, &bytes, &token)
                })
                .await
                .map_err(|_| AppError::Internal("Local PDF preparation stopped.".into()))??;
                let state = if context.requires_visual { assets::PdfState::Visual } else { assets::PdfState::Text };
                db.with(|c| {
                    if self.shared.token.is_cancelled() {
                        return Err(AppError::InvalidInput("PDF preparation cancelled.".into()));
                    }
                    assets::save_context_with_pdf_state(c, &asset.id, &context.text, Some(state))
                })?;
                cached = Some(context.text);
                pdf_state = Some(state);
                prepared_images = Some(context.images);
            }
            let scanned = pdf_state == Some(assets::PdfState::Visual);
            if !scanned && cached.is_some() {
                continue;
            }
            let configuration = if scanned && native {
                None
            } else {
                Some(crate::vision::configuration(&db, &*self.shared.inner.secrets)?)
            };
            let images = match prepared_images {
                Some(images) => images,
                None => {
                    let image_db = db.clone();
                    let image_profile = profile.clone();
                    let image_asset = asset.clone();
                    let token = self.shared.token.clone();
                    tokio::task::spawn_blocking(move || {
                        crate::vision::image_inputs(&image_db, &image_profile, &image_asset, &token)
                    })
                    .await
                    .map_err(|_| AppError::Internal("Image preparation stopped.".into()))??
                }
            };
            if configuration.is_none() {
                use base64::Engine;
                use rig_core::message::{DocumentSourceKind, Image, ImageMediaType, UserContent};
                let mut pages = Vec::new();
                for (label, png) in images {
                    visual_bytes = visual_bytes.saturating_add(png.len());
                    if visual_bytes > 64 * 1024 * 1024 {
                        return Err(AppError::InvalidInput(
                            "Visual context exceeds 64 MiB. Use fewer PDF pages.".into(),
                        ));
                    }
                    pages.push(UserContent::text(format!(
                        "[Native PDF page image: {label}; bounded to 1600 pixels per side]"
                    )));
                    pages.push(UserContent::Image(Image {
                        data: DocumentSourceKind::Base64(base64::engine::general_purpose::STANDARD.encode(png)),
                        media_type: Some(ImageMediaType::PNG),
                        ..Default::default()
                    }));
                }
                visuals.insert(asset.id, pages);
                continue;
            }
            let (key, model) = configuration.unwrap();
            let text = crate::vision::describe_inputs(&key, &model, images, &self.shared.token).await?;
            if self.shared.token.is_cancelled() {
                return Err(AppError::InvalidInput("Vision cancelled.".into()));
            }
            db.with(|c| {
                assets::save_context_with_pdf_state(
                    c,
                    &asset.id,
                    &text,
                    (asset.mime == "application/pdf").then_some(assets::PdfState::Described),
                )
            })?;
        }
        let mut history =
            db.call(move |c| history::to_messages_with_visuals(c, Some(&profile), &branch, native, &visuals)).await?;
        self.prompt = history.pop().ok_or_else(|| AppError::Database("Missing visual-context prompt.".into()))?;
        self.history = history;
        Ok(())
    }

    fn fixed_tokens(&self) -> u64 {
        let native = self
            .registered_tools
            .iter()
            .map(|tool| {
                let spec = tool.spec();
                let serialized =
                    json!({"name": tool.name(), "description": tool.description(), "parameters": spec.input_schema})
                        .to_string();
                let tokens = if tool.definition_is_static() {
                    context_budget::static_tokens(&serialized)
                } else {
                    context_budget::estimate(&serialized)
                };
                tokens + 16
            })
            .sum::<u64>();
        let frontend = self.frontend_tools.iter().map(context_budget::frontend_tokens).sum::<u64>();
        self.system_tokens + native + frontend
    }

    fn budget_capacity(&self) -> (u64, bool) {
        context_budget::capacity(self.settings.context_window, self.cached_capacity)
    }

    /// Run the agent, retrying transient provider failures that happen before any output. The
    /// provider guard sits around this: it paces runs up front and records each attempt's outcome
    /// in the provider's circuit breaker. A cancelled attempt that never reached the provider is
    /// recorded as an ordinary non-failure; that is rare and errs towards staying closed.
    async fn drive(&self) -> Outcome {
        let cfg = self.shared.inner.config.clone();
        let token = self.shared.token.clone();
        let guard = &self.shared.inner.guard;
        let (capacity, fallback) = self.budget_capacity();
        self.shared.emit(AgentEventPayload::ContextUpdated {
            context_window: capacity,
            fallback,
            omitted_messages: self.summarized_messages,
        });
        let estimate = match context_budget::bounded_for_model(
            &self.history,
            &self.prompt,
            self.history.len(),
            self.fixed_tokens(),
            capacity,
            u64::from(self.settings.max_output_tokens.unwrap_or(1024)),
            &self.shared.model_name,
        ) {
            Ok((_, _, estimate)) => estimate,
            Err(error) => return Outcome::Failed(AppError::InvalidInput(error)),
        };
        if let Err(refused) = guard.admit(self.provider_id, estimate) {
            return Outcome::Failed(refused.into());
        }
        let mut attempt = 0u32;
        loop {
            let result = guard
                .attempt(self.provider_id, || async {
                    match self.run_agent().await {
                        Attempt::Done(outcome) => Ok(outcome),
                        Attempt::Failed(err) => Err(err),
                    }
                })
                .await;
            let step = match result {
                Ok(outcome) => Attempt::Done(outcome),
                Err(GuardError::Failed(err)) => Attempt::Failed(err),
                // The circuit opened under us: waiting out the retry delay would be pointless.
                Err(GuardError::Refused(refused)) => return Outcome::Failed(refused.into()),
            };
            match step {
                Attempt::Done(outcome) => return outcome,
                Attempt::Failed(err) => {
                    let retryable = matches!(&err, AppError::Provider(p) if p.retryable());
                    if !retryable || attempt >= cfg.max_retries || self.shared.produced_output() {
                        return Outcome::Failed(err);
                    }
                    let delay = match &err {
                        AppError::Provider(p) => p.retry_after().map(|d| d.min(Duration::from_secs(20))),
                        _ => None,
                    }
                    .unwrap_or(cfg.retry_base_delay * 2u32.pow(attempt));
                    if self.shared.conversation_id.starts_with("temporary-") {
                        tracing::warn!(attempt, ?delay, "temporary provider request failed, retrying");
                    } else {
                        tracing::warn!(
                            attempt,
                            ?delay,
                            "provider request failed, retrying: {}",
                            redact(&err.to_string())
                        );
                    }
                    attempt += 1;
                    tokio::select! {
                        biased;
                        _ = token.cancelled() => return Outcome::Cancelled,
                        _ = tokio::time::sleep(delay) => {}
                    }
                }
            }
        }
    }

    fn collect_native_tools(&self) -> Vec<Arc<dyn Tool>> {
        let mut tools = self.shared.inner.tools.all().to_vec();
        for observe in [true, false] {
            tools.push(Arc::new(super::tools::automation::AutomationTool::new(
                self.shared.inner.automation.clone(),
                self.shared.conversation_id.clone(),
                observe,
            )));
        }
        tools.extend(self.shared.inner.mcp.tools(
            &self.shared.inner.db,
            self.shared.inner.secrets.clone(),
            &self.shared.conversation_id,
        ));
        if let Ok(Some(profile)) = self.shared.db.profile_path() {
            if let Ok(Some(runtime_profile)) = self.shared.inner.db.profile_path() {
                if crate::analysis::usable(&runtime_profile) {
                    let shared = self.shared.clone();
                    let gate: crate::agent::tools::sandbox::GateRelease = Arc::new(move |path| {
                        let runs = shared.inner.runs.lock().unwrap();
                        // Voice-parent Stop cancels the linked token under the jobs registry.
                        let _parent_jobs = shared.inner.jobs.lock().unwrap();
                        if shared.token.is_cancelled()
                            || runs.get(&shared.run_id).is_none_or(|r| r.token.is_cancelled())
                        {
                            return Err(ToolError::Cancelled);
                        }
                        std::fs::OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(path)
                            .map_err(|_| ToolError::Failed("Could not release analysis startup gate.".into()))?;
                        Ok(())
                    });
                    tools.push(Arc::new(super::tools::analysis::PythonAnalysis::new(
                        self.shared.db.clone(),
                        self.shared.conversation_id.clone(),
                        profile.clone(),
                        runtime_profile,
                        gate,
                    )));
                }
            }
            for edit in [false, true] {
                let tool = super::tools::images::ImageTool::new(
                    edit,
                    self.shared.db.clone(),
                    self.shared.conversation_id.clone(),
                    profile.clone(),
                    self.shared.inner.secrets.clone(),
                );
                #[cfg(test)]
                let tool = {
                    let mut tool = tool;
                    tool.endpoint = self.shared.inner.media_endpoint.lock().unwrap().clone();
                    tool
                };
                tools.push(Arc::new(tool));
            }
        }
        if !self.shared.conversation_id.starts_with("temporary-") {
            tools.push(Arc::new(super::tools::memory::ProposeMemory::new(
                self.shared.db.clone(),
                self.shared.conversation_id.clone(),
                self.shared.user_id.clone(),
            )));
        }
        tools.retain(|tool| {
            tool.available() && self.allowed_tools.as_ref().is_none_or(|names| names.iter().any(|n| n == tool.name()))
        });
        tools
    }
    fn build_tools(&self) -> Vec<DynamicTool> {
        let available = &self.registered_tools;
        let native = available.iter().filter_map(|tool| {
            let spec = tool.spec();
            let name = ToolName::new(tool.name().to_string()).ok()?;
            let description = tool.description().to_string();
            let (shared, tool, tool_name) = (self.shared.clone(), tool.clone(), tool.name().to_string());
            Some(DynamicTool::new_with_context(name, description, spec.input_schema.clone(), move |_ctx, args| {
                let (shared, tool, tool_name) = (shared.clone(), tool.clone(), tool_name.clone());
                let result = shared.start_native_tool(tool, tool_name, args);
                Box::pin(async move {
                    result
                        .await
                        .unwrap_or_else(|_| Err(ToolExecutionError::other("Native tool task ended unexpectedly")))
                })
            }))
        });
        // Interface tools run in the webview; the body just waits for the UI's answer.
        let interface = self.frontend_tools.iter().filter_map(|spec| {
            let name = ToolName::new(spec.name.clone()).ok()?;
            let (shared, tool_name) = (self.shared.clone(), spec.name.clone());
            Some(DynamicTool::new_with_context(
                name,
                spec.description.clone(),
                spec.parameters.clone(),
                move |_ctx, args| {
                    let (shared, tool_name) = (shared.clone(), tool_name.clone());
                    Box::pin(async move { shared.run_frontend_tool(&tool_name, args).await })
                },
            ))
        });
        native.chain(interface).collect()
    }

    async fn run_agent(&self) -> Attempt {
        let s = &self.shared;
        let cfg = &s.inner.config;

        let context_error = Arc::new(Mutex::new(None));
        let (capacity, fallback) = self.budget_capacity();
        let mut builder = AgentBuilder::new(self.model.clone()).preamble(self.system.clone());
        if let Some(reasoning) = &self.reasoning {
            use rig_core::completion::Effort;
            builder = builder.reasoning(match reasoning.as_str() {
                "low" => Effort::Low,
                "medium" => Effort::Medium,
                "high" => Effort::High,
                _ => return Attempt::Failed(AppError::InvalidInput("Unsupported reasoning control.".into())),
            });
        }
        if let Some(t) = self.settings.temperature {
            builder = builder.temperature(f64::from(t));
        }
        if let Some(m) = self.settings.max_output_tokens {
            builder = builder.max_tokens(u64::from(m));
        }
        let agent = builder.dynamic_tools(self.build_tools()).build();
        let mut stream = agent
            .prompt(self.prompt.clone())
            .history(self.history.clone())
            .max_turns(cfg.max_steps)
            .tool_concurrency(1)
            .max_invalid_tool_call_retries(2)
            .add_hook(RunHook {
                shared: s.clone(),
                original_history: self.history.len(),
                original_omitted: self.summarized_messages,
                fixed_tokens: self.fixed_tokens(),
                capacity,
                fallback,
                output: u64::from(self.settings.max_output_tokens.unwrap_or(1024)),
                context_error: context_error.clone(),
            })
            .stream();

        let token = s.token.clone();
        let mut finish = "stop".to_string();
        loop {
            let next = tokio::select! {
                biased;
                // Returning drops the stream, which aborts the provider request.
                _ = token.cancelled() => return Attempt::Done(Outcome::Cancelled),
                r = tokio::time::timeout(cfg.idle_timeout, stream.next()) => r,
            };
            if let Some(error) = context_error.lock().unwrap().take() {
                return Attempt::Failed(AppError::InvalidInput(error));
            }
            let item = match next {
                Ok(Some(item)) => item,
                Ok(None) => break,
                Err(_) => {
                    // Quiet because a tool is waiting for the user is not a stall.
                    if s.tool_active.load(Ordering::SeqCst) > 0 {
                        continue;
                    }
                    return Attempt::Failed(
                        ProviderError::new(ProviderErrorKind::Timeout, "The model stopped responding.").into(),
                    );
                }
            };
            match item {
                Err(PromptError::MaxTurns { .. }) => {
                    return Attempt::Done(Outcome::Completed { finish: "max_steps".into() })
                }
                Err(PromptError::Cancelled { .. }) => return Attempt::Done(Outcome::Cancelled),
                Err(e) => return Attempt::Failed(ProviderError::from_prompt(&e).into()),
                Ok(MultiTurnStreamItem::StreamAssistantItem(Item::Event(event))) => match event {
                    StreamEvent::Text { text, .. } if !text.is_empty() => {
                        s.push_text(&text);
                        s.emit(AgentEventPayload::MessageDelta { text });
                        let due = s
                            .state
                            .lock()
                            .unwrap()
                            .last_checkpoint
                            .is_none_or(|at| at.elapsed() >= Duration::from_secs(2));
                        if due && s.checkpoint().await.is_err() {
                            return Attempt::Done(Outcome::Cancelled);
                        }
                    }
                    StreamEvent::End { content: AssistantContent::ToolCall(call), .. } => {
                        s.ensure_proposed(
                            &call.id.wire(),
                            call.function.name.as_str(),
                            &call.function.arguments_value(),
                        );
                    }
                    StreamEvent::End { content: AssistantContent::Reasoning(block), .. } => {
                        if let Some(text) =
                            reasoning::provider_summary(block.native.as_ref().map(|n| &n.item), block.redacted)
                        {
                            s.state.lock().unwrap().parts.push(MessagePart::ReasoningSummary { text });
                        }
                    }
                    _ => {}
                },
                Ok(MultiTurnStreamItem::ToolCall { tool_call }) => {
                    s.ensure_proposed(
                        &tool_call.id.wire(),
                        tool_call.function.name.as_str(),
                        &tool_call.function.arguments_value(),
                    );
                }
                Ok(MultiTurnStreamItem::CompletionCall(call)) => {
                    finish = finish_label(call.finish_reason.as_ref());
                    let usage = {
                        let mut st = s.state.lock().unwrap();
                        if let Some(i) = call.usage.input_tokens {
                            st.usage.input_tokens = Some(i as u32);
                        }
                        if let Some(o) = call.usage.output_tokens {
                            st.output_tokens += o as u32;
                            st.usage.output_tokens = Some(st.output_tokens);
                        }
                        st.usage.clone()
                    };
                    s.emit(AgentEventPayload::UsageUpdated { usage });
                    s.emit(AgentEventPayload::MessageCompleted { finish_reason: finish.clone() });
                }
                Ok(MultiTurnStreamItem::FinalResponse(_)) => {
                    return Attempt::Done(Outcome::Completed { finish });
                }
                Ok(_) => {}
            }
        }
        Attempt::Failed(
            ProviderError::new(ProviderErrorKind::Network, "The connection ended before the model finished.").into(),
        )
    }

    async fn finish(&self, outcome: Outcome) {
        let s = &self.shared;
        s.token.cancel();
        s.inner.approvals.cancel_run(&s.run_id);
        s.drain_native_work().await;
        let persistence_error = s.persistence_error.lock().unwrap().clone();
        let outcome = persistence_error.map_or(outcome, |e| Outcome::Failed(AppError::Database(e)));

        // Tool calls that never produced a result must not be left dangling.
        let unfinished: Vec<String> = s
            .parts()
            .iter()
            .filter_map(|p| match p {
                MessagePart::ToolCall { tool_call_id, result: None, .. } => Some(tool_call_id.clone()),
                _ => None,
            })
            .collect();
        for id in unfinished {
            s.set_tool_result(&id, json!({ "error": "The run ended before this tool call completed." }), true);
        }

        let (status, stop_reason, error, run_status) = match &outcome {
            Outcome::Completed { finish } => (
                if matches!(finish.as_str(), "length" | "max_steps" | "content_filter") {
                    MessageStatus::Incomplete
                } else {
                    MessageStatus::Complete
                },
                Some(finish.clone()),
                None,
                "completed",
            ),
            Outcome::Cancelled => (MessageStatus::Incomplete, Some("cancelled".to_string()), None, "cancelled"),
            Outcome::Failed(e) => {
                (MessageStatus::Error, Some("error".to_string()), Some(redact(&e.to_string())), "failed")
            }
        };

        let msg = s.assistant_message(status, stop_reason, error.clone());
        let pending = PendingSave {
            result: UnsavedRun { run_id: s.run_id.clone(), message: msg, error: String::new() },
            run_status: run_status.into(),
            user_text: self.user_text.clone(),
        };
        let saved = retain_final(&s.inner, pending).await;
        let failed_save = saved.is_err();
        let title = match saved {
            Ok(title) => title,
            Err(_) => {
                s.emit(AgentEventPayload::RunUnsaved {
                    message: "Answer not saved. Retry save or copy the answer before discarding it.".into(),
                    parts: s.parts(),
                });
                None
            }
        };

        let parts = s.parts();
        if !failed_save {
            match outcome {
                Outcome::Completed { finish } => {
                    s.emit(AgentEventPayload::RunCompleted { finish_reason: finish, title, parts })
                }
                Outcome::Cancelled => s.emit(AgentEventPayload::RunCancelled { parts }),
                Outcome::Failed(e) => {
                    let retryable = matches!(&e, AppError::Provider(p) if p.retryable());
                    s.emit(AgentEventPayload::RunFailed {
                        code: e.code(),
                        message: redact(&e.to_string()),
                        retryable,
                        parts,
                    });
                }
            }
        }

        s.inner.approvals.forget_run(&s.run_id);
        s.inner.frontend_waiters.lock().unwrap().retain(|(run, _), _| run != &s.run_id);
        s.inner.runs.lock().unwrap().remove(&s.run_id);
        s.inner.external.lock().unwrap().remove(&s.run_id);
    }
}
