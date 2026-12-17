//! Helios AI: a Windows 11 floating AI assistant.
//!
//! * `agent`: provider layer (Rig), tool registry, approvals and the run loop. UI-independent.
//! * `storage`: SQLite persistence owned by Rust; the frontend only calls typed commands.
//! * `security`: credential storage, workspace path enforcement, redaction, endpoint validation.
//! * `windows`: the floating companion window, tray, and global shortcut.
//! * `commands`: the IPC surface, exported to TypeScript by tauri-specta.

// Reference drivers exist only in the test build. Keep the existing provider,
// broker and save/recovery contract fixtures without shipping their loops.
#[cfg(test)]
extern crate self as helios_ai_lib;
#[cfg(test)]
#[path = "../tests/harness_runtime.rs"]
mod harness_contract_tests;
#[cfg(test)]
#[path = "../tests/live_providers.rs"]
mod live_provider_contract_tests;
#[cfg(test)]
#[path = "../tests/providers.rs"]
mod provider_contract_tests;
#[cfg(test)]
#[path = "../tests/runtime.rs"]
mod runtime_contract_tests;
#[cfg(test)]
#[path = "../tests/workspace_context.rs"]
mod workspace_contract_tests;

pub mod accounts;
pub mod agent;
pub mod analysis;
pub mod audio_input;
pub mod automation;
pub mod capabilities;
pub mod commands;
pub mod documents;
pub mod environment;
pub mod error;
pub mod github_update;
pub mod localai;
pub mod media_audio;
pub mod media_http;
pub mod media_images;
pub mod platform;
pub mod plugins;
pub mod realtime;
pub mod research;
pub mod screenshot;
pub mod security;
pub mod settings;
pub mod shared_state;
pub mod state;
pub mod storage;
pub mod update_auth;
pub mod vector;
pub mod vision;
pub mod voice;
pub mod windows;

// Development tooling can drive the app and read its IPC traffic. It must never ship.
#[cfg(all(not(debug_assertions), any(feature = "devtools", feature = "mcp-bridge")))]
compile_error!("the `devtools` and `mcp-bridge` features are for debug builds only");

use std::sync::{Arc, Mutex, OnceLock};

use tauri::{AppHandle, Manager, RunEvent, WindowEvent};
use tauri_plugin_global_shortcut::ShortcutState;
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_window_state::AppHandleExt;

use crate::{
    agent::{
        events::{AgentEvent, AgentEventPayload},
        runtime::{AgentRuntime, Observer, RuntimeConfig},
        tools::{
            sandbox::{self, SandboxHandle, SandboxPrefs, SandboxTool},
            ToolRegistry,
        },
    },
    security::secrets::{KeyringStore, SecretStore},
    settings::SettingsStore,
    state::Secrets,
    storage::{messages, Db},
    windows::{
        companion::{
            self, Navigate, PresentationChanged, VisibilityChanged, WindowController, COMPANION, MAIN, STATE_FLAGS,
        },
        shortcut::{self, ShortcutManager, ShortcutStatusChanged},
        tray,
    },
};

/// The typed IPC contract: every command and event the frontend may use.
pub fn specta_builder() -> tauri_specta::Builder<tauri::Wry> {
    use commands::{
        accounts::*, analysis::*, app::*, assets::*, automation::*, capabilities::*, chat::*, coding::*, context::*,
        conversations::*, data::*, integrations::*, knowledge::*, local_ai::*, media::*, plugins::*, providers::*,
        research::*, vector::*,
    };
    tauri_specta::Builder::<tauri::Wry>::new()
        .commands(tauri_specta::collect_commands![
            vector_upsert,
            vector_search,
            vector_delete,
            vector_sync_status,
            knowledge_state,
            knowledge_configure,
            knowledge_add_note,
            knowledge_add_file,
            knowledge_remove,
            knowledge_search,
            automation_state,
            automation_windows,
            automation_control,
            automation_preview,
            computer_drivers,
            computer_driver_action,
            integration_state,
            integration_action,
            plugin_state,
            plugin_preview,
            plugin_action,
            schedule_state,
            schedule_action,
            analysis_runtime_status,
            install_analysis_runtime,
            analysis_action,
            artifact_page,
            artifact_versions,
            revise_artifact,
            image_action,
            image_gallery,
            list_audio_devices,
            list_voice_sessions,
            start_voice,
            voice_control,
            get_context,
            get_coding_workspace_state,
            prepare_coding_workspace,
            preview_coding_patch,
            apply_coding_patch,
            preview_memory_transfer,
            edit_context,
            create_temporary_chat,
            close_temporary_chats,
            app_ready,
            capture_screenshot,
            research_action,
            describe_attachment,
            get_capability_profile,
            test_capability_service,
            save_capability_service,
            remove_capability_key,
            list_capability_jobs,
            cancel_capability_job,
            resolve_capability_save,
            import_asset_bytes,
            pick_asset,
            read_asset,
            read_asset_preview,
            read_asset_context,
            transcribe_attachment,
            export_asset,
            set_navigation_ready,
            get_app_info,
            get_settings,
            get_pi_status,
            get_harness_status,
            check_harness_update,
            install_harness_runtime,
            get_harness_install_state,
            cancel_harness_install,
            get_sandbox_status,
            update_settings,
            set_shortcut,
            set_presentation,
            show_companion,
            hide_companion,
            fit_companion,
            show_main,
            control_main,
            set_overlay_open,
            open_external,
            quit_app,
            check_for_updates,
            check_github_update,
            install_github_update,
            get_update_auth,
            sign_in_for_updates,
            sign_out_for_updates,
            list_providers,
            save_api_key,
            remove_api_key,
            test_provider,
            list_models,
            set_provider_endpoint,
            account_proxy_status,
            account_proxy_action,
            local_ai_status,
            local_ai_action,
            local_ai_cancel,
            list_conversations,
            conversation_page,
            archived_conversation_page,
            set_conversation_archived,
            set_conversation_pinned,
            select_branch,
            fork_conversation,
            load_branch_page,
            get_conversation,
            export_conversation,
            backup_data,
            restore_data,
            reset_data,
            export_diagnostics,
            create_conversation,
            select_profile_conversation,
            rename_conversation,
            delete_conversation,
            load_thread,
            set_conversation_model,
            pick_workspace,
            clear_workspace,
            list_tools,
            start_run,
            active_run_snapshot,
            list_unsaved_runs,
            retry_run_save,
            discard_run_result,
            cancel_run,
            resolve_approval,
            submit_frontend_tool_result,
        ])
        .events(tauri_specta::collect_events![
            commands::media::VoiceChanged,
            VisibilityChanged,
            commands::capabilities::CapabilityJobChanged,
            PresentationChanged,
            Navigate,
            ShortcutStatusChanged,
            shared_state::AgentObservation,
            shared_state::SharedStateChanged
        ])
        // Timestamps are milliseconds since the epoch, far below 2^53.
        .dangerously_cast_bigints_to_number()
        // One TypeScript type per Rust type; the serialize/deserialize shapes here are identical.
        .disable_serde_phases()
}

