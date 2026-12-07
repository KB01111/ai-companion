//! Conversation-owned native voice sessions, observed by both windows.
use crate::{
    agent::{
        events::{AgentEvent, AgentEventPayload, EventSink},
        runtime::{
            frontend::{ContextItem, FrontendToolSpec},
            jobs::{CapabilityResult, JobContext},
            AgentRuntime, StartRunRequest, UserMessageInput,
        },
    },
    error::{AppError, AppResult},
    media_audio::{self, PcmBuffer, SharedPcm},
    storage::{
        assets, conversations, messages,
        models::{MessagePart, MessageRole},
        Db,
    },
};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum VoiceMode {
    Dictation,
    Conversation,
    ReadAloud,
}
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VoiceOptions {
    pub mode: VoiceMode,
    pub device: Option<String>,
    pub save_recording: bool,
    pub stop_on_hide: bool,
    pub message_id: Option<String>,
    pub frontend_tools: Vec<FrontendToolSpec>,
    pub context: Vec<ContextItem>,
}
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSnapshot {
    pub id: String,
    pub conversation_id: String,
    pub owner_window: String,
    pub mode: VoiceMode,
    pub phase: String,
    pub muted: bool,
    pub revision: u32,
    pub transcript: Option<String>,
    pub stop_on_hide: bool,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum VoiceControl {
    Finish,
    Mute,
    Unmute,
    Interrupt,
    Stop,
}
pub type VoiceObserver = Arc<dyn Fn(VoiceSnapshot) + Send + Sync>;
struct Control {
    snapshot: VoiceSnapshot,
    tx: tokio::sync::mpsc::Sender<VoiceControl>,
    turn: CancellationToken,
    pcm: SharedPcm,
    observer: VoiceObserver,
}
pub struct Registry {
    sessions: Mutex<HashMap<String, Control>>,
    starts: Mutex<Starts>,
    pub device_gate: Arc<tokio::sync::Semaphore>,
}
#[derive(Default)]
struct Starts {
    visible: HashMap<String, bool>,
    pending: HashMap<String, PendingStart>,
}
struct PendingStart {
    owner: String,
    stop_on_hide: bool,
    token: CancellationToken,
    parent: Option<CancellationToken>,
}
pub(crate) struct VoiceStart {
    registry: Arc<Registry>,
    id: String,
}
impl VoiceStart {
    fn activate(&self, parent: &CancellationToken) -> AppResult<()> {
        let mut starts = self.registry.starts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let allowed = starts.pending.get(&self.id).is_some_and(|p| {
            !p.token.is_cancelled() && (!p.stop_on_hide || starts.visible.get(&p.owner) != Some(&false))
        });
        if !allowed {
            parent.cancel();
            return Err(AppError::InvalidInput("Voice start cancelled because its window was hidden.".into()));
        }
        starts.pending.get_mut(&self.id).unwrap().parent = Some(parent.clone());
        Ok(())
    }
}
impl Drop for VoiceStart {
    fn drop(&mut self) {
        self.registry.starts.lock().unwrap_or_else(std::sync::PoisonError::into_inner).pending.remove(&self.id);
    }
}
impl Default for Registry {
    fn default() -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            starts: Mutex::new(Starts::default()),
            device_gate: Arc::new(tokio::sync::Semaphore::new(1)),
        }
    }
}
impl Registry {
    /// Reserve before awaiting job admission; a later show cannot resurrect a cancelled start.
    pub(crate) fn reserve(
        self: &Arc<Self>,
        owner: &str,
        stop_on_hide: bool,
        initially_visible: bool,
    ) -> AppResult<VoiceStart> {
        let mut starts = self.starts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let visible = *starts.visible.entry(owner.into()).or_insert(initially_visible);
        if stop_on_hide && !visible {
            return Err(AppError::InvalidInput("Show the window before starting voice.".into()));
        }
        let id = uuid::Uuid::new_v4().to_string();
        starts.pending.insert(
            id.clone(),
            PendingStart { owner: owner.into(), stop_on_hide, token: CancellationToken::new(), parent: None },
        );
        Ok(VoiceStart { registry: self.clone(), id })
    }
    pub(crate) fn visibility(&self, owner: &str, visible: bool) {
        let mut starts = self.starts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        starts.visible.insert(owner.into(), visible);
        if !visible {
            for pending in starts.pending.values().filter(|p| p.owner == owner && p.stop_on_hide) {
                pending.token.cancel();
                if let Some(parent) = &pending.parent {
                    parent.cancel();
                }
            }
        }
    }
    pub fn list(&self) -> Vec<VoiceSnapshot> {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .map(|c| c.snapshot.clone())
            .collect()
    }
    pub fn hidden(&self, owner: &str) -> Vec<String> {
        self.list().into_iter().filter(|c| c.owner_window == owner && c.stop_on_hide).map(|c| c.id).collect()
    }
    pub fn control(&self, id: &str, action: VoiceControl) -> AppResult<()> {
        let mut all = self.sessions.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let c = all.get_mut(id).ok_or_else(|| AppError::NotFound("Voice session has stopped.".into()))?;
        if matches!(action, VoiceControl::Finish) && c.snapshot.phase != "recording" {
            return Err(AppError::InvalidInput("Finish is available only while recording.".into()));
        }
        match action {
            VoiceControl::Mute | VoiceControl::Unmute => {
                let muted = matches!(action, VoiceControl::Mute);
                c.pcm.lock().unwrap_or_else(std::sync::PoisonError::into_inner).muted = muted;
                c.snapshot.muted = muted;
                c.snapshot.revision += 1;
                (c.observer)(c.snapshot.clone());
                return Ok(());
            }
            VoiceControl::Interrupt => {
                c.turn.cancel();
                if c.snapshot.phase != "recording" {
                    return Ok(());
                }
            }
            VoiceControl::Stop => {
                c.turn.cancel();
            }
            _ => {}
        }
        c.tx.try_send(action)
            .map_err(|_| AppError::InvalidInput("Voice control is busy. Try again shortly.".into()))?;
        if matches!(action, VoiceControl::Finish) {
            c.snapshot.phase = "finishing".into();
            c.snapshot.revision += 1;
            (c.observer)(c.snapshot.clone());
        }
        Ok(())
    }
    fn update(&self, id: &str, phase: &str, transcript: Option<String>) {
        if let Some(c) = self.sessions.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_mut(id) {
            c.snapshot.phase = phase.into();
            c.snapshot.transcript = transcript;
            c.snapshot.revision += 1;
            (c.observer)(c.snapshot.clone());
        }
    }
    fn new_turn(&self, id: &str, parent: &CancellationToken) -> CancellationToken {
        let token = parent.child_token();
        if let Some(c) = self.sessions.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_mut(id) {
            c.turn = token.clone();
        }
        token
    }
}
struct SessionGuard {
    registry: Arc<Registry>,
    id: String,
    device: CancellationToken,
}
impl Drop for SessionGuard {
    fn drop(&mut self) {
        self.device.cancel();
        let mut sessions = self.registry.sessions.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let last = sessions.len() == 1 && sessions.contains_key(&self.id);
        if let Some(mut c) = sessions.remove(&self.id) {
            c.turn.cancel();
            c.snapshot.phase = "stopped".into();
            c.snapshot.revision += 1;
            (c.observer)(c.snapshot);
        }
        if last {
            // Released under the same lock the inserting side uses, so a session starting
            // concurrently always re-asserts its request after this release.
            crate::platform::windows::set_power_request(false);
        }
    }
}

