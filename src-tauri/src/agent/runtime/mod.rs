//! The agent runtime: runs a conversation turn to completion, independent of any UI.
//!
//! Prime owns the model loop, compaction and recursive agents. Helios resolves authority
//! before admission and owns the boundaries around that loop:
//!
//! * **Tools** use explicit call IDs and the shared prepare, approve and execute broker.
//! * **Events** from Prime (and from the tool bodies) are translated into the app's
//!   versioned [`AgentEvent`] protocol.
//! * **Persistence** of the user message, assistant checkpoints, run state and the audit trail.
//! * **Cancellation, retries and shutdown.**
//!
//! A run keeps going, and persists its result, when the window is hidden or reloaded.

mod approval_policy;
mod broker;
#[cfg(test)]
mod broker_tests;
#[cfg(all(windows, feature = "prime-runtime"))]
mod coding;
pub mod context_budget;
#[cfg(test)]
mod external;
pub mod frontend;
#[cfg(all(windows, feature = "prime-runtime"))]
mod harness_rpc;
pub mod history;
pub mod jobs;
pub mod lanes;
pub mod observation;
#[cfg(all(test, windows))]
mod pdf_tests;
#[cfg(all(windows, feature = "prime-runtime"))]
mod pi_rpc;
#[cfg(all(windows, feature = "prime-runtime"))]
mod prime;
mod profiles;
pub mod reasoning;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

#[cfg(test)]
use futures_util::StreamExt;
#[cfg(test)]
use rig_agent::{
    agent::{
        AgentBuilder, AgentHook, CompletionCallAction, CompletionCallEvent, DispatchAction, DispatchEvent, HookContext,
        MultiTurnStreamItem,
    },
    run::{patch::RequestPatch, PromptError},
    tool::{DynamicTool, ToolExecutionError, ToolOutput},
};
#[cfg(test)]
use rig_core::{
    completion::FinishReason as RigFinish,
    effect::{EffectId, EffectKind},
    message::{AssistantContent, ToolName},
    streaming::{Item, StreamEvent},
};
use rig_core::{message::Message, operation::Completion, DynModel};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use specta::Type;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use self::broker::BrokerError;
#[cfg(test)]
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
        guard::{GuardConfig, ProviderGuard, ProviderHealth},
        ProviderError, ProviderHandle, ProviderId,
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
/// Applies the user's current run limits to a copy of the base configuration when a run starts.
pub type RunTuning = Arc<dyn Fn(&mut RuntimeConfig) + Send + Sync>;
#[cfg(test)]
use super::providers::{guard::GuardError, ProviderErrorKind};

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
    /// Whether a Prime run may delegate to bounded child agents.
    pub subagents: bool,
    /// Circuit breaker and rate limiter in front of each provider (tokio-prompt-orchestrator).
    pub guard: GuardConfig,
    /// Whether screenshots captured by computer-use tools may be sent to a vision-capable model.
    /// Off until the user opts in; when off, the model receives only the text result.
    pub model_images: bool,
    /// Step limit used instead of `max_steps` when the run offers computer-use tools.
    pub computer_use_steps: usize,
    /// Tools the user switched off in Settings > Tools. Never offered to the model.
    pub disabled_tools: Vec<String>,
    /// Computer-use drivers the user selected (each is offered only once installed).
    pub drivers: crate::automation::drivers::tool::Selection,
}

#[cfg(test)]
mod generative_ui_tests {
    use super::*;

    #[test]
    fn interface_block_instructions_need_the_setting_and_a_large_known_window() {
        assert!(offers_generative_ui(true, false, 65_536));
        assert!(offers_generative_ui(true, false, GENERATIVE_UI_MIN_WINDOW));
        assert!(!offers_generative_ui(true, false, GENERATIVE_UI_MIN_WINDOW - 1));
        // An unknown window is budgeted as 4096, so it never gets them.
        assert!(!offers_generative_ui(true, false, context_budget::capacity(None, None).0));
        assert!(!offers_generative_ui(false, false, 1_000_000));
        // Pi's own model and window are not visible here.
        assert!(offers_generative_ui(true, true, 4096));
        assert!(!offers_generative_ui(false, true, 4096));
    }