// The bindings are regenerated by debug builds and by the `export_bindings` test; a release build
// ships the committed file and has no use for the exporter.
#[cfg(any(debug_assertions, test))]
const BINDINGS_PATH: &str = "../src/bindings.ts";

#[cfg(any(debug_assertions, test))]
fn typescript_exporter() -> specta_typescript::Typescript {
    specta_typescript::Typescript::default().header("// @ts-nocheck\n/* eslint-disable */\n// Generated by tauri-specta from the Rust command and event definitions. Do not edit.\n")
}

fn init_tracing() {
    use tracing_subscriber::{filter::filter_fn, prelude::*};
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn,helios_ai_lib=info"));
    // SDK wire diagnostics can contain peer payloads or authorization data, even at debug.
    let safe = filter_fn(|m| {
        // Network SDKs pass at warn and above so connection failures stay diagnosable; debug and trace stay dropped.
        let network = ["rmcp", "reqwest", "hyper"].iter().any(|p| m.target().starts_with(p));
        if network {
            return *m.level() <= tracing::Level::WARN;
        }
        !["sse_stream", "process_wrap", "qdrant_client", "tonic", "lance", "datafusion"]
            .iter()
            .any(|p| m.target().starts_with(p))
    });
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().with_ansi(false).with_filter(safe))
        .try_init();
}

/// The bounded exit every deliberate stop shares: cancel running agents, stop background services
/// and remember the window geometry. Fails when an unsaved answer refused to be discarded.
async fn bounded_exit(app: &AppHandle) -> crate::error::AppResult<()> {
    if let Some(runtime) = app.try_state::<AgentRuntime>() {
        runtime.prepare_exit().await?;
    }
    if let Some(vectors) = app.try_state::<Arc<vector::VectorStore>>() {
        vectors.shutdown().await;
    }
    let (finished, saved) = tokio::sync::oneshot::channel();
    let handle = app.clone();
    // The window-state plugin must query and save geometry on the UI thread.
    let _ = app.run_on_main_thread(move || {
        let _ = handle.save_window_state(STATE_FLAGS);
        let _ = finished.send(());
    });
    let _ = saved.await;
    Ok(())
}

/// Gracefully stop: cancel running agents, remember the window position, then exit.
pub fn quit(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if bounded_exit(&app).await.is_err() {
            companion::show_main(&app, None);
            return;
        }
        app.exit(0);
    });
}

/// Windows is ending the session (shutdown, restart, sign-out): the same bounded exit runs, but
/// nothing can veto the session. An unsaved answer is recovered by `mark_interrupted` at the
/// next start instead of blocking here; the process exits once cleanup returns.
#[cfg(windows)]
pub fn session_end(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(error) = bounded_exit(&app).await {
            tracing::warn!("session-end cleanup stopped: {error}");
        }
        app.exit(0);
    });
}

/// Native notifications for the moments that matter while the window is not in front: a finished
/// response, a request waiting for approval, a failure. Suppressed in fullscreen apps and games.
fn make_observer(app: AppHandle, settings: Arc<SettingsStore>) -> Observer {
    Arc::new(move |event: &AgentEvent| {
        if event.payload.is_terminal() || matches!(event.payload, AgentEventPayload::RunStarted { .. }) {
            shared_state::SharedStateChanged::history(&app, &event.conversation_id, false);
        }
        if matches!(event.payload, AgentEventPayload::RunUnsaved { .. }) {
            shared_state::SharedStateChanged::Unsaved.broadcast(&app);
        }
        let (title, body) = match &event.payload {
            AgentEventPayload::RunCompleted { .. } => {
                ("Response ready".to_string(), "Your assistant has finished responding.".to_string())
            }
            AgentEventPayload::ToolApprovalRequired { preview, .. } => {
                ("Approval needed".to_string(), format!("{}: {}", preview.action, preview.target))
            }
            AgentEventPayload::RunFailed { message, .. } => ("Request failed".to_string(), message.clone()),
            _ => return,
        };
        if !notification_allowed(&app, &settings.get()) {
            return;
        }
        let _ = app.notification().builder().title(format!("Helios AI — {title}")).body(body).show();
    })
}

/// Pure gate decision. `respect_in_front` suppresses toasts while a window is visible and
/// focused (background work); announcements the user asked for pass it.
fn toast_allowed(notifications: bool, in_front: bool, busy: bool, respect_in_front: bool) -> bool {
    notifications && !busy && !(respect_in_front && in_front)
}

fn toast_gate(app: &AppHandle, settings: &crate::settings::AppSettings, respect_in_front: bool) -> bool {
    if !settings.notifications {
        return false;
    }
    let in_front = [MAIN, COMPANION].iter().any(|label| {
        app.get_webview_window(label)
            .is_some_and(|w| w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false))
    });
    toast_allowed(settings.notifications, in_front, platform::windows::user_is_busy(), respect_in_front)
}

