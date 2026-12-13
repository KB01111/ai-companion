//! Application preferences, persisted in SQLite and cached in memory.

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, RwLock,
};

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{
    error::{AppError, AppResult},
    storage::{kv, Db},
};

const KEY: &str = "appSettings";

pub const DEFAULT_SHORTCUT: &str = "Alt+Space";
pub const FALLBACK_SHORTCUT: &str = "Ctrl+Shift+Space";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    System,
    Dark,
    Light,
}

/// The colour accent: it sets the hue of the interface and the colours of the aurora and effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum Accent {
    /// Near-black navy with a vivid blue and a glyph-rain background: the default since the Midnight theme.
    Midnight,
    Aurora,
    Ember,
    Forest,
    Rose,
    Graphite,
    // Clean: true neutral greys with monochrome actions and one quiet blue for links and focus; the
    // default for fresh settings. Deliberately a plain comment rather than a doc comment, so the
    // generated TypeScript union in src/bindings.ts stays a single line.
    Clean,
}

/// Bounds for `AppSettings::max_fps` (besides 0 = auto). 1000 is the UI's "unlimited": render on
/// every display refresh.
const MIN_MAX_FPS: u16 = 15;
const MAX_MAX_FPS: u16 = 1000;

/// Bounds for the Prime run limits a user may tune. The step budget also caps model calls (twice
/// the step count) and the actions a one-run task grant covers, so it stays small and nonzero.
pub const PRIME_STEPS: std::ops::RangeInclusive<u8> = 4..=24;
pub const PRIME_STALL_SECS: std::ops::RangeInclusive<u16> = 30..=600;
pub const PRIME_RETRIES: std::ops::RangeInclusive<u8> = 0..=4;
/// Step budget for runs that drive the desktop or a browser: each observe or act is one step.
pub const COMPUTER_USE_STEPS: std::ops::RangeInclusive<u16> = 10..=200;
/// Passages a knowledge search may return; the upper bound is the store's own limit.
pub const KNOWLEDGE_RESULTS: std::ops::RangeInclusive<u8> = 1..=10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum GraphicsProfile {
    Ultra,
    High,
    Balanced,
    Eco,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum Presentation {
    #[serde(alias = "compact")]
    Panel,
    Expanded,
}

/// Which Microsoft Execution Container backend runs sandboxed commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum SandboxBackendChoice {
    /// Windows process container: the workspace is read-only, writes go to a scratch folder, and
    /// the network is blocked. The default, and the only backend that enforces a policy.
    ProcessContainer,
    /// A separate Windows user session. It cannot see the workspace and its network access cannot
    /// be restricted by the SDK, so it is opt-in.
    IsolationSession,
}

/// Which installed driver, if any, may operate native apps on the user's desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum DesktopDriverChoice {
    Off,
    AgentDesktop,
    CuaDriver,
}

/// Which agent engine runs a chat. The Helios harness is the default; Prime is the contained
/// alternative (and the fallback when the harness runtime is not available); Pi is the user's own agent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AgentEngine {
    /// The Helios agent harness: a durable agent loop in a sidecar whose tools all run in Helios,
    /// behind the normal approvals.
    #[default]
    Harness,
    Prime,
    Pi,
}

/// What Pi's own tools may do. Pi runs with the user's authority outside Helios's sandbox and
/// approval gate, so the default only lets it read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum PiToolAccess {
    /// Read, search and list files only; the user's Pi extensions are not loaded.
    #[default]
    ReadOnly,
    /// Pi's full personal configuration: its default tools (including edit, write and shell) and extensions.
    Full,
}