    #[test]
    fn the_embedded_instructions_name_the_fence_the_webview_renders() {
        assert!(GENERATIVE_UI_PROMPT.contains("```openui-lang"));
        assert!(GENERATIVE_UI_PROMPT.contains("Stack("));
    }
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
        rt.inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(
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
        rt.inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(
            "r1".into(),
            ActiveRun {
                conversation_id: "c1".into(),
                token: CancellationToken::new(),
                persistence_error: Arc::new(Mutex::new(None)),
            },
        );
        let inner = rt.inner.clone();
        *rt.inner.exit_observed.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(move || {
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
                coding_execution_drained: false,
                coding_state: None,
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
                inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove("r1");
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
            config: RuntimeConfig::default(),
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
            approval_policy: approval_policy::RunApprovalPolicy::review_each_action(),
            token: CancellationToken::new(),
            persistence_error: Arc::new(Mutex::new(None)),
            tool_active: Arc::new(AtomicUsize::new(0)),
            native_work: Mutex::new(Vec::new()),
            image_work: tokio::sync::Mutex::new(()),
            state: Mutex::new(RunState::default()),
        };
        let mut action = Box::pin(shared.run_frontend_tool("call_ui", "app_set_theme", json!({"theme":"light"})));
        // Poll the real future until dispatch, keeping ownership here rather than in the scheduler.
        tokio::time::timeout(
            Duration::from_secs(2),
            futures_util::future::poll_fn(|cx| {
                let polled = action.as_mut().poll(cx);
                assert!(
                    polled.is_pending(),
                    "unexpected action completion: {polled:?}; {:?}",
                    shared.persistence_error.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
                );
                if rt.inner.frontend_waiters.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_empty() {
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
        let warning = shared.persistence_error.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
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
        rt.inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(
            "run".into(),
            ActiveRun {
                conversation_id: "c".into(),
                token: CancellationToken::new(),
                persistence_error: Arc::new(Mutex::new(None)),
            },
        );
        assert!(rt.prepare_data_change().await.is_err());
        assert!(!rt.inner.stopping.load(Ordering::SeqCst));
        rt.inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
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
        rt.inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(
            "run".into(),
            ActiveRun {
                conversation_id: "c".into(),
                token: CancellationToken::new(),
                persistence_error: Arc::new(Mutex::new(None)),
            },
        );
        assert!(rt.select_branch("c".into(), "head".into()).await.is_err());
        assert!(rt.fork_conversation("c".into(), "head".into()).await.is_err());
        rt.inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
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
            coding_execution_drained: false,
            coding_state: None,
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
        rt.inner
            .early_cancels
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push_back(("expired".into(), Instant::now() - Duration::from_secs(61)));
        assert!(!rt.take_early_cancel("new"));
        rt.cancel_run("other");
        assert!(!rt.take_early_cancel("new"));
        assert!(rt.take_early_cancel("other"));
        assert!(!rt.take_early_cancel("other"));
        rt.inner
            .early_cancels
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push_back(("expired".into(), Instant::now() - Duration::from_secs(61)));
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
            subagents: true,
            guard: GuardConfig::default(),
            model_images: false,
            computer_use_steps: 40,
            disabled_tools: Vec::new(),
            drivers: Default::default(),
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

/// Maximum running, starting and retained-unsaved runs admitted app-wide.
const MAX_ACTIVE_RUNS: usize = 16;

/// Instructions that teach the model the interface blocks of the app. Generated from the component
/// library by `pnpm genui:prompt`; app-authored, so it is trusted prompt text (unlike app context).
const GENERATIVE_UI_PROMPT: &str = include_str!("../generative_ui_prompt.md");

/// The instructions cost over a thousand tokens on every run, so a model whose context window is
/// unknown (the budget then assumes 4096) or small does not get them. Pi supplies its own model
/// and window, which this app cannot see, so it always does.
const GENERATIVE_UI_MIN_WINDOW: u64 = 32_768;

fn offers_generative_ui(enabled: bool, pi_engine: bool, window: u64) -> bool {
    enabled && (pi_engine || window >= GENERATIVE_UI_MIN_WINDOW)
}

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
    coding_execution_drained: bool,
    coding_state: Option<crate::storage::coding_workspaces::CodingSnapshot>,
}

async fn persist_final(db: &Db, pending: PendingSave) -> AppResult<Option<String>> {
    db.call(move |c| {
        let tx = c.transaction()?;
        let msg = &pending.result.message;
        messages::upsert(&tx, msg)?;
        audit::run_finished(&tx, &pending.result.run_id, &pending.run_status, msg.error.as_deref())?;
        crate::storage::coding_workspaces::finalize_run(&tx, &pending.result.run_id, pending.coding_execution_drained)?;
        if let Some(state) = &pending.coding_state {
            crate::storage::coding_workspaces::record_snapshot(&tx, state)?;
        }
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
            inner
                .pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(pending.result.run_id.clone(), pending);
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
    guard: Arc<ProviderGuard>,
    config: RuntimeConfig,
    tuning: Mutex<Option<RunTuning>>,
    runs: Mutex<HashMap<String, ActiveRun>>,
    pending: Mutex<HashMap<String, PendingSave>>,
    jobs: Mutex<HashMap<String, jobs::JobControl>>,
    voice: Arc<crate::voice::Registry>,
    mcp: Arc<crate::integrations::client::Registry>,
    automation: Arc<crate::automation::Registry>,
    driver_sessions: crate::automation::drivers::session::Registry,
    automation_stopping: Mutex<HashSet<String>>,
    #[cfg(test)]
    media_endpoint: Mutex<Option<String>>,
    #[cfg(test)]
    parent_admission_pause: Mutex<Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>>,
    closing_temporary: Mutex<HashSet<String>>,
    changing_profiles: Mutex<HashSet<crate::storage::agent_profiles::AgentProfileId>>,
    vectors: Mutex<Option<Arc<crate::vector::VectorStore>>>,
    #[cfg(all(windows, feature = "prime-runtime"))]
    prime_installation: Mutex<Option<Arc<coding::PrimeInstallation>>>,
    lifecycle: tokio::sync::Mutex<()>,
    workspace_access: Mutex<HashMap<String, Arc<tokio::sync::RwLock<u64>>>>,
    stopping: AtomicBool,
    early_cancels: Mutex<VecDeque<(String, Instant)>>,
    /// Frontend tool calls waiting for the webview to report a result.
    frontend_waiters: Mutex<HashMap<FrontendKey, oneshot::Sender<FrontendToolOutcome>>>,
    #[cfg(test)]
    /// Reference harness runs used only by contract tests.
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
            runtime.check_profile_admission(&id)?;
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
            self.inner
                .closing_temporary
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .extend(ids.iter().cloned());
            for id in &ids {
                self.cancel_conversation(id);
                let jobs: Vec<_> = self
                    .inner
                    .jobs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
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
            self.inner
                .runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .values()
                .any(|r| r.conversation_id == *id)
                || self
                    .inner
                    .jobs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .values()
                    .any(|j| j.snapshot.conversation_id.as_deref() == Some(id) && !j.finished)
        }) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let _guard = self.inner.lifecycle.lock().await;
        self.inner
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|_, p| !ids.contains(&p.result.message.conversation_id));
        self.inner
            .observations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|_, o| !ids.contains(&o.conversation_id));
        self.inner
            .jobs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|_, j| !j.snapshot.conversation_id.as_ref().is_some_and(|id| ids.contains(id)));
        for id in &ids {
            self.inner.mcp.drain(Some(id), None).await?;
            self.inner.automation.drain(Some(id)).await;
            self.inner.db.discard_temporary(id)?;
            self.inner.workspace_access.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(id);
        }
        Ok(ids)
    }
    /// Lets settings adjust the limits of runs that start afterwards. A run keeps the limits it
    /// started with, so its approvals and budgets never change underneath it.
    pub fn set_run_tuning(&self, tuning: RunTuning) {
        *self.inner.tuning.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tuning);
    }

    pub fn driver_sessions(&self) -> crate::automation::drivers::session::Registry {
        self.inner.driver_sessions.clone()
    }

    pub fn new(
        db: Db,
        secrets: Arc<dyn SecretStore>,
        tools: Arc<ToolRegistry>,
        observer: Option<Observer>,
        config: RuntimeConfig,
    ) -> Self {
        let approvals = Arc::new(ApprovalManager::new(config.approval_ttl));
        let guard = Arc::new(ProviderGuard::new(config.guard.clone()));
        Self {
            inner: Arc::new(Inner {
                db,
                secrets,
                tools,
                approvals,
                observer,
                guard,
                config,
                tuning: Mutex::new(None),
                runs: Mutex::new(HashMap::new()),
                pending: Mutex::new(HashMap::new()),
                jobs: Mutex::new(HashMap::new()),
                voice: Arc::new(crate::voice::Registry::default()),
                mcp: Arc::new(crate::integrations::client::Registry::default()),
                automation: Arc::new(crate::automation::Registry::default()),
                driver_sessions: crate::automation::drivers::session::Registry::default(),
                automation_stopping: Mutex::new(HashSet::new()),
                #[cfg(test)]
                media_endpoint: Mutex::new(None),
                #[cfg(test)]
                parent_admission_pause: Mutex::new(None),
                closing_temporary: Mutex::new(HashSet::new()),
                changing_profiles: Mutex::new(HashSet::new()),
                vectors: Mutex::new(None),
                #[cfg(all(windows, feature = "prime-runtime"))]
                prime_installation: Mutex::new(None),
                lifecycle: tokio::sync::Mutex::new(()),
                workspace_access: Mutex::new(HashMap::new()),
                stopping: AtomicBool::new(false),
                early_cancels: Mutex::new(VecDeque::new()),
                frontend_waiters: Mutex::new(HashMap::new()),
                #[cfg(test)]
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
        let waiter = self
            .inner
            .frontend_waiters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&(run_id.to_string(), tool_call_id.to_string()));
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
            .unwrap_or_else(std::sync::PoisonError::into_inner)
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
                if !rt
                    .inner
                    .automation_stopping
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(owner.clone())
                {
                    return Err(AppError::InvalidInput("Automation is already stopping.".into()));
                }
                let jobs = rt.cancel_automation_jobs(&owner);
                let runs = rt
                    .inner
                    .runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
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
            while jobs.iter().any(|id| {
                rt.inner
                    .jobs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(id)
                    .is_some_and(|j| !j.finished)
            }) || runs
                .iter()
                .any(|id| rt.inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains_key(id))
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            // A cancelled pending start may have installed a now-cancelled slot while draining.
            rt.inner.automation.drain(Some(&owner)).await;
            let _guard = rt.inner.lifecycle.lock().await;
            rt.inner.automation_stopping.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&owner);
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
        *self.inner.media_endpoint.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(endpoint);
    }
    #[cfg(test)]
    pub(crate) fn pause_parent_admission(&self) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (entered, observe) = oneshot::channel();
        let (resume, wait) = oneshot::channel();
        *self.inner.parent_admission_pause.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some((entered, wait));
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
        while self.inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains_key(id) {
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
        self.inner
            .runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .any(|r| r.conversation_id == conversation_id)
            || self.has_capability(conversation_id)
    }

    pub fn active_run_count(&self) -> usize {
        self.inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len()
    }

    pub fn unsaved_runs(&self) -> Vec<UnsavedRun> {
        self.inner
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .map(|p| p.result.clone())
            .collect()
    }

    pub fn ensure_saved(&self) -> AppResult<()> {
        if self.inner.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_empty()
            && !self.unsaved_capabilities()
        {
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
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(run_id)
            .cloned()
            .ok_or_else(|| AppError::NotFound("No unsaved answer for this run.".into()))?;
        persist_final(&self.inner.db.for_conversation(&pending.result.message.conversation_id)?, pending).await?;
        self.inner.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(run_id);
        Ok(())
    }

    pub async fn discard_unsaved(&self, run_id: &str) -> AppResult<()> {
        let _guard = self.inner.lifecycle.lock().await;
        let pending = self
            .inner
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(run_id)
            .cloned()
            .ok_or_else(|| AppError::NotFound("No unsaved answer for this run.".into()))?;
        let run = run_id.to_string();
        self.inner
            .db
            .for_conversation(&pending.result.message.conversation_id)?
            .call(move |conn| crate::storage::coding_workspaces::finalize_run(conn, &run, false))
            .await?;
        let mut pending = self.inner.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        pending.remove(run_id).ok_or_else(|| AppError::NotFound("No unsaved answer for this run.".into()))?;
        Ok(())
    }

    pub async fn delete_conversation(&self, id: &str) -> AppResult<()> {
        let runtime = self.clone();
        let id = id.to_string();
        // The lifecycle fence survives a webview dropping its IPC future.
        tokio::spawn(async move { runtime.delete_conversation_owned(&id).await })
            .await
            .map_err(|_| AppError::Internal("Conversation deletion stopped unexpectedly.".into()))?
    }
    async fn delete_conversation_owned(&self, id: &str) -> AppResult<()> {
        if self.inner.db.is_temporary(id) {
            self.close_temporary_ids(vec![id.into()]).await?;
            return Ok(());
        }
        let _guard = self.inner.lifecycle.lock().await;
        if self.inner.stopping.load(Ordering::SeqCst) {
            return Err(AppError::InvalidInput("The app is preparing to restart.".into()));
        }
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
                #[cfg(all(windows, feature = "prime-runtime"))]
                let checkpoints = crate::storage::prime_sessions::conversation_checkpoint_ids(c, &id)?;
                #[cfg(all(windows, feature = "prime-runtime"))]
                let mut coding_removals = Vec::new();
                #[cfg(all(windows, feature = "prime-runtime"))]
                if let Some(profile) = c.path().and_then(|path| std::path::Path::new(path).parent()) {
                    let parent = profile.join("coding-workspaces");
                    if parent.try_exists()? {
                        for workspace in crate::storage::coding_workspaces::owned_ids(c, &id)? {
                            let workspace = uuid::Uuid::parse_str(&workspace)
                                .map_err(|_| AppError::Security("Coding cleanup identity is invalid.".into()))?;
                            if let Some(removal) =
                                crate::agent::prime::checkout_lifecycle::stage_removal(&parent, workspace, Some(&id))
                                    .map_err(|error| AppError::Internal(format!("Coding cleanup failed: {error}")))?
                            {
                                coding_removals.push(removal);
                            }
                        }
                    }
                }
                conversations::delete(c, &id)?;
                #[cfg(all(windows, feature = "prime-runtime"))]
                for removal in coding_removals {
                    removal.commit().map_err(|error| AppError::Internal(format!("Coding cleanup failed: {error}")))?;
                }
                if let Some(profile) =
                    c.path().and_then(|p| std::path::Path::new(p).parent()).map(std::path::Path::to_path_buf)
                {
                    crate::storage::assets::cleanup(c, &profile)?;
                    #[cfg(all(windows, feature = "prime-runtime"))]
                    crate::agent::prime::checkpoint_lifecycle::remove_deleted(c, &profile, checkpoints)
                        .map_err(|error| AppError::Internal(format!("Prime checkpoint cleanup failed: {error}")))?;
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
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .filter(|job| {
                matches!(job.snapshot.capability.as_str(), "python-analysis" | "coding-checkout" | "coding-apply")
                    && job.snapshot.conversation_id.as_deref() == Some(id)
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
        self.inner
            .workspace_access
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(id.to_owned())
            .or_default()
            .clone()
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
        if let Some(after_observation) =
            self.inner.exit_observed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()
        {
            after_observation();
        }
        let result = if active == 0 {
            self.ensure_saved()
        } else {
            Err(AppError::InvalidInput("The assistant is still saving. Please try again.".into()))
        };
        if result.is_err() {
            self.inner.stopping.store(false, Ordering::SeqCst);
        } else if let Err(error) = self.close_temporary_chats(None).await {
            self.resume_after_failed_exit();
            return Err(error);
        }
        result
    }

    /// Request cancellation. Safe to call before `start_run` has returned or after the run ended.
    pub fn cancel_run(&self, run_id: &str) {
        let token = self
            .inner
            .runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(run_id)
            .map(|r| r.token.cancel());
        match token {
            Some(()) => {
                self.inner.approvals.cancel_run(run_id);
            }
            None => {
                let mut q = self.inner.early_cancels.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                q.retain(|(_, at)| at.elapsed() < Duration::from_secs(60));
                if q.len() >= 64 {
                    if let Some((evicted, _)) = q.pop_front() {
                        tracing::warn!(
                            evicted_run_id = %evicted,
                            new_run_id = %run_id,
                            "early cancel buffer full; evicted oldest pending cancel"
                        );
                    }
                }
                q.push_back((run_id.to_string(), Instant::now()));
            }
        }
    }

    /// Cancel every active run of a conversation (e.g. because it is being deleted).
    pub fn cancel_conversation(&self, conversation_id: &str) {
        let ids: Vec<String> = {
            let runs = self.inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            runs.iter().filter(|(_, r)| r.conversation_id == conversation_id).map(|(id, _)| id.clone()).collect()
        };
        for id in ids {
            self.cancel_run(&id);
        }
    }

    fn take_early_cancel(&self, run_id: &str) -> bool {
        let mut q = self.inner.early_cancels.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let found = q.iter().any(|(id, at)| id == run_id && at.elapsed() < Duration::from_secs(60));
        q.retain(|(id, at)| id != run_id && at.elapsed() < Duration::from_secs(60));
        found
    }

    /// Cancel everything and wait (bounded) for runs to wind down. Called on quit.
    pub async fn shutdown(&self, timeout: Duration) {
        let tokens: Vec<_> = self
            .inner
            .runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|(id, r)| (id.clone(), r.token.clone()))
            .collect();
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
        let conversation = run_id.as_ref().and_then(|id| {
            self.inner
                .runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(id)
                .map(|r| r.conversation_id.clone())
        });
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
                if let Some(active) =
                    self.inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&run)
                {
                    *active.persistence_error.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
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
        self.inner
            .observations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .find(|s| s.conversation_id == conversation_id)
            .cloned()
    }

    pub fn check_frontend_owner(&self, run_id: &str, caller: &str) -> AppResult<()> {
        if self
            .inner
            .observations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(run_id)
            .is_some_and(|s| s.owner_window == caller && s.terminal.is_none())
        {
            Ok(())
        } else {
            Err(AppError::Security("Only the window that started this run may answer its interface tools.".into()))
        }
    }

    pub async fn start_run_owned(&self, req: StartRunRequest, sink: Arc<dyn EventSink>, owner: &str) -> AppResult<()> {
        let runtime = self.clone();
        let owner = owner.to_string();
        // Admission includes blocking persistence and managed setup. A closed
        // receiving window cannot detach those from their lifecycle fence.
        tokio::spawn(async move { runtime.start_run_admitted(req, sink, &owner, None).await })
            .await
            .map_err(|_| AppError::Internal("Run admission stopped unexpectedly.".into()))?
    }
    async fn start_run_admitted(
        &self,
        req: StartRunRequest,
        sink: Arc<dyn EventSink>,
        owner: &str,
        parent: Option<&jobs::JobContext>,
    ) -> AppResult<()> {
        #[cfg(all(windows, feature = "prime-runtime"))]
        {
            #[cfg(test)]
            if !self.native_prime_available() {
                return self.start_run_inner(req, sink, owner, parent, RunDriver::Rig).await;
            }
            return self.start_run_inner(req, sink, owner, parent, RunDriver::InstalledPrime).await;
        }
        #[cfg(all(test, not(all(windows, feature = "prime-runtime"))))]
        return self.start_run_inner(req, sink, owner, parent, RunDriver::Rig).await;
        #[cfg(all(not(test), not(all(windows, feature = "prime-runtime"))))]
        Err(AppError::NotConfigured(
            "This build does not include the Windows Prime runtime. Install a compatible Helios build.".into(),
        ))
    }

    /// Every driver uses the same admission, ownership, broker and save pipeline.
    #[cfg(any(test, all(windows, feature = "prime-runtime")))]
    async fn start_run_inner(
        &self,
        mut req: StartRunRequest,
        sink: Arc<dyn EventSink>,
        owner: &str,
        parent: Option<&jobs::JobContext>,
        driver: RunDriver,
    ) -> AppResult<()> {
        #[cfg(all(windows, feature = "prime-runtime"))]
        let mut driver = driver;
        let inner = &self.inner;
        let _guard = inner.lifecycle.lock().await;
        if inner
            .closing_temporary
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(&req.conversation_id)
        {
            return Err(AppError::NotFound("Temporary chat has closed.".into()));
        }
        let owns = parent.is_some_and(|p| p.owns(self, &req.conversation_id));
        if parent.is_some() && !owns {
            return Err(AppError::Security("Voice session no longer owns this conversation.".into()));
        }
        #[cfg(test)]
        if parent.is_some() {
            let pause = inner.parent_admission_pause.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
            if let Some((entered, resume)) = pause {
                let _ = entered.send(());
                let _ = resume.await;
            }
        }
        if self
            .inner
            .runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .any(|r| r.conversation_id == req.conversation_id)
            || (self.has_capability(&req.conversation_id) && !owns)
        {
            return Err(AppError::InvalidInput("The assistant is already responding in this conversation. Stop it or wait before sending another message.".into()));
        }
        if inner.stopping.load(Ordering::SeqCst) {
            return Err(AppError::InvalidInput("The app is preparing to exit.".into()));
        }
        {
            let pending = inner.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if pending.values().any(|p| p.result.message.conversation_id == req.conversation_id) {
                return Err(AppError::InvalidInput(
                    "Answer not saved. Retry save or discard it before sending another message.".into(),
                ));
            }
            // Retained unsaved answers deliberately share the cap: they hold their bytes in memory and are
            // never evicted, so a full set refuses new work until the user saves or discards one.
            if pending.len() + inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len()
                >= MAX_ACTIVE_RUNS
            {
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
        // Resolve the engine under lifecycle admission. Parent-owned runs need contained authority,
        // and a Coding repository must use Prime's private checkout rather than the original workspace.
        #[cfg(all(windows, feature = "prime-runtime"))]
        if parent.is_none() && matches!(&driver, RunDriver::InstalledPrime) {
            let needs_private_checkout = inner.db.for_conversation(&req.conversation_id)?.with(|conn| {
                let conversation = conversations::get(conn, &req.conversation_id)?;
                Ok(conversation.profile_id == crate::storage::agent_profiles::AgentProfileId::Coding
                    && conversation.workspace_path.is_some())
            })?;
            if !needs_private_checkout {
                if let Some(config) = self.pi_run_config()? {
                    driver = RunDriver::PiRpc(Box::new(config));
                } else if let Some(config) = self.harness_run_config(&req)? {
                    driver = RunDriver::Harness(Box::new(config));
                }
            }
        }
        #[cfg(all(windows, feature = "prime-runtime"))]
        let coding_workspace_lease = if matches!(&driver, RunDriver::InstalledPrime) {
            let (config, checkout) = self.installed_prime_turn(&req, parent).await?;
            driver = RunDriver::Prime(Box::new(config));
            checkout
        } else {
            None
        };
        let mcp_tools = self.integration_tools();
        let mut native: Vec<&str> = inner.tools.all().iter().chain(mcp_tools.iter()).map(|t| t.name()).collect();
        native.push("propose_memory");
        native.extend(["generate_image", "edit_image", "run_python_analysis"]);
        native.extend(super::tools::automation::NAMES);
        #[cfg(all(windows, feature = "prime-runtime"))]
        if matches!(&driver, RunDriver::Prime(_)) {
            native.push(pa_types::ai::PYTHON_TOOL_NAME);
        }
        #[cfg(all(windows, feature = "prime-runtime"))]
        let pi_engine = matches!(&driver, RunDriver::PiRpc(_));
        #[cfg(not(all(windows, feature = "prime-runtime")))]
        let pi_engine = false;
        if pi_engine {
            // Pi brings its own tools; the app interface tools are not offered to it.
            req.frontend_tools.clear();
        }
        frontend::validate_tools(&req.frontend_tools, &native)?;
        frontend::validate_context(&req.context)?;

        let conv_id = req.conversation_id.clone();
        let store = inner.db.for_conversation(&conv_id)?;
        self.check_profile_admission(&conv_id)?;
        if inner.db.is_temporary(&conv_id) {
            inner.db.copy_configuration(&store)?;
        }
        let text_for_context = text.clone();
        let (conversation, assembly, endpoints, _profile_policy, credential_epochs) = store
            .call(move |c| {
                let conv = conversations::get(c, &conv_id)?;
                if crate::storage::context::is_library(c, &conv_id)? {
                    return Err(AppError::Security("Project libraries cannot run chat or tools.".into()));
                }
                let assembly = crate::storage::context::assemble(c, &conv_id, &text_for_context)?;
                let profile = crate::storage::agent_profiles::get(c, conv.profile_id)?;
                let epochs = kv::get::<HashMap<String, String>>(c, "providerCredentialEpochs")?.unwrap_or_default();
                Ok((conv, assembly, endpoint_overrides(c)?, profile, epochs))
            })
            .await?;

        req.frontend_tools.retain(|t| assembly.tools.as_ref().is_none_or(|names| names.contains(&t.name)));
        // Pi talks to its own model with its own sign-in: the provider choice and keys of this app
        // are not used. The handle below is inert (it never makes a request) and only fills the field.
        #[cfg(all(windows, feature = "prime-runtime"))]
        let pi_model = match &driver {
            RunDriver::PiRpc(config) => Some(config.model_label.clone()),
            _ => None,
        };
        #[cfg(not(all(windows, feature = "prime-runtime")))]
        let pi_model: Option<String> = None;
        let (provider_id, model_name, model) = if let Some(label) = pi_model {
            let model = ProviderHandle::new(ProviderId::OpenAi, "pi-engine-unused", None)?.completion_model(&label);
            (ProviderId::OpenAi, label, model)
        } else {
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
            (provider_id, model_name, model)
        };
        let provider_label = if pi_engine { "pi".to_string() } else { provider_id.as_str().to_string() };
        #[cfg(all(windows, feature = "prime-runtime"))]
        let prime_provider_route = super::tools::hash_params(&serde_json::json!({
            "provider": provider_id.as_str(),
            "model": model_name,
            "endpoint": endpoints.get(provider_id.as_str()).map(String::as_str).unwrap_or_else(|| provider_id.default_endpoint()),
            "credentialEpoch": credential_epochs.get(provider_id.as_str()),
        }));
        #[cfg(not(all(windows, feature = "prime-runtime")))]
        let _ = credential_epochs;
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

        let workspace = conversation.workspace_path.as_deref().and_then(|p| Workspace::open(p).ok());
        #[cfg(all(windows, feature = "prime-runtime"))]
        let workspace = match &mut driver {
            RunDriver::Prime(config) => {
                config.profile_id = _profile_policy.id.as_str().into();
                config.grants_revision = u64::try_from(_profile_policy.revision)
                    .map_err(|_| AppError::Security("Invalid profile policy revision.".into()))?;
                config.original_repository = workspace.as_ref().map(|workspace| workspace.root().to_path_buf());
                config.private_checkout.as_ref().map(Workspace::open).transpose()?
            }
            _ => workspace,
        };
        // Resolve fallible metadata before inserting into `inner.runs` so no early `?` can leak an ActiveRun.
        let profile = store.profile_path()?;
        let reasoning = store.with(|c| Ok(crate::storage::context::config(c, &conversation.id)?.reasoning))?;
        // Admission is held through registration and persistence; a second caller cannot supersede it.
        if inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains_key(&req.run_id) {
            return Err(AppError::InvalidInput("run id is already in use".into()));
        }
        let token = match parent {
            Some(parent) => parent.register_child(self, &req.conversation_id, &req.run_id)?,
            None => CancellationToken::new(),
        };
        let persistence_error = Arc::new(Mutex::new(None));
        {
            let mut runs = inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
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
                (req.user_message.clone(), provider_label.clone(), model_name.clone());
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
                    audit::run_started(&tx, &run_id, &conv_id, &assistant_id, &provider_name, &model_label)?;
                    #[cfg(all(windows, feature = "prime-runtime"))]
                    if let Some(checkout) = coding_workspace_lease {
                        crate::storage::coding_workspaces::attach_run(&tx,&checkout,&run_id)?;
                    }
                    conversations::set_head(&tx, &conv_id, &assistant_id)?;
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
                inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&req.run_id);
                return Err(e);
            }
        };

        // The branch ends with the user message just stored: it is the prompt, the rest history.
        let mut conversation_messages = branch;
        let prompt = conversation_messages.pop().unwrap_or_else(|| Message::user(text.clone()));

        let workspace_display = workspace.as_ref().map(|w| w.root().to_string_lossy().into_owned());
        let advertise_file_tools = !inner.tools.all().is_empty();
        #[cfg(all(windows, feature = "prime-runtime"))]
        let advertise_file_tools =
            advertise_file_tools && !matches!(&driver, RunDriver::Prime(_) | RunDriver::PiRpc(_));
        let mut system_tokens = context_budget::system_tokens(
            Some(assembly.instructions.as_str()),
            workspace_display.as_deref(),
            advertise_file_tools,
        );
        let mut system = history::system_prompt(
            Some(assembly.instructions.as_str()),
            workspace_display.as_deref(),
            advertise_file_tools,
        );
        let (window, _) = context_budget::capacity(conversation.model_settings.context_window, cached_capacity);
        let generative_ui = offers_generative_ui(
            inner.db.with(|c| crate::settings::load(c)).map(|settings| settings.generative_ui).unwrap_or(true),
            pi_engine,
            window,
        );
        let app_sections = [
            frontend::context_prompt(&req.context),
            frontend::tools_prompt(&req.frontend_tools),
            generative_ui.then(|| GENERATIVE_UI_PROMPT.trim().to_string()),
            // Installed plugin skills: labelled, untrusted reference text (never the verified Prime assets).
            // Read from the profile database: temporary chats copy configuration only, not plugin rows.
            crate::plugins::skills_prompt(&inner.db),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        for section in &app_sections {
            system_tokens += context_budget::app_section_tokens(section) + 2;
            system.push_str("\n\n");
            system.push_str(section);
        }
        let workspace_access = self.workspace_access(&conversation.id);
        let workspace_generation = *workspace_access.read().await;
        let approval_policy = approval_policy::RunApprovalPolicy::review_each_action();
        let mut run_config = inner.config.clone();
        let tuning = inner.tuning.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        if let Some(tune) = tuning {
            tune(&mut run_config);
        }
        #[cfg(all(windows, feature = "prime-runtime"))]
        let approval_policy = match &driver {
            RunDriver::Prime(config) => approval_policy::RunApprovalPolicy::contained(
                _profile_policy.approval_mode,
                json!({
                    "runId":req.run_id,"conversationId":conversation.id,"profileId":_profile_policy.id,
                    "profileRevision":_profile_policy.revision,"branchId":config.branch_id,"workspaceId":config.workspace_id,
                    "privateCheckout":config.private_checkout,"scratch":config.scratch,
                    "tools":native.iter().filter(|name| assembly.tools.as_ref().is_none_or(|tools| tools.iter().any(|tool| tool == **name))).collect::<Vec<_>>(),
                    "maximumActions":run_config.max_steps,
                    "executionPolicy":"mxc-child-process-job-v1",
                    "pythonStatePolicy":"mxc-python-state-v1","maximumStateBytes":8388608,"maximumStateOperationsPerAction":2,
                }),
            ),
            _ => approval_policy,
        };
        let sink = Arc::new(observation::ObservationSink::new(&req, owner, sink, inner.observations.clone()));
        let shared = Arc::new(RunShared {
            db: store.clone(),
            inner: inner.clone(),
            config: run_config,
            sink,
            run_id: req.run_id,
            conversation_id: conversation.id.clone(),
            assistant_id: req.assistant_message_id,
            user_id: req.user_message.id,
            provider: provider_label,
            model_name: model_name.clone(),
            workspace,
            workspace_access,
            workspace_generation,
            approval_policy,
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
        let task = RunTask {
            #[cfg(all(windows, feature = "prime-runtime"))]
            prime_provider_route,
            #[cfg(all(windows, feature = "prime-runtime"))]
            prime_prompt_context: prime::PromptContext {
                workspace: workspace_display,
                file_tools: advertise_file_tools,
                app_sections,
            },
            reasoning,
            #[cfg(test)]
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
        match driver {
            #[cfg(all(windows, feature = "prime-runtime"))]
            RunDriver::InstalledPrime => unreachable!("Installed Prime is resolved before run registration"),
            #[cfg(test)]
            RunDriver::Rig => {
                tokio::spawn(task.execute());
            }
            #[cfg(test)]
            RunDriver::Pi(seed) => {
                let run = external::ExternalRun::new();
                inner
                    .external
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(task.shared.run_id.clone(), run.clone());
                tokio::spawn(task.execute_external(run, seed, "piDurable"));
            }
            #[cfg(all(windows, feature = "prime-runtime"))]
            RunDriver::Prime(config) => {
                tokio::spawn(task.execute_prime(*config));
            }
            #[cfg(all(windows, feature = "prime-runtime"))]
            RunDriver::PiRpc(mut config) => {
                config.profile_id = _profile_policy.id.as_str().into();
                tokio::spawn(task.execute_pi_rpc(*config));
            }
            #[cfg(all(windows, feature = "prime-runtime"))]
            RunDriver::Harness(mut config) => {
                config.profile_id = _profile_policy.id.as_str().into();
                tokio::spawn(task.execute_harness(*config));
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
    #[cfg(test)]
    output_tokens: u32,
    proposed: HashSet<String>,
    claimed_calls: HashSet<String>,
    produced_output: bool,
    last_checkpoint: Option<Instant>,
}

impl RunState {
    fn propose(&mut self, id: &str, name: &str, args: &Value) -> bool {
        if !self.proposed.insert(id.to_string()) {
            return false;
        }
        self.produced_output = true;
        self.parts.push(MessagePart::ToolCall {
            tool_call_id: id.to_string(),
            tool_name: name.to_string(),
            args: args.clone(),
            args_text: args.to_string(),
            result: None,
            is_error: false,
        });
        true
    }
}

#[cfg(test)]
struct RigDispatchCall {
    call_id: String,
    name: String,
    args_hash: String,
}

/// One legacy driver attempt owns its mapping, so a retired bus cannot claim
/// an equal numeric effect ID minted by a later attempt.
#[derive(Default)]
#[cfg(test)]
struct RigCallMap(Mutex<HashMap<EffectId, RigDispatchCall>>);

#[cfg(test)]
impl From<BrokerError> for ToolExecutionError {
    fn from(error: BrokerError) -> Self {
        match error {
            BrokerError::Cancelled(message) => Self::cancelled(message),
            BrokerError::InvalidArguments(message) => Self::invalid_args(message),
            BrokerError::Denied(message) => Self::permission_denied(message),
            BrokerError::Rejected(message) => Self::refused(message),
            BrokerError::Expired(message) => Self::timeout(message),
            BrokerError::Failed(message) => Self::other(message),
        }
    }
}

struct RunShared {
    db: Db,
    inner: Arc<Inner>,
    /// The limits this run started with; later settings changes apply to later runs only.
    config: RuntimeConfig,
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
    approval_policy: approval_policy::RunApprovalPolicy,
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

#[cfg(test)]
impl RigCallMap {
    fn record(&self, effect: EffectId, id: &str, name: &str, args: &str) -> Result<(), String> {
        if id.is_empty() || id.len() > 200 {
            return Err("Invalid originating tool call ID".into());
        }
        let args: Value = serde_json::from_str(args).map_err(|_| "Invalid tool arguments".to_string())?;
        let mut calls = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if calls.len() >= 256 || calls.contains_key(&effect) {
            return Err("Tool dispatch identity is duplicated or exceeds its pending limit".into());
        }
        calls.insert(
            effect,
            RigDispatchCall {
                call_id: id.to_string(),
                name: name.to_string(),
                args_hash: super::tools::hash_params(&args),
            },
        );
        Ok(())
    }

    fn take(&self, effect: EffectId, name: &str, args: &Value) -> Result<String, BrokerError> {
        let call = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&effect)
            .ok_or_else(|| BrokerError::permission_denied("Missing originating dispatch identity"))?;
        if call.name != name || call.args_hash != super::tools::hash_params(args) {
            return Err(BrokerError::permission_denied("Dispatch identity does not match its tool and arguments"));
        }
        Ok(call.call_id)
    }

    fn call_id_for_context(
        &self,
        ctx: &rig_agent::tool::ToolContext,
        name: &str,
        args: &Value,
    ) -> Result<String, BrokerError> {
        let effect = ctx
            .scope::<rig_agent::bus::Dispatcher>()
            .and_then(|dispatcher| dispatcher.parent())
            .ok_or_else(|| BrokerError::permission_denied("Tool dispatch has no originating runtime scope"))?;
        self.take(effect, name, args)
    }
}

impl RunShared {
    fn emit(&self, payload: AgentEventPayload) {
        let event = {
            let mut st = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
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
        let mut st = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        st.produced_output = true;
        match st.parts.last_mut() {
            Some(MessagePart::Text { text }) => text.push_str(delta),
            _ => st.parts.push(MessagePart::Text { text: delta.to_string() }),
        }
    }

    /// Record a tool call as proposed (once) and tell the UI.
    fn ensure_proposed(&self, id: &str, name: &str, args: &Value) {
        let proposed = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).propose(id, name, args);
        if proposed {
            self.emit_proposed(id, name, args);
        }
    }

    fn emit_proposed(&self, id: &str, name: &str, args: &Value) {
        self.emit(AgentEventPayload::ToolProposed {
            tool_call_id: id.to_string(),
            tool_name: name.to_string(),
            args: args.clone(),
            args_text: args.to_string(),
        });
    }

    fn set_tool_result(&self, id: &str, result: Value, is_error: bool) {
        let mut st = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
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
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).parts.clone()
    }

    #[cfg(test)]
    fn produced_output(&self) -> bool {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).produced_output
    }

    fn assistant_message(
        &self,
        status: MessageStatus,
        stop_reason: Option<String>,
        error: Option<String>,
    ) -> StoredMessage {
        let st = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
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
    async fn checkpoint(&self) -> Result<(), BrokerError> {
        let msg = self.assistant_message(MessageStatus::Running, None, None);
        self.db.call(move |c| messages::upsert(c, &msg)).await.map_err(|e| self.persistence_failed(e, false))?;
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).last_checkpoint = Some(Instant::now());
        Ok(())
    }

    fn persistence_failed(&self, error: AppError, uncertain: bool) -> BrokerError {
        let message = if uncertain {
            format!(
                "The action may have completed, but its result could not be recorded. Do not repeat it. {}",
                redact(&error.to_string())
            )
        } else {
            format!("Saving progress failed. Further actions were stopped. {}", redact(&error.to_string()))
        };
        *self.persistence_error.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(message.clone());
        self.token.cancel();
        BrokerError::other(message)
    }
}

/// Binds Rig's exact served effect to its originating tool call before dispatch.
#[cfg(test)]
struct RunHook {
    shared: Arc<RunShared>,
    rig_calls: Arc<RigCallMap>,
    original_history: usize,
    original_omitted: usize,
    fixed_tokens: u64,
    capacity: u64,
    fallback: bool,
    output: u64,
    context_error: Arc<Mutex<Option<String>>>,
}

#[cfg(test)]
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
                    runtime_notice: None,
                });
                CompletionCallAction::patch(RequestPatch::new().history(history).max_tokens(self.output))
            }
            Err(error) => {
                *self.context_error.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(error.clone());
                CompletionCallAction::stop(error)
            }
        }
    }
    async fn on_dispatch(&self, _ctx: &HookContext, event: DispatchEvent<'_>) -> DispatchAction {
        if let EffectKind::ToolCall { name, args } = event.kind {
            let result = event
                .call_id
                .ok_or_else(|| "Missing originating tool call ID".to_string())
                .and_then(|call| self.rig_calls.record(event.id, &call.wire(), name, args));
            if let Err(error) = result {
                return DispatchAction::Deny(rig_core::error::ErrorReport::new(
                    rig_core::error::ErrorKind::Other,
                    error,
                ));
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

enum RunDriver {
    #[cfg(test)]
    Rig,
    #[cfg(test)]
    Pi(Vec<MessagePart>),
    #[cfg(all(windows, feature = "prime-runtime"))]
    Prime(Box<prime::PrimePreviewConfig>),
    #[cfg(all(windows, feature = "prime-runtime"))]
    InstalledPrime,
    /// The user's own Pi agent over its RPC protocol.
    #[cfg(all(windows, feature = "prime-runtime"))]
    PiRpc(Box<pi_rpc::PiRunConfig>),
    /// The Helios agent harness in a sidecar; its tools run here, behind the normal approvals.
    #[cfg(all(windows, feature = "prime-runtime"))]
    Harness(Box<harness_rpc::HarnessRunConfig>),
}

#[cfg(test)]
enum Attempt {
    Done(Outcome),
    Failed(AppError),
}

struct RunTask {
    #[cfg(all(windows, feature = "prime-runtime"))]
    prime_provider_route: String,
    #[cfg(all(windows, feature = "prime-runtime"))]
    prime_prompt_context: prime::PromptContext,
    #[cfg(test)]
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

#[cfg(test)]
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
    #[cfg(test)]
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

    #[cfg(test)]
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
                    runtime_notice: None,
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

    #[cfg(test)]
    async fn prepare_visual_context(&mut self) -> AppResult<()> {
        self.prepare_visual_context_with(None).await
    }

    async fn prepare_visual_context_with(
        &mut self,
        owned: Option<&dyn crate::vision::ObservationProvider>,
    ) -> AppResult<()> {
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
            let text = if let Some(owned) = owned {
                owned.describe(&key, &model, images, &self.shared.token).await?
            } else {
                crate::vision::describe_inputs(&key, &model, images, &self.shared.token).await?
            };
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

    #[cfg(test)]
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
    #[cfg(test)]
    async fn drive(&self) -> Outcome {
        let cfg = self.shared.inner.config.clone();
        let token = self.shared.token.clone();
        let guard = &self.shared.inner.guard;
        let (capacity, fallback) = self.budget_capacity();
        self.shared.emit(AgentEventPayload::ContextUpdated {
            context_window: capacity,
            fallback,
            omitted_messages: self.summarized_messages,
            runtime_notice: None,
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
        // Selected, installed computer-use drivers. Saved chats only: a driver acts on the real desktop.
        if !self.shared.conversation_id.starts_with("temporary-") {
            if let Ok(Some(profile)) = self.shared.inner.db.profile_path() {
                tools.extend(crate::automation::drivers::tool::tools_with_registry(
                    &profile,
                    self.shared.config.drivers,
                    &self.shared.inner.driver_sessions,
                ));
            }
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
                        let runs = shared.inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        // Voice-parent Stop cancels the linked token under the jobs registry.
                        let _parent_jobs = shared.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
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
                    tool.endpoint = self
                        .shared
                        .inner
                        .media_endpoint
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .clone();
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
        // The knowledge base belongs to saved Personal chats; a coding or temporary chat never sees it.
        let personal = !self.shared.conversation_id.starts_with("temporary-")
            && self
                .shared
                .db
                .with(|conn| crate::storage::agent_profiles::conversation_profile(conn, &self.shared.conversation_id))
                .is_ok_and(|profile| profile == crate::storage::agent_profiles::AgentProfileId::Personal);
        tools.retain(|tool| {
            (personal || tool.name() != super::tools::knowledge::NAME)
                && !self.shared.config.disabled_tools.iter().any(|name| name == tool.name())
                && tool.available()
                && self.allowed_tools.as_ref().is_none_or(|names| names.iter().any(|n| n == tool.name()))
        });
        tools
    }
    #[cfg(test)]
    fn build_tools(&self, rig_calls: &Arc<RigCallMap>) -> Vec<DynamicTool> {
        let available = &self.registered_tools;
        let native = available.iter().filter_map(|tool| {
            let spec = tool.spec();
            let name = ToolName::new(tool.name().to_string()).ok()?;
            let description = tool.description().to_string();
            let (shared, tool, tool_name) = (self.shared.clone(), tool.clone(), tool.name().to_string());
            let rig_calls = rig_calls.clone();
            Some(DynamicTool::new_with_context(name, description, spec.input_schema.clone(), move |ctx, args| {
                let (shared, tool, tool_name) = (shared.clone(), tool.clone(), tool_name.clone());
                let result = rig_calls
                    .call_id_for_context(ctx, &tool_name, &args)
                    .map(|id| shared.start_native_tool(id, tool, tool_name, args));
                Box::pin(async move {
                    result
                        .map_err(ToolExecutionError::from)?
                        .await
                        .unwrap_or_else(|_| Err(BrokerError::other("Native tool task ended unexpectedly")))
                        .map(ToolOutput::json)
                        .map_err(ToolExecutionError::from)
                })
            }))
        });
        // Interface tools run in the webview; the body just waits for the UI's answer.
        let interface = self.frontend_tools.iter().filter_map(|spec| {
            let name = ToolName::new(spec.name.clone()).ok()?;
            let (shared, tool_name) = (self.shared.clone(), spec.name.clone());
            let rig_calls = rig_calls.clone();
            Some(DynamicTool::new_with_context(
                name,
                spec.description.clone(),
                spec.parameters.clone(),
                move |ctx, args| {
                    let (shared, tool_name) = (shared.clone(), tool_name.clone());
                    let id = rig_calls.call_id_for_context(ctx, &tool_name, &args);
                    Box::pin(async move {
                        let id = id.map_err(ToolExecutionError::from)?;
                        shared
                            .run_frontend_tool(&id, &tool_name, args)
                            .await
                            .map(ToolOutput::json)
                            .map_err(ToolExecutionError::from)
                    })
                },
            ))
        });
        native.chain(interface).collect()
    }

    #[cfg(test)]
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
        let rig_calls = Arc::new(RigCallMap::default());
        let agent = builder.dynamic_tools(self.build_tools(&rig_calls)).build();
        let mut stream = agent
            .prompt(self.prompt.clone())
            .history(self.history.clone())
            .max_turns(cfg.max_steps)
            .tool_concurrency(1)
            .max_invalid_tool_call_retries(2)
            .add_hook(RunHook {
                shared: s.clone(),
                rig_calls,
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
            if let Some(error) = context_error.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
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
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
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
                            s.state
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .parts
                                .push(MessagePart::ReasoningSummary { text });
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
                        let mut st = s.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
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

    #[cfg(test)]
    async fn finish(&self, outcome: Outcome) {
        #[cfg(all(windows, feature = "prime-runtime"))]
        self.finish_inner(outcome, None).await;
        #[cfg(not(all(windows, feature = "prime-runtime")))]
        self.finish_inner(outcome).await;
    }

    async fn finish_inner(
        &self,
        outcome: Outcome,
        #[cfg(all(windows, feature = "prime-runtime"))] mut prime: Option<prime::PrimeFinalization>,
    ) {
        let s = &self.shared;
        s.token.cancel();
        s.inner.approvals.cancel_run(&s.run_id);
        s.drain_native_work().await;
        #[cfg(all(windows, feature = "prime-runtime"))]
        if let Some(prime) = prime.as_mut().filter(|prime| prime.execution_drained) {
            prime.capture_coding(&s.db, &s.run_id).await;
        }
        let persistence_error = s.persistence_error.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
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
        #[cfg(not(all(windows, feature = "prime-runtime")))]
        let coding_execution_drained = false;
        #[cfg(all(windows, feature = "prime-runtime"))]
        let coding_execution_drained =
            prime.as_ref().is_some_and(|prime| prime.execution_drained && !prime.coding_state_failed);
        #[cfg(not(all(windows, feature = "prime-runtime")))]
        let coding_state = None;
        #[cfg(all(windows, feature = "prime-runtime"))]
        let coding_state = prime.as_ref().and_then(|prime| prime.coding_state.clone());
        let pending = PendingSave {
            result: UnsavedRun { run_id: s.run_id.clone(), message: msg, error: String::new() },
            run_status: run_status.into(),
            user_text: self.user_text.clone(),
            coding_execution_drained,
            coding_state,
        };
        let saved = retain_final(&s.inner, pending).await;
        let failed_save = saved.is_err();
        #[cfg(all(windows, feature = "prime-runtime"))]
        if let Some(prime) = prime {
            let runtime = prime.runtime.clone();
            let notice =
                prime.after_save(!failed_save, status == MessageStatus::Complete && run_status == "completed").await;
            if let Some(mut runtime) = runtime {
                runtime.phase = if failed_save {
                    crate::agent::events::RuntimePhase::Unsaved
                } else {
                    match &outcome {
                        Outcome::Completed { .. } if status == MessageStatus::Complete => {
                            crate::agent::events::RuntimePhase::Completed
                        }
                        Outcome::Completed { .. } => crate::agent::events::RuntimePhase::Incomplete,
                        Outcome::Cancelled => crate::agent::events::RuntimePhase::Cancelled,
                        Outcome::Failed(_) => crate::agent::events::RuntimePhase::Failed,
                    }
                };
                s.emit(AgentEventPayload::RuntimeUpdated { runtime });
            }
            if !failed_save {
                let (context_window, fallback) = self.budget_capacity();
                s.emit(AgentEventPayload::ContextUpdated {
                    context_window,
                    fallback,
                    omitted_messages: 0,
                    runtime_notice: notice,
                });
            }
        }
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
        s.inner
            .frontend_waiters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|(run, _), _| run != &s.run_id);
        s.inner.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&s.run_id);
        #[cfg(test)]
        s.inner.external.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&s.run_id);
    }
}