/// The one gate every background toast shares: the notification setting, an in-front focused
/// window and an exclusive-fullscreen or busy (Do Not Disturb) session all suppress it.
pub fn notification_allowed(app: &AppHandle, settings: &crate::settings::AppSettings) -> bool {
    toast_gate(app, settings, true)
}

fn show_toast(app: &AppHandle, title: &str, body: &str, respect_in_front: bool) -> bool {
    let allowed =
        app.try_state::<Arc<SettingsStore>>().is_some_and(|store| toast_gate(app, &store.get(), respect_in_front));
    if allowed {
        let _ = app.notification().builder().title(title).body(body).show();
    }
    allowed
}

/// Show a background toast through the shared gate. Returns whether it was shown.
pub fn gated_toast(app: &AppHandle, title: &str, body: &str) -> bool {
    show_toast(app, title, body, true)
}

/// Show a toast that announces something the user opted into while the app is in front, such as
/// the startup update check. It still honours the notifications setting and Do Not Disturb.
pub fn announce_toast(app: &AppHandle, title: &str, body: &str) -> bool {
    show_toast(app, title, body, false)
}

/// Environment variable that moves everything the app stores (database, sandbox scratch space)
/// to another folder: a portable install, or an isolated profile for automated tests. Credentials
/// stay in Windows Credential Manager either way.
pub const DATA_DIR_ENV: &str = "HELIOS_AI_DATA_DIR";

/// Where a launch activation should take the app. Jump-list and shortcut arguments map to the
/// same destinations the tray menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LaunchRoute {
    Main,
    NewConversation,
    Settings,
    Companion,
}

/// Route launch arguments. `--autostart` must stay quiet and wins over every other argument;
/// an ordinary launch (or unknown arguments) reopens the main window.
fn launch_route(args: &[String]) -> Option<LaunchRoute> {
    if args.iter().any(|arg| arg == "--autostart") {
        return None;
    }
    if args.iter().any(|arg| arg == "--new-conversation") {
        return Some(LaunchRoute::NewConversation);
    }
    if args.iter().any(|arg| arg == "--settings") {
        return Some(LaunchRoute::Settings);
    }
    if args.iter().any(|arg| arg == "--companion") {
        return Some(LaunchRoute::Companion);
    }
    Some(LaunchRoute::Main)
}

/// Act on a recorded launch destination, exactly like the tray's menu entries do.
fn route_launch(app: &AppHandle, route: LaunchRoute) {
    match route {
        LaunchRoute::Main => companion::show_main(app, None),
        LaunchRoute::NewConversation => companion::show_main(app, Some(Navigate::NewConversation)),
        LaunchRoute::Settings => {
            companion::show_main(app, Some(Navigate::Settings { section: companion::SettingsSection::General }));
        }
        LaunchRoute::Companion => companion::show(app),
    }
}

struct LaunchActivation {
    /// The destination a secondary instance asked for before setup could act on it.
    pending: Mutex<Option<LaunchRoute>>,
}