/// Reference drivers retained only for the host contract test suite.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AgentHarness {
    /// Pi Durable: the default runtime. Runs are checkpointed so an interrupted turn can be
    /// recovered instead of lost.
    PiDurable,
    /// The Rust "rig" agent runtime: the in-process loop that owns history, tools and approvals.
    Rig,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub theme: Theme,
    pub accent: Accent,
    pub text_size: u8,
    pub sidebar_collapsed: bool,
    pub graphics_enabled: bool,
    /// Whether interface elements (the composer, working indicators, the logo) get GPU glow effects.
    pub ui_effects: bool,
    pub graphics_profile: GraphicsProfile,
    /// Frame-rate ceiling for the animated background. 0 means "auto": follow the quality profile
    /// and the display's refresh rate. The webview cannot render faster than the display, so
    /// values above its refresh rate simply render at the display rate.
    pub max_fps: u16,
    /// 0.0 to 1.0
    pub aurora_intensity: f32,
    pub always_on_top: bool,
    pub hide_on_blur: bool,
    /// Whether the closed companion stays on screen as a small Helios dot that opens the chat.
    pub companion_dot: bool,
    pub shortcut: String,
    pub notifications: bool,
    /// Whether the app quietly checks for updates after startup and toasts when one exists.
    /// Off by default: nothing leaves the machine unless the user opts in.
    pub auto_update_check: bool,
    pub custom_instructions: String,
    /// Whether the assistant may propose sandboxed commands (each one still needs approval).
    pub sandbox_enabled: bool,
    pub sandbox_backend: SandboxBackendChoice,
    /// Whether the assistant may offer the web search and extract tools to the model.
    pub web_search_enabled: bool,
    /// Model round-trips Prime may take in one run before it stops and reports an incomplete answer.
    pub prime_max_steps: u8,
    /// Seconds a model stream may stay silent before the run is abandoned as stalled.
    pub prime_stall_timeout_secs: u16,
    /// Automatic retries for a transient provider failure that happened before any output.
    pub prime_retries: u8,
    /// Whether a run may delegate to bounded child agents. They never receive wider authority.
    pub prime_subagents: bool,
    /// Whether screenshots taken by computer-use tools may be sent to a vision-capable model.
    /// Off by default: screen content then stays on this device and the model sees only text.
    pub computer_use_screenshots: bool,
    /// Steps a run that drives the desktop or a browser may take, instead of `prime_max_steps`.
    pub computer_use_steps: u16,
    /// Built-in tools the user switched off. They are never offered to the model.
    pub disabled_tools: Vec<String>,
    /// Desktop computer-use driver offered to the assistant. Off until the user picks one.
    pub desktop_driver: DesktopDriverChoice,
    /// Whether the assistant may use agent-browser in its own isolated browser.
    pub browser_driver: bool,
    /// The engine that runs new chats.
    pub agent_engine: AgentEngine,
    /// What Pi may do when it is the engine.
    pub pi_tool_access: PiToolAccess,
    /// Whether the model is taught to answer with interactive interface blocks.
    pub generative_ui: bool,
    /// Whether Personal chats may search the knowledge base. Off until the user opts in.
    pub knowledge_base_enabled: bool,
    /// Passages one knowledge search returns to the model.
    pub knowledge_base_results: u8,
    pub last_conversation_id: Option<String>,
    pub last_main_conversation_id: Option<String>,
    pub last_companion_conversation_id: Option<String>,
    pub main_geometry_migrated: bool,
    /// Set once the Aurora-to-Midnight default switch has been applied, so a user who picks Aurora
    /// again afterwards keeps it.
    pub accent_default_migrated: bool,
    pub default_provider: Option<String>,
    pub default_model: Option<String>,
    pub presentation: Presentation,
    pub expanded_width: f64,
    pub expanded_height: f64,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            accent: Accent::Clean,
            text_size: 0,
            sidebar_collapsed: false,
            graphics_enabled: true,
            ui_effects: true,
            graphics_profile: GraphicsProfile::Balanced,
            max_fps: 0,
            aurora_intensity: 0.6,
            always_on_top: false,
            hide_on_blur: false,
            companion_dot: true,
            shortcut: DEFAULT_SHORTCUT.into(),
            notifications: true,
            auto_update_check: false,
            custom_instructions: String::new(),
            sandbox_enabled: true,
            sandbox_backend: SandboxBackendChoice::ProcessContainer,
            web_search_enabled: true,
            prime_max_steps: 8,
            prime_stall_timeout_secs: 120,
            prime_retries: 2,
            prime_subagents: true,
            computer_use_screenshots: false,
            computer_use_steps: 40,
            disabled_tools: Vec::new(),
            desktop_driver: DesktopDriverChoice::Off,
            browser_driver: false,
            agent_engine: AgentEngine::Harness,
            pi_tool_access: PiToolAccess::ReadOnly,
            generative_ui: true,
            knowledge_base_enabled: false,
            knowledge_base_results: 4,
            last_conversation_id: None,
            last_main_conversation_id: None,
            last_companion_conversation_id: None,
            main_geometry_migrated: false,
            accent_default_migrated: true,
            default_provider: None,
            default_model: None,
            presentation: Presentation::Panel,
            expanded_width: 620.0,
            expanded_height: 720.0,
        }
    }
}