pub struct SessionInput {
    pub runtime: AgentRuntime,
    pub registry: Arc<Registry>,
    pub db: Db,
    pub profile: PathBuf,
    pub owner: String,
    pub window: String,
    pub key: String,
    pub options: VoiceOptions,
    pub observer: VoiceObserver,
    pub sink: Arc<dyn EventSink>,
    pub permit: tokio::sync::OwnedSemaphorePermit,
    pub(crate) start: VoiceStart,
}
#[async_trait::async_trait]
trait VoiceIo: Send + Sync {
    fn device(
        &self,
        pcm: SharedPcm,
        input: bool,
        output: bool,
        name: Option<String>,
        cancel: CancellationToken,
        ready: tokio::sync::oneshot::Sender<AppResult<()>>,
    );
    async fn transcribe(&self, key: &str, wav: Vec<u8>, cancel: &CancellationToken) -> AppResult<String>;
    async fn speak(&self, key: &str, text: &str, pcm: SharedPcm, cancel: &CancellationToken) -> AppResult<String>;
}
struct NativeVoiceIo;
#[async_trait::async_trait]
impl VoiceIo for NativeVoiceIo {
    fn device(
        &self,
        pcm: SharedPcm,
        input: bool,
        output: bool,
        name: Option<String>,
        cancel: CancellationToken,
        ready: tokio::sync::oneshot::Sender<AppResult<()>>,
    ) {
        let _ = media_audio::run_device(pcm, input, output, name, cancel, ready);
    }
    async fn transcribe(&self, key: &str, wav: Vec<u8>, cancel: &CancellationToken) -> AppResult<String> {
        crate::media_http::transcribe(key, wav, cancel).await
    }
    async fn speak(&self, key: &str, text: &str, pcm: SharedPcm, cancel: &CancellationToken) -> AppResult<String> {
        crate::realtime::speak(key, text, pcm, cancel).await
    }
}
pub async fn session(ctx: JobContext, input: SessionInput) -> AppResult<CapabilityResult> {
    session_with(ctx, input, Arc::new(NativeVoiceIo)).await
}
async fn session_with(ctx: JobContext, input: SessionInput, io: Arc<dyn VoiceIo>) -> AppResult<CapabilityResult> {
    let SessionInput { runtime, registry, db, profile, owner, window, key, options, observer, sink, permit, start } =
        input;
    start.activate(&ctx.token)?;
    let pcm = Arc::new(Mutex::new(PcmBuffer::default()));
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    let device = ctx.token.child_token();
    let id = ctx.id().to_string();
    let snapshot = VoiceSnapshot {
        id: id.clone(),
        conversation_id: owner.clone(),
        owner_window: window.clone(),
        mode: options.mode,
        phase: "starting".into(),
        muted: false,
        revision: 0,
        transcript: None,
        stop_on_hide: options.stop_on_hide,
    };
    registry.sessions.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(
        id.clone(),
        Control {
            snapshot: snapshot.clone(),
            tx,
            turn: CancellationToken::new(),
            pcm: pcm.clone(),
            observer: observer.clone(),
        },
    );
    observer(snapshot);
    let _guard = SessionGuard { registry: registry.clone(), id: id.clone(), device: device.clone() };
    let (ready, ready_rx) = tokio::sync::oneshot::channel();
    let work_pcm = pcm.clone();
    let mode = options.mode;
    let name = options.device.clone();
    let device_io = io.clone();
    ctx.track_device(move || {
        let _permit = permit;
        if device.is_cancelled() {
            let _ = ready.send(Err(AppError::InvalidInput("Voice start cancelled.".into())));
            return;
        }
        device_io.device(work_pcm, mode != VoiceMode::ReadAloud, mode != VoiceMode::Dictation, name, device, ready);
    });
    ready_rx.await.map_err(|_| AppError::InvalidInput("Audio device initialization stopped.".into()))??;
    // Dictation and read-aloud can outlast user activity; keep the machine awake for them. The
    // SessionGuard releases the request when the last session stops, hides or is cancelled.
    crate::platform::windows::set_power_request(true);
    if mode == VoiceMode::ReadAloud {
        let message = if let Some(message_id) = options.message_id.as_deref() {
            db.with(|c| messages::get(c, message_id))?
        } else {
            db.with(|c| messages::latest_selected_assistant_text(c, &owner))?
        }
        .filter(|m| m.conversation_id == owner && m.role == MessageRole::Assistant)
        .ok_or_else(|| AppError::NotFound("Choose an assistant text message in this chat to read aloud.".into()))?;
        let text = message
            .parts
            .iter()
            .filter_map(|p| if let MessagePart::Text { text } = p { Some(text.as_str()) } else { None })
            .collect::<Vec<_>>()
            .join("\n");
        registry.update(&id, "speaking", None);
        let turn = registry.new_turn(&id, &ctx.token);
        let transcript = io.speak(&key, &text, pcm.clone(), &turn).await?;
        return Ok(CapabilityResult::Voice { transcript });
    }
    pcm.lock().unwrap_or_else(std::sync::PoisonError::into_inner).record();
    registry.update(&id, "recording", None);
    loop {
        let action = tokio::select! {biased;_=ctx.token.cancelled()=>return Err(AppError::InvalidInput("Voice stopped.".into())),v=rx.recv()=>v.ok_or_else(||AppError::InvalidInput("Voice controls disconnected.".into()))?,_=tokio::time::sleep(std::time::Duration::from_millis(100))=>{if let Some(e)=pcm.lock().unwrap_or_else(std::sync::PoisonError::into_inner).error.clone(){return Err(AppError::InvalidInput(e));}continue;}};
        match action {
            VoiceControl::Finish => {
                let wav = pcm.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take_recording()?;
                registry.update(&id, "transcribing", None);
                let turn = registry.new_turn(&id, &ctx.token);
                let text = tokio::select! {biased;_=turn.cancelled()=>{pcm.lock().unwrap_or_else(std::sync::PoisonError::into_inner).record();registry.update(&id,"recording",None);continue;},r=io.transcribe(&key,wav.clone(),&ctx.token)=>r?};
                if mode == VoiceMode::Dictation {
                    let recording = if options.save_recording {
                        let token = ctx.token.clone();
                        let text_copy = text.clone();
                        Some(
                            ctx.blocking(move || {
                                let a = db.with(|c| {
                                    assets::import_cancellable(c, &profile, &owner, "dictation.wav", &wav[..], &token)
                                })?;
                                db.with(|c| assets::save_context(c, &a.id, &text_copy))?;
                                Ok(a)
                            })
                            .await?,
                        )
                    } else {
                        None
                    };
                    registry.update(&id, "completed", Some(text.clone()));
                    return Ok(CapabilityResult::Dictation { text, recording });
                }
                let recording = if options.save_recording {
                    let work_db = db.clone();
                    let work_profile = profile.clone();
                    let work_owner = owner.clone();
                    let token = ctx.token.clone();
                    let transcript = text.clone();
                    Some(
                        ctx.blocking(move || {
                            let a = work_db.with(|c| {
                                assets::import_cancellable(
                                    c,
                                    &work_profile,
                                    &work_owner,
                                    "voice-recording.wav",
                                    &wav[..],
                                    &token,
                                )
                            })?;
                            work_db.with(|c| assets::save_context(c, &a.id, &transcript))?;
                            Ok(a)
                        })
                        .await?,
                    )
                } else {
                    None
                };
                registry.update(&id, "thinking", Some(text.clone()));
                let turn = registry.new_turn(&id, &ctx.token);
                let answer = run_agent(
                    &ctx,
                    &AgentTurn {
                        runtime: &runtime,
                        db: &db,
                        owner: &owner,
                        window: &window,
                        options: &options,
                        sink: sink.clone(),
                    },
                    text,
                    recording,
                    &turn,
                )
                .await;
                if turn.is_cancelled() {
                    pcm.lock().unwrap_or_else(std::sync::PoisonError::into_inner).record();
                    registry.update(&id, "recording", None);
                    continue;
                }
                let answer = answer?;
                registry.update(&id, "speaking", Some(answer.clone()));
                let spoken = io.speak(&key, &answer, pcm.clone(), &turn).await;
                if !turn.is_cancelled() {
                    spoken?;
                }
                pcm.lock().unwrap_or_else(std::sync::PoisonError::into_inner).record();
                registry.update(&id, "recording", None);
            }
            VoiceControl::Interrupt => {
                pcm.lock().unwrap_or_else(std::sync::PoisonError::into_inner).interrupt();
                pcm.lock().unwrap_or_else(std::sync::PoisonError::into_inner).record();
                registry.update(&id, "recording", None);
            }
            VoiceControl::Stop => return Ok(CapabilityResult::Voice { transcript: String::new() }),
            _ => {}
        }
    }
}
struct AgentTurn<'a> {
    runtime: &'a AgentRuntime,
    db: &'a Db,
    owner: &'a str,
    window: &'a str,
    options: &'a VoiceOptions,
    sink: Arc<dyn EventSink>,
}
async fn run_agent(
    ctx: &JobContext,
    input: &AgentTurn<'_>,
    text: String,
    recording: Option<crate::storage::models::AssetRef>,
    interrupt: &CancellationToken,
) -> AppResult<String> {
    let runtime = input.runtime;
    let db = input.db;
    let owner = input.owner;
    let window = input.window;
    let options = input.options;
    let sink = input.sink.clone();
    let run_id = uuid::Uuid::new_v4().to_string();
    let assistant = uuid::Uuid::new_v4().to_string();
    let parts = recording.map(|a| {
        vec![
            crate::agent::runtime::UserPartInput::Text { text: text.clone() },
            crate::agent::runtime::UserPartInput::Asset { asset_id: a.id },
        ]
    });
    let request = StartRunRequest {
        run_id: run_id.clone(),
        conversation_id: owner.into(),
        user_message: UserMessageInput {
            id: uuid::Uuid::new_v4().to_string(),
            parent_id: db.with(|c| conversations::head(c, owner))?,
            text,
            parts,
        },
        assistant_message_id: assistant,
        frontend_tools: options.frontend_tools.clone(),
        context: options.context.clone(),
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    let sink = Arc::new(TurnSink { inner: sink, tx: Mutex::new(Some(tx)) });
    ctx.agent_turn(request, sink, window).await?;
    let result = tokio::select! {biased;_=interrupt.cancelled()=>{runtime.cancel_run(&run_id);Err(AppError::InvalidInput("Voice turn interrupted.".into()))},_=ctx.token.cancelled()=>{runtime.cancel_run(&run_id);Err(AppError::InvalidInput("Voice stopped.".into()))},r=rx=>r.map_err(|_|AppError::Internal("Voice agent stopped unexpectedly.".into()))?};
    // A terminal event precedes the runtime's final cleanup by a few instructions.
    runtime.wait_run_finished(&run_id).await;
    result
}
struct TurnSink {
    inner: Arc<dyn EventSink>,
    tx: Mutex<Option<tokio::sync::oneshot::Sender<AppResult<String>>>>,
}
impl EventSink for TurnSink {
    fn emit(&self, event: AgentEvent) {
        let outcome = match &event.payload {
            AgentEventPayload::RunCompleted { parts, .. } => Some(Ok(parts
                .iter()
                .filter_map(|p| if let MessagePart::Text { text } = p { Some(text.as_str()) } else { None })
                .collect::<Vec<_>>()
                .join("\n"))),
            AgentEventPayload::RunFailed { message, .. } | AgentEventPayload::RunUnsaved { message, .. } => {
                Some(Err(AppError::InvalidInput(message.clone())))
            }
            AgentEventPayload::RunCancelled { .. } => Some(Err(AppError::InvalidInput("Voice turn cancelled.".into()))),
            _ => None,
        };
        self.inner.emit(event);
        if let Some(result) = outcome {
            if let Some(tx) = self.tx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
                let _ = tx.send(result);
            }
        }
    }
}
#[cfg(test)]
#[path = "voice_tests.rs"]
mod tests;
