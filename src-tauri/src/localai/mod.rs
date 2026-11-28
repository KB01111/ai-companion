//! The optional local AI: a pinned llama.cpp server running a pinned Unsloth GGUF model, on this PC.
//!
//! Unsloth publishes GGUF builds of open models, and llama.cpp is the engine Unsloth Studio itself
//! uses to serve them. This module does the same job without Python, Git or a first-run sign-up:
//! the user chooses "Set up for me", and the app downloads the server and one model, checks both
//! against SHA-256 pins that are compiled in, and starts the server so only this PC can reach it.
//! It then behaves like any other OpenAI-compatible provider (`ProviderId::LocalAi`).
//!
//! Nothing here runs, and nothing is downloaded, until the user asks. The server accepts one
//! client key, which this app generates and keeps in the Windows Credential Manager; the server
//! reads it from a key file rather than a command line other programs could see.
use crate::error::{AppError, AppResult};
use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

mod install;
#[cfg(test)]
mod tests;

use install::{
    download_client, install_model, install_runtime, integrity, model_path, models_dir, plain, root, runtime_dir,
    start_url_allowed, verify_model, verify_runtime, Stamp,
};
pub use install::{manifest, Manifest, ModelPin};

pub const DEFAULT_PORT: u16 = 8321;
/// A model can take a while to load from disk: 120 s at four checks a second.
const READY_ATTEMPTS: u32 = 480;
/// The newest lines of the server's log shown when it stops straight after starting.
const LOG_TAIL_LINES: usize = 8;

/// The pinned build is the Windows x64 one.
pub fn supported() -> bool {
    cfg!(all(windows, target_arch = "x86_64"))
}

fn state_path(profile: &Path) -> PathBuf {
    root(profile).join("state.json")
}
fn key_path(profile: &Path) -> PathBuf {
    root(profile).join("server.key")
}
fn log_path(profile: &Path) -> PathBuf {
    root(profile).join("server.log")
}