/// A partial update. Absent fields are left alone; `lastConversationId: ""` clears it.
#[derive(Debug, Clone, Default, Deserialize, Type)]
#[serde(rename_all = "camelCase", default)]
pub struct SettingsPatch {
    pub theme: Option<Theme>,
    pub accent: Option<Accent>,
    pub text_size: Option<u8>,
    pub sidebar_collapsed: Option<bool>,
    pub graphics_enabled: Option<bool>,
    pub ui_effects: Option<bool>,
    pub graphics_profile: Option<GraphicsProfile>,
    pub max_fps: Option<u16>,
    pub aurora_intensity: Option<f32>,
    pub always_on_top: Option<bool>,
    pub hide_on_blur: Option<bool>,
    pub companion_dot: Option<bool>,
    pub notifications: Option<bool>,
    pub auto_update_check: Option<bool>,
    pub custom_instructions: Option<String>,
    pub sandbox_enabled: Option<bool>,
    pub sandbox_backend: Option<SandboxBackendChoice>,
    pub web_search_enabled: Option<bool>,
    pub prime_max_steps: Option<u8>,
    pub prime_stall_timeout_secs: Option<u16>,
    pub prime_retries: Option<u8>,
    pub prime_subagents: Option<bool>,
    pub computer_use_screenshots: Option<bool>,
    pub computer_use_steps: Option<u16>,
    pub disabled_tools: Option<Vec<String>>,
    pub desktop_driver: Option<DesktopDriverChoice>,
    pub browser_driver: Option<bool>,
    pub agent_engine: Option<AgentEngine>,
    pub pi_tool_access: Option<PiToolAccess>,
    pub generative_ui: Option<bool>,
    pub knowledge_base_enabled: Option<bool>,
    pub knowledge_base_results: Option<u8>,
    pub last_conversation_id: Option<String>,
    pub last_main_conversation_id: Option<String>,
    pub last_companion_conversation_id: Option<String>,
    pub default_provider: Option<String>,
    pub default_model: Option<String>,
    pub expanded_width: Option<f64>,
    pub expanded_height: Option<f64>,
}

impl AppSettings {
    pub fn apply(&mut self, patch: SettingsPatch) -> AppResult<()> {
        if let Some(v) = patch.sidebar_collapsed {
            self.sidebar_collapsed = v;
        }
        if let Some(v) = patch.text_size {
            if v != 0 && !(12..=20).contains(&v) {
                return Err(AppError::InvalidInput("text size must be default or between 12 and 20".into()));
            }
            self.text_size = v;
        }
        if let Some(v) = patch.theme {
            self.theme = v;
        }
        if let Some(v) = patch.accent {
            self.accent = v;
        }
        if let Some(v) = patch.graphics_enabled {
            self.graphics_enabled = v;
        }
        if let Some(v) = patch.ui_effects {
            self.ui_effects = v;
        }
        if let Some(v) = patch.graphics_profile {
            self.graphics_profile = v;
        }
        if let Some(v) = patch.max_fps {
            if v != 0 && !(MIN_MAX_FPS..=MAX_MAX_FPS).contains(&v) {
                return Err(AppError::InvalidInput(format!(
                    "max frame rate must be auto (0) or between {MIN_MAX_FPS} and {MAX_MAX_FPS}"
                )));
            }
            self.max_fps = v;
        }
        if let Some(v) = patch.aurora_intensity {
            if !v.is_finite() {
                return Err(AppError::InvalidInput("aurora intensity must be a number".into()));
            }
            self.aurora_intensity = v.clamp(0.0, 1.0);
        }
        if let Some(v) = patch.always_on_top {
            self.always_on_top = v;
        }
        if let Some(v) = patch.hide_on_blur {
            self.hide_on_blur = v;
        }
        if let Some(v) = patch.companion_dot {
            self.companion_dot = v;
        }
        if let Some(v) = patch.notifications {
            self.notifications = v;
        }
        if let Some(v) = patch.auto_update_check {
            self.auto_update_check = v;
        }
        if let Some(v) = patch.custom_instructions {
            if v.chars().count() > 4000 {
                return Err(AppError::InvalidInput("custom instructions are limited to 4000 characters".into()));
            }
            self.custom_instructions = v;
        }
        if let Some(v) = patch.sandbox_enabled {
            self.sandbox_enabled = v;
        }
        if let Some(v) = patch.sandbox_backend {
            self.sandbox_backend = v;
        }
        if let Some(v) = patch.web_search_enabled {
            self.web_search_enabled = v;
        }
        if let Some(v) = patch.agent_engine {
            self.agent_engine = v;
        }
        if let Some(v) = patch.pi_tool_access {
            self.pi_tool_access = v;
        }
        if let Some(v) = patch.generative_ui {
            self.generative_ui = v;
        }
        if let Some(v) = patch.prime_max_steps {
            if !PRIME_STEPS.contains(&v) {
                return Err(AppError::InvalidInput("the step budget must be between 4 and 24".into()));
            }
            self.prime_max_steps = v;
        }
        if let Some(v) = patch.prime_stall_timeout_secs {
            if !PRIME_STALL_SECS.contains(&v) {
                return Err(AppError::InvalidInput("the stall timeout must be between 30 and 600 seconds".into()));
            }
            self.prime_stall_timeout_secs = v;
        }
        if let Some(v) = patch.prime_retries {
            if !PRIME_RETRIES.contains(&v) {
                return Err(AppError::InvalidInput("retries must be between 0 and 4".into()));
            }
            self.prime_retries = v;
        }
        if let Some(v) = patch.prime_subagents {
            self.prime_subagents = v;
        }
        if let Some(v) = patch.computer_use_screenshots {
            self.computer_use_screenshots = v;
        }
        if let Some(v) = patch.computer_use_steps {
            if !COMPUTER_USE_STEPS.contains(&v) {
                return Err(AppError::InvalidInput("the computer-use step budget must be between 10 and 200".into()));
            }
            self.computer_use_steps = v;
        }
        if let Some(mut v) = patch.disabled_tools {
            if v.len() > 128
                || v.iter().any(|name| {
                    name.is_empty()
                        || name.len() > 64
                        || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                })
            {
                return Err(AppError::InvalidInput("disabled tools must be at most 128 valid tool names".into()));
            }
            v.sort();
            v.dedup();
            self.disabled_tools = v;
        }
        if let Some(v) = patch.desktop_driver {
            self.desktop_driver = v;
        }
        if let Some(v) = patch.browser_driver {
            self.browser_driver = v;
        }
        if let Some(v) = patch.knowledge_base_enabled {
            self.knowledge_base_enabled = v;
        }
        if let Some(v) = patch.knowledge_base_results {
            if !KNOWLEDGE_RESULTS.contains(&v) {
                return Err(AppError::InvalidInput("knowledge results must be between 1 and 10".into()));
            }
            self.knowledge_base_results = v;
        }
        if let Some(v) = patch.last_conversation_id {
            self.last_conversation_id = Some(v).filter(|v| !v.is_empty() && !v.starts_with("temporary-"));
        }
        if let Some(v) = patch.last_main_conversation_id {
            self.last_main_conversation_id = Some(v).filter(|v| !v.is_empty() && !v.starts_with("temporary-"));
        }
        if let Some(v) = patch.last_companion_conversation_id {
            self.last_companion_conversation_id = Some(v).filter(|v| !v.is_empty() && !v.starts_with("temporary-"));
        }
        if let Some(v) = patch.default_provider {
            self.default_provider = Some(v).filter(|s| !s.is_empty());
        }
        if let Some(v) = patch.default_model {
            self.default_model = Some(v).filter(|s| !s.is_empty());
        }
        if let Some(v) = patch.expanded_width {
            self.expanded_width = clamp_dim(v, 480.0, 4000.0)?;
        }
        if let Some(v) = patch.expanded_height {
            self.expanded_height = clamp_dim(v, 360.0, 4000.0)?;
        }
        Ok(())
    }
}