impl LaunchActivation {
    fn request(&self, args: &[String]) -> Option<LaunchRoute> {
        let route = launch_route(args)?;
        *self.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(route);
        Some(route)
    }
    #[cfg(test)]
    fn pending(&self) -> Option<LaunchRoute> {
        *self.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    fn take_pending(&self) -> Option<LaunchRoute> {
        self.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()
    }
    /// A cold start from a jump list behaves like a warm activation, so an explicit route is
    /// seeded before setup can observe it. Ordinary launches keep their existing reveal path,
    /// and `--autostart` stays quiet.
    fn seed(args: &[String]) -> Self {
        let activation = Self { pending: Mutex::new(None) };
        if let Some(route @ (LaunchRoute::NewConversation | LaunchRoute::Settings | LaunchRoute::Companion)) =
            launch_route(args)
        {
            *activation.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(route);
        }
        activation
    }
}

/// The folder for the app's own data: the per-user default, unless `override_dir` is set. An
/// override must be an absolute path, because a relative one would depend on how the app was
/// started, and a mistake here must not silently put data somewhere unexpected.
pub fn resolve_data_dir(
    default: std::path::PathBuf,
    override_dir: Option<std::ffi::OsString>,
) -> Result<std::path::PathBuf, String> {
    match override_dir.filter(|v| !v.is_empty()) {
        None => Ok(default),
        Some(dir) => {
            let dir = std::path::PathBuf::from(dir);
            if dir.is_absolute() {
                Ok(dir)
            } else {
                Err(format!("{DATA_DIR_ENV} must be an absolute path, got '{}'", dir.display()))
            }
        }
    }
}

fn resolve_startup_window_state(
    env_result: Result<Option<std::ffi::OsString>, String>,
) -> Result<Option<String>, String> {
    env_result.and_then(window_state_filename)
}

fn window_state_filename(override_dir: Option<std::ffi::OsString>) -> Result<Option<String>, String> {
    override_dir
        .filter(|v| !v.is_empty())
        .map(|dir| {
            resolve_data_dir(std::path::PathBuf::new(), Some(dir))
                .map(|profile| profile.join("window-state.json").to_string_lossy().into_owned())
        })
        .transpose()
}

/// One timing mark per setup phase; the durations feed the startup baseline in docs/perf-baseline.md.
fn startup_phase(started: std::time::Instant, phase: &'static str) {
    tracing::info!(phase, elapsed_ms = started.elapsed().as_millis() as u64, "startup phase");
}

fn setup(app: &mut tauri::App, autostart_launch: bool) -> Result<(), Box<dyn std::error::Error>> {
    let setup_started = std::time::Instant::now();
    let handle = app.handle().clone();
    let data_dir = resolve_data_dir(app.path().app_data_dir()?, environment::read("DATA_DIR")?)?;
    std::fs::create_dir_all(&data_dir)?;
    let open_started = std::time::Instant::now();
    let open = (|| {
        storage::recovery::apply_staged_reset(&data_dir)?;
        storage::recovery::apply_staged_restore(&data_dir)?;
        storage::backup::cleanup_staging(&data_dir)?;
        Db::open(&data_dir.join("companion.db"))
    })();
    let db = match open {
        Ok(db) => db,
        Err(error) => {
            startup_recovery(handle, data_dir, error);
            return Ok(());
        }
    };
    startup_phase(open_started, "storage-open");
    let reconcile_started = std::time::Instant::now();
    db.cleanup_stale_temporary()?;
    let interrupted = db.with(|c| messages::mark_interrupted(c))?;
    if interrupted > 0 {
        tracing::warn!(interrupted, "recovered runs that were interrupted by the previous shutdown");
    }
    db.with(|conn| storage::prime_sessions::reconcile_interrupted(conn))?;
    db.with(|conn| storage::coding_workspaces::reconcile_interrupted(conn))?;
    startup_phase(reconcile_started, "interrupted-reconcile");
    // Retention, the prime lifecycle sweeps, asset cleanup and the sandbox scratch purges used
    // to run inline here; they are maintenance, not prerequisites, so they now run from
    // `spawn_deferred_maintenance` once the critical path is done.
    tauri::async_runtime::spawn(storage::recovery::maintain_operational(db.clone()));
    let wiring_started = std::time::Instant::now();

    let settings = Arc::new(SettingsStore::load(db.clone())?);
    let settings_app = handle.clone();
    settings.on_commit(Arc::new(move |revision, settings| {
        shared_state::SharedStateChanged::Settings { revision, settings: Box::new(settings) }.broadcast(&settings_app);
    }));
    let credential_namespace = environment::read_string("CREDENTIAL_NAMESPACE")?;
    let secrets: Arc<dyn SecretStore> = Arc::new(KeyringStore::from_namespace(credential_namespace.as_deref())?);

    // Sandboxed commands: the tool reads the user's preferences on every call and is only offered
    // to the model while the chosen backend exists on this machine.
    let sandbox_backend = sandbox::default_backend();
    let sandbox_dir = data_dir.join("sandbox");
    let sandbox_tool = SandboxTool::new(
        sandbox_backend.clone(),
        {
            let settings = settings.clone();
            Arc::new(move || {
                let s = settings.get();
                SandboxPrefs { enabled: s.sandbox_enabled, backend: s.sandbox_backend }
            })
        },
        sandbox_dir,
    );

    // The web search toggle is read on every call, like the sandbox preferences above.
    let web_search_gate: Arc<dyn Fn() -> bool + Send + Sync> = {
        let settings = settings.clone();
        Arc::new(move || settings.get().web_search_enabled)
    };

    // Offered only in Personal chats, and only while the user has switched the knowledge base on.
    let vectors = Arc::new(vector::VectorStore::new(db.clone(), data_dir.join("vectors"), secrets.clone()));
    let knowledge_tool = agent::tools::knowledge::KnowledgeSearch::new(vectors.clone(), {
        let settings = settings.clone();
        Arc::new(move || {
            let s = settings.get();
            agent::tools::knowledge::KnowledgePrefs {
                enabled: s.knowledge_base_enabled,
                results: s.knowledge_base_results,
            }
        })
    });

    let runtime = AgentRuntime::new(
        db.clone(),
        secrets.clone(),
        Arc::new(
            ToolRegistry::builtin()
                .with(Arc::new(sandbox_tool))
                .with(Arc::new(knowledge_tool))
                .with(Arc::new(
                    agent::tools::research::ResearchTool::new(false, secrets.clone()).gated(web_search_gate.clone()),
                ))
                .with(Arc::new(
                    agent::tools::research::ResearchTool::new(true, secrets.clone()).gated(web_search_gate),
                )),
        ),
        Some(make_observer(handle.clone(), settings.clone())),
        RuntimeConfig::default(),
    );

    // Prime's run limits follow Settings > Agent. Each run reads them once, when it starts.
    runtime.set_run_tuning({
        let settings = settings.clone();
        Arc::new(move |config| {
            let s = settings.get();
            let (steps, stall, retries) = (settings::PRIME_STEPS, settings::PRIME_STALL_SECS, settings::PRIME_RETRIES);
            config.max_steps = usize::from(s.prime_max_steps.clamp(*steps.start(), *steps.end()));
            config.idle_timeout = std::time::Duration::from_secs(u64::from(
                s.prime_stall_timeout_secs.clamp(*stall.start(), *stall.end()),
            ));
            config.max_retries = u32::from(s.prime_retries.clamp(*retries.start(), *retries.end()));
            config.subagents = s.prime_subagents;
            config.model_images = s.computer_use_screenshots;
            let cu = settings::COMPUTER_USE_STEPS;
            config.computer_use_steps = usize::from(s.computer_use_steps.clamp(*cu.start(), *cu.end()));
            config.disabled_tools = s.disabled_tools.clone();
            config.drivers = automation::drivers::tool::Selection {
                desktop: match s.desktop_driver {
                    settings::DesktopDriverChoice::Off => None,
                    settings::DesktopDriverChoice::AgentDesktop => Some(automation::drivers::DriverId::AgentDesktop),
                    settings::DesktopDriverChoice::CuaDriver => Some(automation::drivers::DriverId::CuaDriver),
                },
                browser: s.browser_driver,
            };
        })
    });

    let current = settings.get();
    // Where the installer put the bundled harness runtime (absent in development builds, which use the checkout).
    agent::harness::locate::set_resource_root(app.path().resource_dir()?.join("harness-runtime"));
    // Where a harness downloaded from GitHub (Settings > Agent) is kept.
    agent::harness::locate::set_profile_dir(data_dir.clone());
    // Scratch directories of harness runs that never ended (the app was killed mid-run).
    let _ =
        std::thread::Builder::new().name("harness-scratch-sweep".into()).spawn(agent::harness::scratch::sweep_stale);
    // Harness builds that current.json no longer points to: earlier installs, and builds replaced while a chat ran.
    let build_sweep_profile = data_dir.clone();
    let _ = std::thread::Builder::new()
        .name("harness-build-sweep".into())
        .spawn(move || agent::harness::update::remove_stale_builds(&build_sweep_profile));
    #[cfg(all(windows, feature = "prime-runtime"))]
    runtime.configure_prime_installation(app.path().resource_dir()?.join("prime-runtime"))?;
    let controller = Arc::new(WindowController::new(autostart_launch, current.presentation));
    let shortcuts = Arc::new(ShortcutManager::new(&current.shortcut));

    runtime.set_vector_store(vectors.clone())?;
    vectors.start();
    app.manage(vectors);
    app.manage(db);
    app.manage(update_auth::UpdateAuth::new(&data_dir));
    app.manage(storage::recovery::DataProfile(data_dir.clone()));
    app.manage(Arc::new(agent::harness::update::HarnessInstaller::default()));
    app.manage(settings.clone());
    app.manage(Secrets(secrets));
    app.manage(state::Http);
    app.manage(SandboxHandle(sandbox_backend));
    app.manage(runtime);
    app.manage(accounts::AccountProxy::default());
    commands::accounts::start_in_background(&handle);
    app.manage(localai::LocalAi::default());
    commands::local_ai::start_in_background(&handle);
    let background_runtime = app.state::<AgentRuntime>().inner().clone();
    // Work that was mid-start when the app stopped is marked interrupted, never replayed; waiting work
    // stays queued and is re-checked against its live schedule before it can start. Must not veto startup.
    match app.state::<Db>().inner().with(|c| storage::run_queue::recover(c, storage::now_ms())) {
        Ok(0) => {}
        Ok(n) => tracing::warn!(interrupted = n, "run queue entries were interrupted by the last shutdown"),
        Err(e) => tracing::warn!(error = %e, "could not recover the run queue"),
    }
    schedules::recover(app.state::<Db>().inner(), storage::now_ms())?;
    schedules::executor::spawn(app.state::<Db>().inner().clone(), background_runtime, handle.clone());
    app.manage(controller.clone());
    if let Some(route) = app.state::<LaunchActivation>().take_pending() {
        route_launch(&handle, route);
    }
    app.manage(shortcuts.clone());
    windows::system_events::install(&handle)?;

    tray::build(&handle)?;
    shortcut::register_with_fallback(&handle, &shortcuts, &current.shortcut);
    startup_phase(wiring_started, "state-wiring");

    if let Some(w) = companion::window(&handle) {
        // The open chat follows its own setting; docking makes the dot topmost itself.
        let _ = w.set_always_on_top(current.always_on_top);
    }
    if !current.main_geometry_migrated {
        if let Some(w) = handle.get_webview_window(MAIN) {
            let (width, height) = companion::legacy_main_size(&current);
            w.set_size(tauri::LogicalSize::new(width, height))?;
        }
        tauri::async_runtime::block_on(settings.update(|s| {
            s.main_geometry_migrated = true;
            Ok(())
        }))?;
    }
    companion::reconcile_geometry(&handle);
    // Maintenance that no longer delays first paint. Spawned once everything else is wired, so
    // it cannot contend with the setup reads on the database connection.
    spawn_deferred_maintenance(app.state::<Db>().inner().clone(), data_dir);
    startup_phase(setup_started, "setup-complete");
    Ok(())
}

/// Startup maintenance that must not block the reveal: operational retention, the prime checkout
/// and checkpoint sweeps, asset cleanup and the stale sandbox scratch purges. Each step is
/// fail-soft and logged; the next launch retries whatever did not finish.
fn spawn_deferred_maintenance(db: Db, data_dir: std::path::PathBuf) {
    tauri::async_runtime::spawn(async move {
        if let Err(error) = db.call(|c| storage::recovery::retain_operational(c, storage::now_ms())).await {
            tracing::warn!("startup retention skipped: {error}");
        }
        #[cfg(all(windows, feature = "prime-runtime"))]
        {
            let profile = data_dir.clone();
            // Filesystem-only sweep: no reason to hold the database connection for it.
            let scratch_profile = data_dir.clone();
            match tokio::task::spawn_blocking(move || {
                agent::prime::checkout_lifecycle::collect_scratch_at_startup(&scratch_profile)
            })
            .await
            {
                Ok(Ok(_)) => {}
                Ok(Err(error)) => tracing::warn!("startup prime scratch cleanup skipped: {error}"),
                Err(_) => tracing::warn!("startup prime scratch cleanup stopped unexpectedly"),
            }
            if let Err(error) = db
                .call(move |c| {
                    agent::prime::checkout_lifecycle::collect_at_startup(c, &profile)
                        .map_err(|error| crate::error::AppError::Internal(format!("Coding cleanup failed: {error}")))?;
                    agent::prime::checkpoint_lifecycle::collect_at_startup(c, &profile).map_err(|error| {
                        crate::error::AppError::Internal(format!("Prime checkpoint cleanup failed: {error}"))
                    })
                })
                .await
            {
                tracing::warn!("startup prime lifecycle cleanup skipped: {error}");
            }
        }
        let assets_profile = data_dir.clone();
        let listing_profile = assets_profile.clone();
        match tokio::task::spawn_blocking(move || storage::assets::cleanup_candidates(&listing_profile)).await {
            Ok(Ok(candidates)) => {
                if let Err(error) =
                    db.call(move |c| storage::assets::cleanup_candidates_on(c, &assets_profile, &candidates)).await
                {
                    tracing::warn!("startup asset cleanup skipped: {error}");
                }
            }
            Ok(Err(error)) => tracing::warn!("startup asset cleanup skipped: {error}"),
            Err(_) => tracing::warn!("startup asset cleanup stopped unexpectedly"),
        }
        let scratch_root = data_dir;
        if tokio::task::spawn_blocking(move || {
            sandbox::purge_stale_scratch(&scratch_root.join("sandbox"));
            sandbox::purge_stale_scratch(&scratch_root.join("analysis-scratch"));
        })
        .await
        .is_err()
        {
            tracing::warn!("sandbox scratch purge stopped unexpectedly");
        }
    });
}

/// Setup returns to the event loop before showing recovery dialogs: no blocking on the UI thread.
fn startup_recovery(app: AppHandle, profile: std::path::PathBuf, error: error::AppError) {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
    let message=format!("Your data could not be opened and has been preserved. {}\n\nData folder: {}\n\nChoose OK to select a complete ZIP or legacy SQLite backup for recovery, or Cancel to quit. Newer databases require a newer app.",security::redact::redact(&error.to_string()),profile.display());
    let handle = app.clone();
    app.dialog().message(message).title("Helios AI recovery").buttons(MessageDialogButtons::OkCancel).show(move |accepted| {
        if !accepted {handle.exit(1);return;}
        let app=handle.clone();
        handle.dialog().file().set_title("Choose a backup to restore").add_filter("Helios backup",&["zip","sqlite","db"]).pick_file(move |picked| {
            let Some(path)=picked.and_then(|p|p.into_path().ok()) else {app.exit(1);return;};
            tauri::async_runtime::spawn(async move {
                match tokio::task::spawn_blocking(move ||storage::backup::stage_complete(&profile,&path)).await {
                    Ok(Ok(()))=>app.restart(),
                    _=> {let handle=app.clone();app.dialog().message("The backup could not be validated. Your original data is unchanged. Restart to try another backup.").title("Recovery failed").show(move |_|handle.exit(1));}
                }
            });
        });
    });
}

fn on_window_event(window: &tauri::Window, event: &WindowEvent) {
    if ![MAIN, COMPANION].contains(&window.label()) {
        return;
    }
    let app = window.app_handle();
    match event {
        // Closing minimises to the tray; quitting is explicit.
        WindowEvent::CloseRequested { api, .. } => {
            close_or_recover(
                app.try_state::<Arc<WindowController>>().is_some(),
                || {
                    api.prevent_close();
                    let handle = app.clone();
                    let owner = window.label().to_string();
                    tauri::async_runtime::spawn(async move {
                        if let Some(runtime) = handle.try_state::<AgentRuntime>() {
                            match runtime.close_temporary_chats(Some(&owner)).await {
                                Ok(ids) => {
                                    for id in ids {
                                        crate::shared_state::SharedStateChanged::history(&handle, &id, true);
                                    }
                                }
                                Err(error) => tracing::warn!("Temporary close pending: {error}"),
                            }
                        }
                    });
                    companion::hide_for(app, window.label());
                },
                || app.exit(1),
            );
        }
        WindowEvent::Focused(false) if window.label() == COMPANION => {
            if let (Some(settings), Some(ctl)) =
                (app.try_state::<Arc<SettingsStore>>(), app.try_state::<Arc<WindowController>>())
            {
                let state = ctl.state(COMPANION);
                if settings.get().hide_on_blur && state.can_hide_on_blur() {
                    companion::hide(app);
                }
            }
        }
        WindowEvent::Focused(focused) if window.label() == MAIN => {
            companion::yield_pill(app, *focused);
            if *focused {
                companion::reconcile_geometry_for(app, window.label());
                companion::sync_visibility(app, window.label());
            }
        }
        WindowEvent::Focused(true) | WindowEvent::ScaleFactorChanged { .. } => {
            companion::reconcile_geometry_for(app, window.label());
            companion::sync_visibility(app, window.label());
        }
        WindowEvent::Resized(_) if app.try_state::<Arc<WindowController>>().is_some() => {
            companion::sync_visibility(app, window.label());
            companion::reconcile_geometry_for(app, window.label());
            if window.label() == COMPANION {
                companion::remember_expanded_size(app);
            }
        }
        WindowEvent::Moved(_) => {
            companion::reconcile_geometry_for(app, window.label());
        }
        _ => {}
    }
}

fn close_or_recover(initialized: bool, hide: impl FnOnce(), exit_recovery: impl FnOnce()) {
    if initialized {
        hide();
    } else {
        exit_recovery();
    }
}

/// The whole-process startup clock, taken when `run` begins. The reveal path reports its total
/// against this mark.
static PROCESS_START: OnceLock<std::time::Instant> = OnceLock::new();

/// Report the launch-to-reveal total once, when the main window first becomes visible.
pub fn startup_revealed() {
    static REPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if REPORTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    if let Some(start) = PROCESS_START.get() {
        tracing::info!(elapsed_ms = start.elapsed().as_millis() as u64, "startup complete: main window revealed");
    }
}

pub fn run() {
    // Startup timing starts at the first instruction of the process's event loop.
    let _ = PROCESS_START.set(std::time::Instant::now());
    // CrabNebula DevTools installs the global tracing subscriber itself (and panics if one
    // exists), so when it is enabled it replaces ours instead of running beside it.
    #[cfg(all(debug_assertions, feature = "devtools"))]
    let devtools = match tauri_plugin_devtools::try_init() {
        Ok(plugin) => Some(plugin),
        Err(e) => {
            init_tracing();
            tracing::warn!("CrabNebula DevTools could not start: {e}");
            None
        }
    };
    #[cfg(not(all(debug_assertions, feature = "devtools")))]
    init_tracing();

    let builder = specta_builder();

    #[cfg(debug_assertions)]
    if let Err(e) = builder.export(typescript_exporter(), BINDINGS_PATH) {
        tracing::warn!("could not export TypeScript bindings: {e}");
    }

    let launch_args: Vec<String> = std::env::args().collect();
    let autostart_launch = launch_args.iter().any(|a| a == "--autostart");
    let mut window_state = tauri_plugin_window_state::Builder::default().with_state_flags(STATE_FLAGS);
    match resolve_startup_window_state(environment::read("DATA_DIR")) {
        Ok(Some(filename)) => {
            window_state = window_state.with_filename(filename);
        }
        Ok(None) => {}
        Err(message) => {
            tracing::error!("cannot start with invalid data profile configuration: {message}");
            eprintln!("Helios AI could not start: {message}");
            std::process::exit(1);
        }
    }

    // The single-instance plugin must be registered first.
    let tauri_builder = tauri::Builder::default()
        .manage(LaunchActivation::seed(&launch_args))
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // Record intent before checking setup: either setup or this callback will queue it.
            let Some(route) = app.state::<LaunchActivation>().request(&args) else {
                return;
            };
            if app.try_state::<Arc<WindowController>>().is_some() {
                route_launch(app, route);
            }
        }))
        .plugin(window_state.build())
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("local-navigation")
                .on_navigation(|_webview, url| security::navigation::navigation_allowed(url, cfg!(debug_assertions)))
                .build(),
        )
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        companion::toggle(app);
                    }
                })
                .build(),
        )
        // Preserve the existing Run/StartupApproved entry, including Task Manager's disabled state.
        .plugin(tauri_plugin_autostart::Builder::new().app_name("AI Companion").arg("--autostart").build())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init());

    #[cfg(feature = "updater")]
    let tauri_builder = tauri_builder.plugin(tauri_plugin_updater::Builder::new().build());

    #[cfg(all(debug_assertions, feature = "devtools"))]
    let tauri_builder = match devtools {
        Some(plugin) => tauri_builder.plugin(plugin),
        None => tauri_builder,
    };
    // The bridge listens on a WebSocket and lets a client drive the app. Its default is every
    // network interface; this machine only.
    #[cfg(all(debug_assertions, feature = "mcp-bridge"))]
    let tauri_builder = tauri_builder.plugin(tauri_plugin_mcp_bridge::Builder::new().bind_address("127.0.0.1").build());

    tauri_builder
        .invoke_handler(builder.invoke_handler())
        .setup(move |app| {
            builder.mount_events(app);
            setup(app, autostart_launch)
        })
        .on_window_event(on_window_event)
        .build(tauri::generate_context!())
        .expect("error while building the Tauri application")
        .run(|_app, event| {
            // Closing the last window must not quit: the app lives in the tray until "Quit".
            if let RunEvent::ExitRequested { api, code, .. } = event {
                if code.is_none() {
                    api.prevent_exit();
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_toast_gate_combines_setting_busy_state_and_in_front_suppression() {
        // Background work: suppressed while the window is in front or the session is busy.
        assert!(toast_allowed(true, false, false, true));
        assert!(!toast_allowed(true, true, false, true), "an in-front window already shows the change");
        assert!(!toast_allowed(true, false, true, true), "do-not-disturb suppresses background toasts");
        assert!(!toast_allowed(false, false, false, true), "the notifications setting always wins");
        // Opt-in announcements ignore only the in-front check.
        assert!(toast_allowed(true, true, false, false));
        assert!(!toast_allowed(true, true, true, false));
        assert!(!toast_allowed(false, true, false, false));
    }

    #[test]
    fn autostart_stays_quiet_and_cannot_erase_a_pending_activation() {
        let activation = LaunchActivation::seed(&["helios-ai.exe".into()]);
        assert_eq!(activation.pending(), None, "an ordinary cold start has nothing queued");
        assert_eq!(activation.request(&["helios-ai.exe".into(), "--autostart".into()]), None);
        assert_eq!(activation.pending(), None, "a background startup records nothing");
        assert_eq!(activation.request(&["helios-ai.exe".into()]), Some(LaunchRoute::Main));
        assert_eq!(activation.pending(), Some(LaunchRoute::Main), "ordinary reopen is retained during setup");
        assert_eq!(activation.request(&["helios-ai.exe".into(), "--autostart".into()]), None);
        assert_eq!(activation.pending(), Some(LaunchRoute::Main), "background startup cannot erase a pending reopen");
        assert_eq!(activation.take_pending(), Some(LaunchRoute::Main));
        assert_eq!(activation.take_pending(), None, "a consumed activation is not replayed");
    }

    #[test]
    fn launch_arguments_map_to_the_tray_destinations() {
        let exe = "helios-ai.exe".to_string();
        assert_eq!(launch_route(std::slice::from_ref(&exe)), Some(LaunchRoute::Main));
        assert_eq!(launch_route(&[]), Some(LaunchRoute::Main));
        for (arg, route) in [
            ("--new-conversation", LaunchRoute::NewConversation),
            ("--settings", LaunchRoute::Settings),
            ("--companion", LaunchRoute::Companion),
        ] {
            assert_eq!(launch_route(&[exe.clone(), arg.into()]), Some(route));
        }
        // The quiet launch wins over an explicit route, exactly like autostart itself.
        assert_eq!(launch_route(&[exe, "--autostart".into(), "--settings".into()]), None);
    }

    #[test]
    fn a_cold_start_from_a_jump_list_seeds_only_explicit_routes() {
        let quiet = LaunchActivation::seed(&["helios-ai.exe".into(), "--autostart".into(), "--settings".into()]);
        assert_eq!(quiet.pending(), None);
        let ordinary = LaunchActivation::seed(&["helios-ai.exe".into(), "--unknown-flag".into()]);
        assert_eq!(ordinary.pending(), None, "an ordinary launch keeps its existing reveal path");
        for (arg, route) in [
            ("--new-conversation", LaunchRoute::NewConversation),
            ("--settings", LaunchRoute::Settings),
            ("--companion", LaunchRoute::Companion),
        ] {
            let cold = LaunchActivation::seed(&["helios-ai.exe".into(), arg.into()]);
            assert_eq!(cold.pending(), Some(route), "a jump-list cold start keeps its destination");
        }
    }

    #[test]
    fn close_before_controller_initialization_exits_recovery_instead_of_swallowing_close() {
        let exit = std::cell::Cell::new(false);
        close_or_recover(false, || panic!("cannot hide or prevent close without a controller"), || exit.set(true));
        assert!(exit.get());
        let hidden = std::cell::Cell::new(false);
        close_or_recover(true, || hidden.set(true), || panic!("initialized close must hide, not quit"));
        assert!(hidden.get());
    }

    /// Regenerates `src/bindings.ts`. CI runs this and fails if the file changes.
    #[test]
    fn export_bindings() {
        specta_builder().export(typescript_exporter(), BINDINGS_PATH).expect("failed to export TypeScript bindings");
    }

    /// `build.rs` lists the commands that get permissions; `collect_commands!` registers them.
    /// A command in only one list is either unreachable or unprotected.
    #[test]
    fn build_manifest_matches_registered_commands() {
        let lib = include_str!("lib.rs");
        let start = lib.find("collect_commands![").expect("collect_commands! present") + "collect_commands![".len();
        let end = start + lib[start..].find(']').unwrap();
        let mut registered: Vec<&str> = lib[start..end].split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
        registered.sort_unstable();

        let build = include_str!("../build.rs");
        let b_start = build.find("COMMANDS: &[&str] = &[").expect("COMMANDS present") + "COMMANDS: &[&str] = &[".len();
        let b_end = b_start + build[b_start..].find("];").unwrap();
        let mut manifest: Vec<&str> =
            build[b_start..b_end].split(',').map(|s| s.trim().trim_matches('"')).filter(|s| !s.is_empty()).collect();
        manifest.sort_unstable();

        assert_eq!(registered, manifest, "build.rs COMMANDS and collect_commands! must list the same commands");
    }

    /// The window is granted exactly the app's own commands (a registered command that is not
    /// granted is unreachable from the UI; a granted name that is not registered is a typo that
    /// silently does nothing), plus a short, named list of plugin calls, and nothing broad.
    #[test]
    fn capability_grants_exactly_the_registered_commands() {
        let capability: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).expect("capability JSON parses");
        assert_eq!(capability["windows"], serde_json::json!(["main", "companion"]), "only the two local app windows");
        assert!(capability.get("remote").is_none(), "no remote origin may be granted anything");

        let permissions: Vec<&str> = capability["permissions"]
            .as_array()
            .expect("permissions array")
            .iter()
            .filter_map(|p| p.as_str())
            .collect();
        let granted_commands: std::collections::BTreeSet<String> = permissions
            .iter()
            .filter(|p| !p.contains(':'))
            .filter_map(|p| p.strip_prefix("allow-"))
            .map(|c| c.replace('-', "_"))
            .collect();

        let build = include_str!("../build.rs");
        let start = build.find("COMMANDS: &[&str] = &[").unwrap() + "COMMANDS: &[&str] = &[".len();
        let end = start + build[start..].find("];").unwrap();
        let registered: std::collections::BTreeSet<String> = build[start..end]
            .split(',')
            .map(|s| s.trim().trim_matches('"').to_string())
            .filter(|s| !s.is_empty())
            .collect();
        assert_eq!(granted_commands, registered);
        for command in ["vector_upsert", "vector_search", "vector_delete", "vector_sync_status"] {
            assert!(granted_commands.contains(command), "vector command must have an explicit local grant: {command}");
        }

        let plugin_calls: Vec<&&str> = permissions.iter().filter(|p| p.contains(':')).collect();
        assert!(
            plugin_calls.iter().all(|p| !p.ends_with(":default") && !p.contains('*')),
            "plugin permissions must be individual calls, not defaults or wildcards: {plugin_calls:?}"
        );
        for forbidden in ["fs:", "shell:", "http:", "opener:", "process:"] {
            assert!(
                !permissions.iter().any(|p| p.starts_with(forbidden)),
                "the webview must not be granted {forbidden}*"
            );
        }
    }
}

#[cfg(test)]
mod data_dir_tests {
    use std::{ffi::OsString, path::PathBuf};

    use super::*;

    #[test]
    fn window_position_override_stays_inside_the_explicit_profile_and_default_is_unchanged() {
        assert_eq!(window_state_filename(None).unwrap(), None);
        assert_eq!(window_state_filename(Some(OsString::new())).unwrap(), None);
        let profile = std::env::temp_dir().join("companion-window-profile");
        assert_eq!(
            window_state_filename(Some(profile.clone().into_os_string())).unwrap(),
            Some(profile.join("window-state.json").to_string_lossy().into_owned())
        );
        assert!(window_state_filename(Some("relative/profile".into())).is_err());
    }

    #[test]
    fn the_per_user_folder_is_used_unless_overridden() {
        let default = PathBuf::from(r"C:\Users\me\AppData\Roaming\dev.aicompanion.app");
        assert_eq!(resolve_data_dir(default.clone(), None).unwrap(), default);
        // An empty variable is the same as no variable.
        assert_eq!(resolve_data_dir(default.clone(), Some(OsString::new())).unwrap(), default);
    }

    #[test]
    fn an_absolute_override_is_honoured() {
        let chosen = std::env::temp_dir().join("companion-test-profile");
        let resolved = resolve_data_dir(PathBuf::from("ignored"), Some(chosen.clone().into_os_string())).unwrap();
        assert_eq!(resolved, chosen);
    }

    #[test]
    fn a_relative_override_is_refused_rather_than_resolved_against_whatever_the_cwd_is() {
        for bad in ["data", r".\data", r"..\elsewhere"] {
            let err = resolve_data_dir(PathBuf::from("ignored"), Some(bad.into())).unwrap_err();
            assert!(err.contains(DATA_DIR_ENV) && err.contains("absolute"), "{err}");
        }
    }

    #[test]
    fn startup_window_state_surfaces_alias_conflicts_and_relative_paths_without_panicking() {
        assert_eq!(resolve_startup_window_state(Ok(None)).unwrap(), None);
        let profile = std::env::temp_dir().join("companion-startup-window-profile");
        assert_eq!(
            resolve_startup_window_state(Ok(Some(profile.clone().into_os_string()))).unwrap(),
            Some(profile.join("window-state.json").to_string_lossy().into_owned())
        );
        let conflict = resolve_startup_window_state(Err("conflicting DATA_DIR aliases".into())).unwrap_err();
        assert!(conflict.contains("conflicting"), "{conflict}");
        let relative = resolve_startup_window_state(Ok(Some("relative/profile".into()))).unwrap_err();
        assert!(relative.contains("absolute"), "{relative}");
    }
}
pub mod integrations;
pub mod schedules;