fn busy() -> AppError {
    AppError::InvalidInput("Another local AI task is still running. Wait for it to finish, or cancel it.".into())
}
fn not_set_up() -> AppError {
    AppError::NotConfigured("The local AI is not set up. Choose Set up for me first.".into())
}
fn no_model() -> AppError {
    AppError::NotConfigured("No model is chosen. Download one and choose it first.".into())
}
fn unsupported() -> AppError {
    AppError::InvalidInput("The local AI is available on Windows x64 only.".into())
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct SavedState {
    port: Option<u16>,
    /// The id of the model the server runs.
    model: Option<String>,
    /// Use the graphics card when there is one. Off runs everything on the processor.
    gpu: bool,
    /// Start again at the next launch. True while the user leaves it running; Stop clears it, so a
    /// model that was put away does not occupy memory at every launch.
    auto_start: bool,
    /// Models that passed their full checksum, with what the file looked like then.
    verified: BTreeMap<String, Stamp>,
}
impl Default for SavedState {
    fn default() -> Self {
        Self { port: None, model: None, gpu: true, auto_start: false, verified: BTreeMap::new() }
    }
}
fn load_state(profile: &Path) -> SavedState {
    std::fs::read_to_string(state_path(profile))
        .ok()
        .and_then(|text| serde_json::from_str::<SavedState>(&text).ok())
        .map(|mut s| {
            s.port = s.port.filter(|p| *p >= 1024);
            // A model a newer catalog no longer offers is forgotten instead of failing every start.
            s.model = s.model.filter(|id| manifest().model(id).is_ok());
            s.verified.retain(|id, _| manifest().model(id).is_ok());
            s
        })
        .unwrap_or_default()
}
fn save_state(profile: &Path, state: &SavedState) -> AppResult<()> {
    std::fs::create_dir_all(root(profile))?;
    plain(&root(profile))?;
    crate::storage::recovery::atomic_write(&state_path(profile), &serde_json::to_vec(state)?)
}

/// The usual port when it is free, otherwise one Windows hands out.
fn choose_port() -> AppResult<u16> {
    if std::net::TcpListener::bind(("127.0.0.1", DEFAULT_PORT)).is_ok() {
        return Ok(DEFAULT_PORT);
    }
    Ok(std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum LocalAiPhase {
    /// Downloading the server program.
    Server,
    /// Downloading a model.
    Model,
    /// Loading the model into memory.
    Starting,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LocalAiProgress {
    pub phase: LocalAiPhase,
    /// The model being downloaded or loaded, when there is one.
    pub model: Option<String>,
    pub done_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LocalModelStatus {
    pub id: String,
    pub label: String,
    pub description: String,
    pub size_bytes: u64,
    pub memory_gb: u32,
    pub license: String,
    /// The file is on this PC and has the pinned size.
    pub downloaded: bool,
    /// A partial download is waiting to be continued.
    pub partial: bool,
    pub selected: bool,
    pub recommended: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LocalAiStatus {
    /// False on anything but Windows x64, where there is no pinned build.
    pub supported: bool,
    pub server_version: String,
    pub server_bytes: u64,
    /// The server program is on this PC.
    pub installed: bool,
    /// The server program does not match the pin. Repair downloads it again.
    pub damaged: bool,
    /// Set up by this app (a port was chosen and a client key saved).
    pub configured: bool,
    pub running: bool,
    pub port: Option<u16>,
    pub gpu: bool,
    pub models: Vec<LocalModelStatus>,
    /// Set while something is being downloaded or loaded.
    pub progress: Option<LocalAiProgress>,
}

struct Running {
    child: Box<dyn ChildWrapper>,
    /// Ends the server if the app ends without stopping it. Dropped with the server.
    _ends_with_app: Option<crate::platform::job::EndsWithApp>,
}

/// What is being worked on, readable without waiting for the work: Settings polls it.
#[derive(Default)]
struct Activity {
    cancel: AtomicBool,
    current: Mutex<Option<LocalAiProgress>>,
}
impl Activity {
    fn begin(&self, phase: LocalAiPhase, model: Option<&str>, total: u64) {
        self.cancel.store(false, Ordering::Relaxed);
        self.phase(phase, model, total);
    }
    fn phase(&self, phase: LocalAiPhase, model: Option<&str>, total: u64) {
        self.set(LocalAiProgress { phase, model: model.map(str::to_string), done_bytes: 0, total_bytes: total });
    }
    fn set(&self, progress: LocalAiProgress) {
        if let Ok(mut current) = self.current.lock() {
            *current = Some(progress);
        }
    }
    fn advance(&self, done: u64) {
        if let Ok(mut current) = self.current.lock() {
            if let Some(p) = current.as_mut() {
                p.done_bytes = done;
            }
        }
    }
    fn end(&self) {
        if let Ok(mut current) = self.current.lock() {
            *current = None;
        }
    }
    fn snapshot(&self) -> Option<LocalAiProgress> {
        self.current.lock().ok().and_then(|c| c.clone())
    }
}

/// The one managed server process. The lock keeps installs, starts and removals from overlapping;
/// an action that finds it taken says so instead of queueing behind a download.
#[derive(Default)]
pub struct LocalAi {
    running: tokio::sync::Mutex<Option<Running>>,
    /// Mirrors whether `running` holds a live process, for status reads while the lock is taken.
    alive: AtomicBool,
    activity: Arc<Activity>,
}

impl LocalAi {
    /// Ask the download or start in progress to stop. A download keeps what it has.
    pub fn cancel(&self) {
        self.activity.cancel.store(true, Ordering::Relaxed);
    }

    fn lock(&self) -> AppResult<tokio::sync::MutexGuard<'_, Option<Running>>> {
        self.running.try_lock().map_err(|_| busy())
    }

    pub async fn status(&self, profile: &Path) -> LocalAiStatus {
        let progress = self.activity.snapshot();
        // While a task holds the lock the process cannot be inspected; the mirror is current enough.
        if let Ok(mut running) = self.running.try_lock() {
            if running.as_mut().is_some_and(|r| !matches!(r.child.try_wait(), Ok(None))) {
                *running = None;
            }
            self.alive.store(running.is_some(), Ordering::Relaxed);
        }
        let mut status = self.status_now(profile, progress);
        if status.installed && status.progress.is_none() {
            let profile = profile.to_path_buf();
            let intact = tokio::task::spawn_blocking(move || verify_runtime(&profile, &manifest().runtime).is_ok())
                .await
                .unwrap_or(false);
            status.damaged = !intact;
        }
        status
    }

    fn status_now(&self, profile: &Path, progress: Option<LocalAiProgress>) -> LocalAiStatus {
        let m = manifest();
        let state = load_state(profile);
        let models = m
            .models
            .iter()
            .map(|pin| {
                let path = model_path(profile, pin);
                let downloaded = std::fs::metadata(&path).is_ok_and(|meta| meta.is_file() && meta.len() == pin.size);
                let part = models_dir(profile).join(format!("{}.part", pin.file));
                LocalModelStatus {
                    id: pin.id.clone(),
                    label: pin.label.clone(),
                    description: pin.description.clone(),
                    size_bytes: pin.size,
                    memory_gb: pin.memory_gb,
                    license: pin.license.clone(),
                    downloaded,
                    partial: !downloaded && part.is_file(),
                    selected: state.model.as_deref() == Some(pin.id.as_str()),
                    recommended: pin.id == m.default_model,
                }
            })
            .collect();
        LocalAiStatus {
            supported: supported(),
            server_version: m.runtime.version.clone(),
            server_bytes: m.runtime.size,
            installed: runtime_dir(profile, &m.runtime).join(install::SERVER).is_file(),
            damaged: false,
            configured: state.port.is_some(),
            running: self.alive.load(Ordering::Relaxed),
            port: state.port,
            gpu: state.gpu,
            models,
            progress,
        }
    }

    /// Download what is missing (the server, the model), choose a port and start. Returns the port.
    pub async fn set_up(&self, profile: &Path, model: Option<&str>, client_key: &str) -> AppResult<u16> {
        if !supported() {
            return Err(unsupported());
        }
        let m = manifest();
        let pin = m.model(model.unwrap_or(&m.default_model))?;
        let mut running = self.lock()?;
        self.stop_locked(&mut running).await;
        self.activity.cancel.store(false, Ordering::Relaxed);
        let result = async {
            self.ensure_runtime(profile).await?;
            if self.activity.cancel.load(Ordering::Relaxed) {
                return Err(AppError::InvalidInput("Setup cancelled.".into()));
            }
            let mut state = load_state(profile);
            self.ensure_model(profile, pin, &mut state).await?;
            if self.activity.cancel.load(Ordering::Relaxed) {
                return Err(AppError::InvalidInput("Setup cancelled.".into()));
            }
            let port = choose_port()?;
            state.port = Some(port);
            state.model = Some(pin.id.clone());
            state.auto_start = true;
            self.activity.phase(LocalAiPhase::Starting, Some(&pin.id), 0);
            self.start_locked(profile, &state, client_key, &mut running).await?;
            // Recorded only once the server answers, so a failed setup leaves nothing behind that
            // makes the panel look set up.
            if let Err(error) = save_state(profile, &state) {
                self.stop_locked(&mut running).await;
                return Err(error);
            }
            Ok(port)
        }
        .await;
        self.activity.end();
        result
    }

    /// Undo a setup whose client key could not be kept: stop the server and forget its port.
    pub async fn abandon_setup(&self, profile: &Path) -> AppResult<()> {
        let mut running = self.lock()?;
        self.stop_locked(&mut running).await;
        let mut state = load_state(profile);
        state.port = None;
        state.auto_start = false;
        save_state(profile, &state)
    }

    /// Start a server that was set up before. Does nothing when it already runs.
    pub async fn start(&self, profile: &Path, client_key: &str) -> AppResult<()> {
        let mut running = self.lock()?;
        if running.as_mut().is_some_and(|r| matches!(r.child.try_wait(), Ok(None))) {
            return Ok(());
        }
        let mut state = load_state(profile);
        state.port.ok_or_else(not_set_up)?;
        state.model.as_deref().ok_or_else(no_model)?;
        self.activity.begin(LocalAiPhase::Starting, state.model.as_deref(), 0);
        let result = self.start_locked(profile, &state, client_key, &mut running).await;
        self.activity.end();
        if result.is_ok() && !state.auto_start {
            state.auto_start = true;
            save_state(profile, &state)?;
        }
        result
    }

    pub async fn stop(&self, profile: &Path) -> AppResult<()> {
        let mut running = self.lock()?;
        self.stop_locked(&mut running).await;
        let mut state = load_state(profile);
        if state.auto_start {
            state.auto_start = false;
            save_state(profile, &state)?;
        }
        Ok(())
    }

    /// Download a model without switching to it.
    pub async fn install_model(&self, profile: &Path, model: &str) -> AppResult<()> {
        if !supported() {
            return Err(unsupported());
        }
        let pin = manifest().model(model)?;
        let _running = self.lock()?;
        self.activity.cancel.store(false, Ordering::Relaxed);
        let mut state = load_state(profile);
        let result = self.ensure_model(profile, pin, &mut state).await;
        self.activity.end();
        result
    }

    /// Run another downloaded model. A running server restarts on it.
    pub async fn use_model(&self, profile: &Path, model: &str, client_key: &str) -> AppResult<()> {
        let pin = manifest().model(model)?;
        let mut running = self.lock()?;
        let mut state = load_state(profile);
        state.port.ok_or_else(not_set_up)?;
        if !model_path(profile, pin).is_file() {
            return Err(AppError::NotConfigured(format!("{} is not downloaded yet.", pin.label)));
        }
        let was_running = running.as_mut().is_some_and(|r| matches!(r.child.try_wait(), Ok(None)));
        self.stop_locked(&mut running).await;
        state.model = Some(pin.id.clone());
        save_state(profile, &state)?;
        if was_running {
            self.activity.begin(LocalAiPhase::Starting, Some(&pin.id), 0);
            let result = self.start_locked(profile, &state, client_key, &mut running).await;
            self.activity.end();
            return result;
        }
        Ok(())
    }

    /// Delete a downloaded model (or a partial download of it). The model in use stops first.
    pub async fn remove_model(&self, profile: &Path, model: &str) -> AppResult<()> {
        let pin = manifest().model(model)?;
        let mut running = self.lock()?;
        let mut state = load_state(profile);
        if state.model.as_deref() == Some(pin.id.as_str()) {
            self.stop_locked(&mut running).await;
            state.model = None;
            state.auto_start = false;
        }
        state.verified.remove(&pin.id);
        for path in [model_path(profile, pin), models_dir(profile).join(format!("{}.part", pin.file))] {
            if path.exists() {
                plain(&path)?;
                std::fs::remove_file(&path)?;
            }
        }
        save_state(profile, &state)
    }

    /// Use the graphics card, or only the processor. A running server restarts to apply it.
    pub async fn set_gpu(&self, profile: &Path, enabled: bool, client_key: &str) -> AppResult<()> {
        let mut running = self.lock()?;
        let mut state = load_state(profile);
        if state.gpu == enabled {
            return Ok(());
        }
        let was_running = running.as_mut().is_some_and(|r| matches!(r.child.try_wait(), Ok(None)));
        state.gpu = enabled;
        save_state(profile, &state)?;
        if was_running {
            self.stop_locked(&mut running).await;
            self.activity.begin(LocalAiPhase::Starting, state.model.as_deref(), 0);
            let result = self.start_locked(profile, &state, client_key, &mut running).await;
            self.activity.end();
            return result;
        }
        Ok(())
    }

    /// Download the pinned files again over missing or changed ones, then start. Saved settings and
    /// the other downloaded models are kept.
    pub async fn repair(&self, profile: &Path, client_key: &str) -> AppResult<()> {
        if !supported() {
            return Err(unsupported());
        }
        let mut running = self.lock()?;
        self.stop_locked(&mut running).await;
        self.activity.cancel.store(false, Ordering::Relaxed);
        let result = async {
            let mut state = load_state(profile);
            state.port.ok_or_else(not_set_up)?;
            self.ensure_runtime(profile).await?;
            if let Some(pin) = state.model.as_deref().map(|id| manifest().model(id)).transpose()? {
                state.verified.remove(&pin.id);
                self.ensure_model(profile, pin, &mut state).await?;
            }
            state.auto_start = true;
            self.activity.phase(LocalAiPhase::Starting, state.model.as_deref(), 0);
            self.start_locked(profile, &state, client_key, &mut running).await?;
            save_state(profile, &state)
        }
        .await;
        self.activity.end();
        result
    }

    /// Stop the server and forget the setup: the key file goes and the port is cleared, so Set up
    /// is offered again. The downloaded program and models are kept, so setting up again is quick.
    pub async fn forget_credentials(&self, profile: &Path) -> AppResult<()> {
        let mut running = self.lock()?;
        self.stop_locked(&mut running).await;
        match std::fs::remove_file(key_path(profile)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(AppError::Io(format!("Could not delete the local AI key file: {e}"))),
        }
        if state_path(profile).exists() {
            let mut state = load_state(profile);
            state.port = None;
            state.auto_start = false;
            save_state(profile, &state)?;
        }
        Ok(())
    }

    /// Stop the server and delete the program, every model, the key file and the settings.
    pub async fn remove(&self, profile: &Path) -> AppResult<()> {
        let mut running = self.lock()?;
        self.stop_locked(&mut running).await;
        let root = root(profile);
        if root.exists() {
            plain(&root)?;
            std::fs::remove_dir_all(&root)?;
        }
        Ok(())
    }

    /// Install the server program when it is missing or does not match its pin.
    async fn ensure_runtime(&self, profile: &Path) -> AppResult<()> {
        let r = &manifest().runtime;
        let checked = {
            let profile = profile.to_path_buf();
            tokio::task::spawn_blocking(move || verify_runtime(&profile, &manifest().runtime).is_ok())
                .await
                .unwrap_or(false)
        };
        if checked {
            return Ok(());
        }
        if !start_url_allowed(&r.url) {
            return Err(integrity("pin"));
        }
        self.activity.phase(LocalAiPhase::Server, None, r.size);
        let activity = self.activity.clone();
        install_runtime(profile, r, &download_client()?, &self.activity.cancel, &move |done| activity.advance(done))
            .await?;
        // Whatever was installed is checked again before anything runs it.
        let profile = profile.to_path_buf();
        tokio::task::spawn_blocking(move || verify_runtime(&profile, &manifest().runtime))
            .await
            .map_err(|_| AppError::Internal("The local AI check stopped.".into()))??;
        Ok(())
    }

    /// Download a model when it is missing or does not match its pin, and record that it passed.
    async fn ensure_model(&self, profile: &Path, pin: &ModelPin, state: &mut SavedState) -> AppResult<()> {
        let trusted = state.verified.get(&pin.id).copied();
        let present = {
            let (profile, pin_id) = (profile.to_path_buf(), pin.id.clone());
            tokio::task::spawn_blocking(move || {
                let pin = manifest().model(&pin_id)?;
                verify_model(&profile, pin, trusted).map(|(_, stamp)| stamp)
            })
            .await
            .map_err(|_| AppError::Internal("The model check stopped.".into()))?
        };
        // `present` is the model's check result: a failure here means "download it", not an error.
        let stamp = match present {
            Ok(stamp) => stamp,
            Err(_) => {
                if !start_url_allowed(&pin.url()) {
                    return Err(integrity("pin"));
                }
                // A changed file is replaced; a partial download is continued.
                self.activity.phase(LocalAiPhase::Model, Some(&pin.id), pin.size);
                let activity = self.activity.clone();
                install_model(profile, pin, &download_client()?, &self.activity.cancel, &move |done| {
                    activity.advance(done)
                })
                .await?
            }
        };
        state.verified.insert(pin.id.clone(), stamp);
        save_state(profile, state)
    }

    async fn stop_locked(&self, running: &mut Option<Running>) {
        if let Some(mut current) = running.take() {
            let _ = Box::into_pin(current.child.kill()).await;
        }
        self.alive.store(false, Ordering::Relaxed);
    }

    async fn start_locked(
        &self,
        profile: &Path,
        state: &SavedState,
        client_key: &str,
        running: &mut Option<Running>,
    ) -> AppResult<()> {
        let m = manifest();
        let port = state.port.ok_or_else(not_set_up)?;
        let pin = m.model(state.model.as_deref().ok_or_else(no_model)?)?;
        let (executable, model_file, stamp) = {
            let (profile, trusted, id) = (profile.to_path_buf(), state.verified.get(&pin.id).copied(), pin.id.clone());
            tokio::task::spawn_blocking(move || {
                let program = verify_runtime(&profile, &manifest().runtime)?;
                let (model, stamp) = verify_model(&profile, manifest().model(&id)?, trusted)?;
                AppResult::Ok((program, model, stamp))
            })
            .await
            .map_err(|_| AppError::Internal("The local AI check stopped.".into()))??
        };
        if state.verified.get(&pin.id) != Some(&stamp) {
            // The file was changed on disk but still matches its pin: remember what it looks like now.
            let mut fresh = state.clone();
            fresh.verified.insert(pin.id.clone(), stamp);
            save_state(profile, &fresh)?;
        }
        write_key(profile, client_key)?;
        let log = std::fs::File::create(log_path(profile))?;
        let mut command = tokio::process::Command::new(executable);
        command
            .args(server_arguments(&model_file, &key_path(profile), &pin.id, port, pin.context, state.gpu))
            .current_dir(root(profile))
            .stdin(Stdio::null())
            .stdout(Stdio::from(log.try_clone()?))
            .stderr(Stdio::from(log));
        let mut command = CommandWrap::from(command);
        command.wrap(KillOnDrop);
        #[cfg(windows)]
        {
            use ::windows::Win32::System::Threading::CREATE_NO_WINDOW;
            use process_wrap::tokio::CreationFlags;
            command.wrap(CreationFlags(CREATE_NO_WINDOW));
        }
        let mut child =
            command.spawn().map_err(|e| AppError::Io(format!("Could not start the local AI server: {e}")))?;
        // A model server holds gigabytes and a port: it must not outlive an app that is killed.
        let ends_with_app = crate::platform::job::end_with_app(child.as_ref(), "the local AI server");
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let base = format!("http://127.0.0.1:{port}");
        for _ in 0..READY_ATTEMPTS {
            if self.activity.cancel.load(Ordering::Relaxed) {
                let _ = Box::into_pin(child.kill()).await;
                return Err(AppError::InvalidInput("Loading the model was cancelled.".into()));
            }
            if !matches!(child.try_wait(), Ok(None)) {
                return Err(AppError::Io(format!(
                    "The local AI server stopped right after starting.{}",
                    log_tail(profile)
                )));
            }
            let ready = client.get(format!("{base}/health")).send().await.is_ok_and(|r| r.status().is_success());
            // The key must be accepted too, so a different program on this port is not mistaken for ours.
            if ready
                && client
                    .get(format!("{base}/v1/models"))
                    .bearer_auth(client_key)
                    .send()
                    .await
                    .is_ok_and(|r| r.status().is_success())
            {
                *running = Some(Running { child, _ends_with_app: ends_with_app });
                self.alive.store(true, Ordering::Relaxed);
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let _ = Box::into_pin(child.kill()).await;
        Err(AppError::Io(format!(
            "The local AI server did not become ready in time. A larger model may need more memory than this PC has free.{}",
            log_tail(profile)
        )))
    }
}

/// The server's command line. It binds this PC only, serves the one model under its pinned id,
/// reads the client key from a file, and has its web page, slot monitor and thinking mode off.
///
/// The window is large on purpose: Prime's own instructions and tool descriptions are about 10,000
/// tokens, and its admission check counts serialized bytes as tokens, so anything under about 40,000
/// is refused before the model is asked ("context exceeds the host token budget").
fn server_arguments(model: &Path, key_file: &Path, alias: &str, port: u16, context: u32, gpu: bool) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "--model".into(),
        model.to_string_lossy().into_owned(),
        "--alias".into(),
        alias.into(),
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string(),
        "--api-key-file".into(),
        key_file.to_string_lossy().into_owned(),
        "--ctx-size".into(),
        context.to_string(),
        // An 8-bit cache halves the memory the large window costs. It needs flash attention.
        "--cache-type-k".into(),
        "q8_0".into(),
        "--cache-type-v".into(),
        "q8_0".into(),
        "--flash-attn".into(),
        "on".into(),
        "--parallel".into(),
        "1".into(),
        "--jinja".into(),
        "--no-webui".into(),
        "--no-slots".into(),
        "--reasoning".into(),
        "off".into(),
    ];
    if !gpu {
        args.extend(["--n-gpu-layers".into(), "0".into()]);
    }
    args
}

fn write_key(profile: &Path, client_key: &str) -> AppResult<()> {
    std::fs::create_dir_all(root(profile))?;
    plain(&root(profile))?;
    crate::storage::recovery::atomic_write(&key_path(profile), client_key.as_bytes())
}

/// The last few lines of the server's log, for an error message. Keys are removed by the error path.
fn log_tail(profile: &Path) -> String {
    let Ok(text) = std::fs::read_to_string(log_path(profile)) else {
        return String::new();
    };
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(LOG_TAIL_LINES)..].join(" | ");
    if tail.is_empty() {
        String::new()
    } else {
        format!(" Its last messages: {}", tail.chars().take(900).collect::<String>())
    }
}

/// The address the Local AI provider should use for a managed server on `port`. `None` means the
/// provider's default address already matches.
pub fn endpoint_override(port: u16) -> Option<String> {
    (port != DEFAULT_PORT).then(|| format!("http://127.0.0.1:{port}/v1"))
}

/// The prompt window the managed server runs a model with, which is also what the app plans against.
/// `None` for a model id this app did not install, for example a server of the user's own.
pub fn context_window(model: &str) -> Option<u32> {
    manifest().model(model).ok().map(|pin| pin.context)
}

/// A client key only this app and its managed server know.
pub fn new_client_key() -> String {
    format!("helios-{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

/// Whether Settings should restart the server at launch: set up, a model chosen, and left running.
pub fn wants_auto_start(profile: &Path) -> bool {
    let state = load_state(profile);
    supported() && state.port.is_some() && state.model.is_some() && state.auto_start
}
pub fn saved_port(profile: &Path) -> Option<u16> {
    load_state(profile).port
}
#[cfg(test)]
pub(crate) fn state_for_tests(profile: &Path) -> (Option<u16>, Option<String>, bool) {
    let s = load_state(profile);
    (s.port, s.model, s.gpu)
}
#[cfg(test)]
pub(crate) fn stamp_for_tests(path: &Path) -> Option<Stamp> {
    install::stamp_of(path)
}