fn clamp_dim(v: f64, min: f64, max: f64) -> AppResult<f64> {
    if v.is_finite() {
        Ok(v.clamp(min, max))
    } else {
        Err(AppError::InvalidInput("window size must be a number".into()))
    }
}

pub fn load(conn: &rusqlite::Connection) -> AppResult<AppSettings> {
    let Some(raw) = kv::get::<serde_json::Value>(conn, KEY)? else { return Ok(AppSettings::default()) };
    let mut settings: AppSettings = serde_json::from_value(raw.clone()).unwrap_or_default();
    // Presence matters: an explicitly cleared main selection must not resurrect a legacy thread.
    if raw.get("lastMainConversationId").is_none() {
        settings.last_main_conversation_id = settings.last_conversation_id.clone();
    }
    // Aurora was the default before Midnight. Settings saved before the switch move to the new
    // default once; the flag is written with the next save, so choosing Aurora later sticks.
    if raw.get("accentDefaultMigrated").is_none() {
        if settings.accent == Accent::Aurora {
            settings.accent = Accent::Midnight;
        }
        settings.accent_default_migrated = true;
    }
    Ok(settings)
}

#[cfg(test)]
#[test]
fn text_size_is_validated_and_survives_restart() {
    let db = Db::open_in_memory().unwrap();
    db.with(|c| {
        let mut settings = AppSettings::default();
        assert!(settings.apply(SettingsPatch { text_size: Some(99), ..Default::default() }).is_err());
        settings.apply(SettingsPatch { text_size: Some(18), ..Default::default() })?;
        kv::set(c, KEY, &settings)?;
        assert_eq!(load(c)?.text_size, 18);
        Ok(())
    })
    .unwrap();
}

#[cfg(test)]
#[test]
fn update_checks_are_opt_in_and_survive_restart() {
    let mut s = AppSettings::default();
    assert!(!s.auto_update_check, "the startup check must be opt-in");
    s.apply(SettingsPatch { auto_update_check: Some(true), ..Default::default() }).unwrap();
    assert!(s.auto_update_check);
    // Settings saved before the field existed load with the safe default.
    let old: AppSettings = serde_json::from_value(serde_json::json!({"theme":"light"})).unwrap();
    assert!(!old.auto_update_check);
    assert_eq!(
        serde_json::to_value(s).unwrap().get("autoUpdateCheck"),
        Some(&serde_json::json!(true)),
        "the persisted field name is camelCase"
    );
}

#[cfg(test)]
#[test]
fn web_search_defaults_on_and_can_be_disabled() {
    let mut s = AppSettings::default();
    assert!(s.web_search_enabled);
    s.apply(SettingsPatch { web_search_enabled: Some(false), ..Default::default() }).unwrap();
    assert!(!s.web_search_enabled);
    // Settings saved before these fields existed load with the new defaults.
    let old: AppSettings = serde_json::from_value(serde_json::json!({"theme":"light"})).unwrap();
    assert!(old.web_search_enabled);
}

#[cfg(test)]
#[test]
fn knowledge_base_is_opt_in_and_its_result_count_is_bounded() {
    let mut s = AppSettings::default();
    assert!(!s.knowledge_base_enabled);
    assert_eq!(u32::from(*KNOWLEDGE_RESULTS.end()), crate::vector::knowledge::MAX_RESULTS);
    s.apply(SettingsPatch {
        knowledge_base_enabled: Some(true),
        knowledge_base_results: Some(10),
        ..Default::default()
    })
    .unwrap();
    assert!(s.knowledge_base_enabled && s.knowledge_base_results == 10);
    for bad in [0, 11] {
        assert!(s.apply(SettingsPatch { knowledge_base_results: Some(bad), ..Default::default() }).is_err());
    }
}

type CommittedSettings = Arc<dyn Fn(u64, AppSettings) + Send + Sync>;
pub struct SettingsStore {
    db: Db,
    cache: RwLock<AppSettings>,
    mutation: tokio::sync::Mutex<()>,
    revision: AtomicU64,
    committed: RwLock<Option<CommittedSettings>>,
}

impl SettingsStore {
    pub fn load(db: Db) -> AppResult<Self> {
        let settings = db.with(|c| load(c))?;
        Ok(Self {
            db,
            cache: RwLock::new(settings),
            mutation: tokio::sync::Mutex::new(()),
            revision: AtomicU64::new(0),
            committed: RwLock::new(None),
        })
    }

    pub fn on_commit(&self, observer: CommittedSettings) {
        *self.committed.write().unwrap() = Some(observer);
    }

    pub fn get(&self) -> AppSettings {
        self.cache.read().unwrap().clone()
    }

    pub async fn update(&self, f: impl FnOnce(&mut AppSettings) -> AppResult<()>) -> AppResult<AppSettings> {
        let _guard = self.mutation.lock().await;
        let mut next = self.get();
        f(&mut next)?;
        let to_store = next.clone();
        self.db.call(move |c| kv::set(c, KEY, &to_store)).await?;
        *self.cache.write().unwrap() = next.clone();
        let revision = self.revision.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(observer) = self.committed.read().unwrap().as_ref() {
            observer(revision, next.clone());
        }
        Ok(next)
    }

    pub async fn patch(&self, patch: SettingsPatch) -> AppResult<AppSettings> {
        self.update(|s| s.apply(patch)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incompatible_settings_fall_back_to_defaults() {
        let db = Db::open_in_memory().unwrap();
        for raw in [
            serde_json::json!({"theme":"obsolete", "lastConversationId":"legacy"}),
            serde_json::json!({"graphicsEnabled":"yes"}),
        ] {
            db.with(|c| kv::set(c, KEY, &raw)).unwrap();
            assert_eq!(db.with(|c| load(c)).unwrap(), AppSettings::default());
        }
    }

    #[tokio::test]
    async fn observers_only_receive_committed_settings_in_revision_order() {
        let db = Db::open_in_memory().unwrap();
        let store = SettingsStore::load(db.clone()).unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let record = seen.clone();
        let disk = db.clone();
        store.on_commit(Arc::new(move |revision, settings| {
            assert_eq!(settings, disk.with(|c| load(c)).unwrap());
            record.lock().unwrap().push(revision);
        }));
        let (first, second) = tokio::join!(
            store.patch(SettingsPatch { theme: Some(Theme::Light), ..Default::default() }),
            store.patch(SettingsPatch { hide_on_blur: Some(true), ..Default::default() }),
        );
        first.unwrap();
        second.unwrap();
        db.with(|c| {
            c.execute_batch(
                "CREATE TRIGGER fail_settings BEFORE INSERT ON settings BEGIN SELECT RAISE(FAIL, 'disk full'); END;",
            )?;
            Ok(())
        })
        .unwrap();
        assert!(store.patch(SettingsPatch { theme: Some(Theme::Dark), ..Default::default() }).await.is_err());
        assert_eq!(*seen.lock().unwrap(), vec![1, 2]);
        assert_eq!(store.get().theme, Theme::Light);
    }

    #[test]
    fn legacy_selection_seeds_main_only_and_cleared_main_stays_cleared() {
        // Use the actual schema and settings load path, including JSON field presence.
        let db = Db::open_in_memory().unwrap();
        db.with(|c| kv::set(c, KEY, &serde_json::json!({"lastConversationId":"legacy"}))).unwrap();
        let loaded = db.with(|c| load(c)).unwrap();
        assert_eq!(loaded.last_main_conversation_id.as_deref(), Some("legacy"));
        assert_eq!(loaded.last_companion_conversation_id, None);
        db.with(|c| kv::set(c, KEY, &serde_json::json!({"lastConversationId":"legacy", "lastMainConversationId":null, "lastCompanionConversationId":"small"}))).unwrap();
        let mut loaded = db.with(|c| load(c)).unwrap();
        assert_eq!(loaded.last_main_conversation_id, None);
        loaded.apply(SettingsPatch { last_main_conversation_id: Some("large".into()), ..Default::default() }).unwrap();
        assert_eq!(loaded.last_companion_conversation_id.as_deref(), Some("small"));
        loaded
            .apply(SettingsPatch { last_companion_conversation_id: Some(String::new()), ..Default::default() })
            .unwrap();
        assert_eq!(loaded.last_main_conversation_id.as_deref(), Some("large"));
        assert_eq!(loaded.last_companion_conversation_id, None);
    }

    #[test]
    fn legacy_launcher_migrates_to_panel_and_preserves_expanded_size() {
        let s: AppSettings =
            serde_json::from_str(r#"{"presentation":"compact","expandedWidth":900,"expandedHeight":800}"#).unwrap();
        assert_eq!(serde_json::to_value(s.presentation).unwrap(), "panel");
        assert_eq!((s.expanded_width, s.expanded_height), (900.0, 800.0));
        assert_eq!(serde_json::to_value(AppSettings::default().presentation).unwrap(), "panel");
    }

    #[test]
    fn defaults_are_sensible() {
        let s = AppSettings::default();
        assert_eq!(s.shortcut, "Alt+Space");
        assert!(!s.always_on_top);
        assert!(s.notifications);
        assert_eq!(s.presentation, Presentation::Panel);
        // Fresh settings start on the plain neutral look; an existing choice is never replaced.
        assert_eq!(s.accent, Accent::Clean);
    }

    #[tokio::test]
    async fn accent_and_interface_effects_default_on_and_survive_restart() {
        let db = Db::open_in_memory().unwrap();
        // Settings saved before these fields existed load with the defaults.
        db.with(|c| kv::set(c, KEY, &serde_json::json!({"theme":"light"}))).unwrap();
        let store = SettingsStore::load(db.clone()).unwrap();
        assert_eq!(store.get().accent, Accent::Clean);
        assert!(store.get().ui_effects);
        store
            .patch(SettingsPatch { accent: Some(Accent::Rose), ui_effects: Some(false), ..Default::default() })
            .await
            .unwrap();
        let restarted = SettingsStore::load(db).unwrap();
        assert_eq!(restarted.get().accent, Accent::Rose);
        assert!(!restarted.get().ui_effects);
        assert_eq!(serde_json::to_value(Accent::Graphite).unwrap(), "graphite");
        assert_eq!(serde_json::to_value(Accent::Clean).unwrap(), "clean");
        // An unknown accent in stored JSON is rejected rather than silently becoming another one.
        assert!(serde_json::from_str::<AppSettings>(r#"{"accent":"neon"}"#).is_err());
    }

    #[tokio::test]
    async fn stored_aurora_moves_to_midnight_once_and_a_later_choice_sticks() {
        let db = Db::open_in_memory().unwrap();
        // Saved before Midnight existed: the old default moves to the new one.
        db.with(|c| kv::set(c, KEY, &serde_json::json!({"accent":"aurora"}))).unwrap();
        let store = SettingsStore::load(db.clone()).unwrap();
        assert_eq!(store.get().accent, Accent::Midnight);
        // Another preset chosen before the switch is left alone.
        db.with(|c| kv::set(c, KEY, &serde_json::json!({"accent":"forest"}))).unwrap();
        assert_eq!(db.with(|c| load(c)).unwrap().accent, Accent::Forest);
        // Choosing Aurora after the switch survives a restart.
        store.patch(SettingsPatch { accent: Some(Accent::Aurora), ..Default::default() }).await.unwrap();
        assert_eq!(SettingsStore::load(db).unwrap().get().accent, Accent::Aurora);
    }

    #[tokio::test]
    async fn sidebar_preference_defaults_expanded_and_survives_restart() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| kv::set(c, KEY, &serde_json::json!({"theme":"light"}))).unwrap();
        let store = SettingsStore::load(db.clone()).unwrap();
        assert!(!store.get().sidebar_collapsed);
        store.patch(SettingsPatch { sidebar_collapsed: Some(true), ..Default::default() }).await.unwrap();
        let restarted = SettingsStore::load(db).unwrap();
        assert!(restarted.get().sidebar_collapsed);
        restarted.patch(SettingsPatch { sidebar_collapsed: Some(false), ..Default::default() }).await.unwrap();
        assert!(!restarted.get().sidebar_collapsed);
        assert_eq!(restarted.get().theme, Theme::Light);
    }

    #[test]
    fn sandbox_defaults_to_the_policy_enforcing_backend() {
        let s = AppSettings::default();
        assert!(s.sandbox_enabled);
        assert_eq!(s.sandbox_backend, SandboxBackendChoice::ProcessContainer);
        let mut s = s;
        s.apply(SettingsPatch { sandbox_backend: Some(SandboxBackendChoice::IsolationSession), ..Default::default() })
            .unwrap();
        assert_eq!(s.sandbox_backend, SandboxBackendChoice::IsolationSession);
        // Stored settings from before the sandbox existed keep the safe defaults.
        let old: AppSettings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(old.sandbox_backend, SandboxBackendChoice::ProcessContainer);
    }

    #[test]
    fn missing_fields_in_stored_json_fall_back_to_defaults() {
        let s: AppSettings = serde_json::from_str(r#"{"theme":"light"}"#).unwrap();
        assert_eq!(s.theme, Theme::Light);
        assert_eq!(s.graphics_profile, GraphicsProfile::Balanced);
    }

    #[test]
    fn obsolete_license_fields_are_ignored_and_not_persisted() {
        let settings: AppSettings = serde_json::from_str(r#"{"theme":"light","copilotkitLicenseKey":"old"}"#).unwrap();
        assert_eq!(settings.theme, Theme::Light);
        assert!(serde_json::to_value(settings).unwrap().get("copilotkitLicenseKey").is_none());
        let patch: SettingsPatch = serde_json::from_str(r#"{"copilotkitLicenseKey":"has spaces"}"#).unwrap();
        assert!(AppSettings::default().apply(patch).is_ok());
    }

    #[test]
    fn prime_limits_default_to_the_qualified_values_and_are_bounded() {
        let old: AppSettings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(
            (old.prime_max_steps, old.prime_stall_timeout_secs, old.prime_retries, old.prime_subagents),
            (8, 120, 2, true)
        );
        let mut s = AppSettings::default();
        s.apply(SettingsPatch {
            prime_max_steps: Some(16),
            prime_stall_timeout_secs: Some(300),
            prime_retries: Some(0),
            prime_subagents: Some(false),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            (s.prime_max_steps, s.prime_stall_timeout_secs, s.prime_retries, s.prime_subagents),
            (16, 300, 0, false)
        );
        for patch in [
            SettingsPatch { prime_max_steps: Some(0), ..Default::default() },
            SettingsPatch { prime_max_steps: Some(25), ..Default::default() },
            SettingsPatch { prime_stall_timeout_secs: Some(5), ..Default::default() },
            SettingsPatch { prime_stall_timeout_secs: Some(601), ..Default::default() },
            SettingsPatch { prime_retries: Some(5), ..Default::default() },
        ] {
            assert!(s.apply(patch).is_err());
        }
        assert_eq!(s.prime_max_steps, 16);
    }

    #[test]
    fn computer_use_defaults_keep_screenshots_local_and_bound_the_step_budget() {
        let old: AppSettings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!((old.computer_use_screenshots, old.computer_use_steps), (false, 40));
        let mut s = AppSettings::default();
        s.apply(SettingsPatch {
            computer_use_screenshots: Some(true),
            computer_use_steps: Some(120),
            ..Default::default()
        })
        .unwrap();
        assert_eq!((s.computer_use_screenshots, s.computer_use_steps), (true, 120));
        for steps in [0, 9, 201] {
            assert!(s.apply(SettingsPatch { computer_use_steps: Some(steps), ..Default::default() }).is_err());
        }
        assert_eq!(s.computer_use_steps, 120);
    }

    #[test]
    fn disabled_tools_are_validated_sorted_and_deduplicated() {
        let mut s = AppSettings::default();
        assert!(s.disabled_tools.is_empty());
        let names = ["write_text_file", "list_directory", "write_text_file"].map(String::from).to_vec();
        s.apply(SettingsPatch { disabled_tools: Some(names), ..Default::default() }).unwrap();
        assert_eq!(s.disabled_tools, ["list_directory", "write_text_file"]);
        for bad in [vec![String::new()], vec!["a b".into()], vec!["x".repeat(65)], vec!["t".into(); 129]] {
            assert!(s.apply(SettingsPatch { disabled_tools: Some(bad), ..Default::default() }).is_err());
        }
        assert_eq!(s.disabled_tools.len(), 2);
    }

    #[test]
    fn max_fps_defaults_to_auto_and_is_validated() {
        let old: AppSettings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(old.max_fps, 0);
        let mut s = AppSettings::default();
        s.apply(SettingsPatch { max_fps: Some(144), ..Default::default() }).unwrap();
        assert_eq!(s.max_fps, 144);
        s.apply(SettingsPatch { max_fps: Some(0), ..Default::default() }).unwrap();
        assert_eq!(s.max_fps, 0);
        assert!(s.apply(SettingsPatch { max_fps: Some(5), ..Default::default() }).is_err());
        assert!(s.apply(SettingsPatch { max_fps: Some(5000), ..Default::default() }).is_err());
        assert_eq!(s.max_fps, 0);
    }

    #[test]
    fn patch_validates_and_clamps() {
        let mut s = AppSettings::default();
        s.apply(SettingsPatch { aurora_intensity: Some(7.0), expanded_width: Some(10.0), ..Default::default() })
            .unwrap();
        assert_eq!(s.aurora_intensity, 1.0);
        assert_eq!(s.expanded_width, 480.0);
        assert!(s.apply(SettingsPatch { aurora_intensity: Some(f32::NAN), ..Default::default() }).is_err());
        assert!(s.apply(SettingsPatch { custom_instructions: Some("x".repeat(4001)), ..Default::default() }).is_err());
        s.apply(SettingsPatch { last_conversation_id: Some("abc".into()), ..Default::default() }).unwrap();
        assert_eq!(s.last_conversation_id.as_deref(), Some("abc"));
        s.apply(SettingsPatch { last_conversation_id: Some(String::new()), ..Default::default() }).unwrap();
        assert_eq!(s.last_conversation_id, None);
    }

    #[tokio::test]
    async fn settings_persist_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        {
            let store = SettingsStore::load(Db::open(&path).unwrap()).unwrap();
            store
                .patch(SettingsPatch { theme: Some(Theme::Light), hide_on_blur: Some(true), ..Default::default() })
                .await
                .unwrap();
        }
        let store = SettingsStore::load(Db::open(&path).unwrap()).unwrap();
        let s = store.get();
        assert_eq!(s.theme, Theme::Light);
        assert!(s.hide_on_blur);
    }

    #[tokio::test]
    async fn concurrent_patches_preserve_both_fields_and_cache_matches_disk() {
        let db = Db::open_in_memory().unwrap();
        let store = SettingsStore::load(db.clone()).unwrap();
        let (a, b) = tokio::join!(
            store.patch(SettingsPatch { theme: Some(Theme::Light), ..Default::default() }),
            store.patch(SettingsPatch { hide_on_blur: Some(true), ..Default::default() })
        );
        a.unwrap();
        b.unwrap();
        assert_eq!(store.get().theme, Theme::Light);
        assert!(store.get().hide_on_blur);
        assert_eq!(store.get(), db.with(|c| load(c)).unwrap());
    }

    #[tokio::test]
    async fn failed_save_keeps_cache_and_disk_at_the_previous_settings() {
        let db = Db::open_in_memory().unwrap();
        let store = SettingsStore::load(db.clone()).unwrap();
        let before = store.get();
        db.with(|c| {
            c.execute_batch(
                "CREATE TRIGGER fail_settings BEFORE INSERT ON settings BEGIN SELECT RAISE(FAIL, 'disk full'); END;",
            )?;
            Ok(())
        })
        .unwrap();
        assert!(store.patch(SettingsPatch { theme: Some(Theme::Light), ..Default::default() }).await.is_err());
        assert_eq!(store.get(), before);
        assert_eq!(store.get(), db.with(|c| load(c)).unwrap());
    }
}
