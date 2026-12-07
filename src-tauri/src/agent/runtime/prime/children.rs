//! Bounded, run-owned recursive sessions. No daemon, resident shell or new grants.
use super::*;
use crate::agent::events::SubagentProgress;
use pa_core::{
    kernel::{
        process::KernelHostLease,
        shared::{host_handler, HostRequestHandlers, HostRequestPayload},
    },
    session::manager::SessionManager,
    session_engine::rlm_host::*,
};
use session::{OwnedSession, SessionPolicy};
use std::collections::BTreeMap;

const MAX_CHILDREN: usize = 2;
const MAX_DEPTH: u32 = 2;
const MAX_RETAINED: usize = 32;
pub(super) const OPERATIONS: [&str; 8] = [
    "rlm.end_turn",
    "rlm.run",
    "rlm.collect",
    "rlm.list_subagents",
    "rlm.delete_subagent",
    "rlm.rename",
    "rlm.find_models",
    "rlm.progress.note",
];

pub(super) struct Family {
    policy: SessionPolicy,
    slots: Arc<tokio::sync::Semaphore>,
    rows: Mutex<BTreeMap<String, Row>>,
    work: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    closing: AtomicBool,
    changed: tokio::sync::Notify,
    phase: Mutex<RuntimePhase>,
}
#[derive(Clone)]
pub(super) struct Host {
    family: Arc<Family>,
    context: Arc<PrimeRunContext>,
    provider: Arc<PrimeProvider>,
    child_id: Option<String>,
    pub depth: u32,
}
struct RequestHost {
    host: Host,
    origin: Arc<dyn KernelHostLease>,
}
struct Row {
    id: String,
    name: String,
    parent: Option<String>,
    context: Arc<PrimeRunContext>,
    status: &'static str,
    answer: Option<String>,
    error: Option<String>,
    started: Instant,
    duration: Option<u64>,
    deleted: bool,
    note: Option<String>,
    note_at: Option<Instant>,
}
impl Family {
    pub fn new(policy: SessionPolicy) -> Arc<Self> {
        Arc::new(Self {
            policy,
            slots: Arc::new(tokio::sync::Semaphore::new(MAX_CHILDREN)),
            rows: Mutex::new(BTreeMap::new()),
            work: Mutex::new(vec![]),
            closing: AtomicBool::new(false),
            changed: tokio::sync::Notify::new(),
            phase: Mutex::new(RuntimePhase::Preparing),
        })
    }
    pub fn root(self: &Arc<Self>, context: Arc<PrimeRunContext>) -> Host {
        Host { family: self.clone(), context, provider: self.policy.provider.clone(), child_id: None, depth: 0 }
    }
    pub fn progress(&self, phase: RuntimePhase) -> RuntimeProgress {
        RuntimeProgress {
            engine: "prime".into(),
            profile_id: self.policy.provider.profile_id().into(),
            phase,
            subagents: self
                .rows
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .values()
                .filter(|row| !row.deleted)
                .map(Row::progress)
                .collect(),
        }
    }
    pub fn publish(&self, phase: RuntimePhase) {
        let mut current = self.phase.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *current = phase;
        self.policy.shared.emit(AgentEventPayload::RuntimeUpdated { runtime: self.progress(phase) });
    }
    fn publish_current(&self) {
        let current = self.phase.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.policy.shared.emit(AgentEventPayload::RuntimeUpdated { runtime: self.progress(*current) });
    }
    pub async fn drain(&self) -> AppResult<()> {
        self.closing.store(true, Ordering::SeqCst);
        let work = std::mem::take(&mut *self.work.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        let contexts = self
            .rows
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .map(|row| row.context.clone())
            .collect::<Vec<_>>();
        for context in &contexts {
            context.revoke();
        }
        tokio::time::timeout(Duration::from_secs(5), async {
            let (tasks, drains) = tokio::join!(
                futures_util::future::join_all(work),
                futures_util::future::join_all(contexts.iter().map(|context| context.revoke_and_drain()))
            );
            let mut failure = None;
            for task in tasks {
                if let Err(error) = task {
                    failure.get_or_insert_with(|| AppError::Internal(format!("Prime child did not settle: {error}")));
                }
            }
            for drain in drains {
                if let Err(error) = drain {
                    failure.get_or_insert_with(|| prime_error(error));
                }
            }
            if let Some(error) = failure {
                return Err(error);
            }
            Ok(())
        })
        .await
        .map_err(|_| AppError::Internal("Prime child cleanup exceeded its owned drain bound.".into()))?
    }
}
impl Host {
    fn request(&self, payload: &HostRequestPayload) -> anyhow::Result<RequestHost> {
        let origin = payload
            .host_lease
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Child operation has no originating execution lease"))?;
        origin.check()?;
        anyhow::ensure!(
            !self.context.cancel().is_cancelled() && !self.family.closing.load(Ordering::SeqCst),
            "The originating Prime task ended"
        );
        Ok(RequestHost { host: self.clone(), origin })
    }
    pub fn handlers(&self) -> HostRequestHandlers {
        let mut handlers = HostRequestHandlers::new();
        for operation in OPERATIONS.into_iter().filter(|operation| *operation != "rlm.end_turn") {
            let host = self.clone();
            handlers.register(operation,host_handler(move |payload| {
                let host=host.clone();
                async move {
                    let scoped=host.request(&payload)?;
                    let data=&payload.data;
                    let result=match operation {
                        "rlm.run"=>{
                            let prompt=string(data,"prompt",64*1024)?;
                            let kwargs=data.get("kwargs").and_then(Value::as_object).ok_or_else(||anyhow::anyhow!("Expected child options"))?;
                            anyhow::ensure!(kwargs.keys().all(|key|matches!(key.as_str(),"name"|"model"|"thinking"|"cwd")),"Unsupported child option");
                            serde_json::to_value(scoped.spawn(RlmSpawnRequest {prompt,name:optional_string(kwargs,"name")?,model:optional_string(kwargs,"model")?,thinking:optional_string(kwargs,"thinking")?,cwd:optional_string(kwargs,"cwd")?,spawned_by_request_id:None,factory:None}).await?)?
                        }
                        "rlm.list_subagents"=>json!({"subagents":scoped.list_subagents().await?}),
                        "rlm.collect"=>{
                            let targets=data.get("targets").and_then(Value::as_array).ok_or_else(||anyhow::anyhow!("Expected child selectors"))?;
                            anyhow::ensure!(targets.len()<=MAX_RETAINED,"Too many child selectors");
                            let targets=targets.iter().map(|value|value.as_str().filter(|value|!value.is_empty()&&value.len()<=200).map(str::to_string).ok_or_else(||anyhow::anyhow!("Invalid child selector"))).collect::<anyhow::Result<Vec<_>>>()?;
                            let timeout=data.get("timeout_ms").and_then(Value::as_u64).filter(|value|*value<=60_000).ok_or_else(||anyhow::anyhow!("Child wait must be 0–60000 milliseconds"))?;
                            json!({"results":scoped.collect(targets,timeout).await?})
                        }
                        "rlm.delete_subagent"=>serde_json::to_value(scoped.delete_subagent(string(data,"target",200)?).await?)?,
                        "rlm.rename"=>{
                            let name=string(data,"name",256)?;
                            let target=data.get("session_id").filter(|value|!value.is_null()).map(|value|value.as_str().map(str::to_string).ok_or_else(||anyhow::anyhow!("Invalid child selector"))).transpose()?;
                            json!({"name":scoped.rename(name,target).await?})
                        }
                        "rlm.find_models"=>{
                            let model=&host.family.policy.model;
                            let query=data.get("query").and_then(Value::as_str).unwrap_or("");
                            anyhow::ensure!(query.len()<=256,"Model search is too long");
                            let selector=format!("{}/{}",model.provider,model.id);
                            let rows=if selector.to_lowercase().contains(&query.to_lowercase()) {vec![json!({"provider":model.provider,"id":model.id,"name":model.name,"selector":selector})]} else {vec![]};
                            json!({"models":rows})
                        }
                        "rlm.progress.note"=>{
                            let message=string(data,"message",2048)?;
                            anyhow::ensure!(message.encode_utf16().count()<=512,"Child progress note exceeds 512 characters");
                            let mut rows=host.family.rows.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                            scoped.origin.check()?;
                            if let Some(row)=host.child_id.as_ref().and_then(|id|rows.get_mut(id)) {
                                if row.note_at.is_some_and(|last|last.elapsed()<Duration::from_secs(10)) {json!({"accepted":false,"retry_after_ms":10_000})}
                                else {row.note=Some(message);row.note_at=Some(Instant::now());json!({"accepted":true})}
                            } else {json!({"accepted":true})}
                        }
                        _=>unreachable!(),
                    };
                    scoped.origin.check()?;
                    if matches!(operation,"rlm.progress.note"|"rlm.rename"|"rlm.delete_subagent") {
                        host.family.publish_current();
                    }
                    Ok(result)
                }
            }));
        }
        handlers
    }
}
fn string(data: &Value, key: &str, limit: usize) -> anyhow::Result<String> {
    data.get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty() && text.len() <= limit)
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("Invalid {key}"))
}
fn optional_string(data: &serde_json::Map<String, Value>, key: &str) -> anyhow::Result<Option<String>> {
    data.get(key)
        .filter(|value| !value.is_null())
        .map(|value| {
            value
                .as_str()
                .filter(|text| !text.trim().is_empty() && text.len() <= 256 && !text.chars().any(char::is_control))
                .map(str::to_string)
                .ok_or_else(|| anyhow::anyhow!("Invalid child {key}"))
        })
        .transpose()
}
fn bounded(text: &str, limit: usize) -> String {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}
impl Row {
    fn progress(&self) -> SubagentProgress {
        SubagentProgress {
            id: self.id.clone(),
            parent_id: self.parent.clone(),
            name: self.name.clone(),
            status: self.status.into(),
            note: self.note.as_deref().map(redact),
            duration_ms: self.duration,
        }
    }
    fn roster(&self) -> RlmSubagentEntry {
        RlmSubagentEntry {
            rlm_child_id: self.id.clone(),
            active_session_id: None,
            session_id: Some(self.context.identity().prime_session_id.clone()),
            session_name: self.name.clone(),
            session_dir: self.context.scratch().display().to_string(),
            status: self.status,
            activity: (self.status == "running").then_some(RlmSubagentActivity { kind: "writing", tool_name: None }),
            tool_use_count: None,
            duration_ms: self.duration,
            answer_preview: self.answer.as_deref().map(|text| bounded(text, 1024)),
            replied_since_task: None,
            progress_note: self.note.clone(),
            label: None,
            last_activity_at: None,
            activity_stale_ms: None,
        }
    }
    fn result(&self) -> RlmChildResult {
        RlmChildResult {
            rlm_child_id: self.id.clone(),
            session_name: Some(self.name.clone()),
            session_dir: Some(self.context.scratch().display().to_string()),
            status: match self.status {
                "completed" => "done",
                "error" => "error",
                "cancelled" => "cancelled",
                _ => "running",
            },
            settled: self.status != "running",
            answer_preview: self.answer.as_deref().map(|text| bounded(text, 1024)),
            answer_text: self.answer.clone(),
            error: self.error.clone(),
            duration_ms: self.duration,
            tool_use_count: None,
            replied_since_task: None,
        }
    }
}
impl RequestHost {
    fn selected(&self, targets: &[String]) -> anyhow::Result<Vec<String>> {
        self.origin.check()?;
        let rows = self.host.family.rows.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let direct = rows.values().filter(|row| !row.deleted && row.parent == self.host.child_id).collect::<Vec<_>>();
        if targets.is_empty() {
            return Ok(direct.iter().map(|row| row.id.clone()).collect());
        }
        targets
            .iter()
            .map(|target| {
                direct
                    .iter()
                    .find(|row| &row.id == target || &row.name == target)
                    .map(|row| row.id.clone())
                    .ok_or_else(|| anyhow::anyhow!("No direct child matches {target}"))
            })
            .collect()
    }
}
impl RlmSubagentHost for RequestHost {
    fn spawn(&self, request: RlmSpawnRequest) -> RlmHostFuture<RlmSpawnHandle> {
        let host = self.host.clone();
        let origin = self.origin.clone();
        Box::pin(async move {
            origin.check()?;
            anyhow::ensure!(host.depth < MAX_DEPTH, "The shared Prime recursion depth limit is two");
            anyhow::ensure!(
                !request.prompt.trim().is_empty() && request.prompt.len() <= 64 * 1024,
                "Invalid child prompt"
            );
            anyhow::ensure!(request.factory.is_none(), "Publishing/factory child runs are unavailable");
            let name = request.name.ok_or_else(|| anyhow::anyhow!("A child needs a name"))?;
            anyhow::ensure!(
                !name.trim().is_empty() && name.len() <= 256 && !name.chars().any(char::is_control),
                "Invalid child name"
            );
            let model = &host.family.policy.model;
            let selector = format!("{}/{}", model.provider, model.id);
            anyhow::ensure!(
                request.model.as_ref().is_none_or(|value| value == &selector || value == &model.id),
                "A child cannot expand the parent model grant"
            );
            anyhow::ensure!(request.thinking.is_none(), "Child reasoning inherits the parent model settings");
            if let Some(cwd) = request.cwd {
                // Reject outside paths without even probing their metadata in the host.
                anyhow::ensure!(
                    std::path::Path::new(&cwd) == std::path::Path::new(host.context.cwd())
                        || std::path::Path::new(&cwd).components().all(|part| part == std::path::Component::CurDir),
                    "A child cannot change the parent workspace grant"
                );
            }
            let permit = host
                .family
                .slots
                .clone()
                .try_acquire_owned()
                .map_err(|_| anyhow::anyhow!("Two child agents are already active in this task"))?;
            let id = uuid::Uuid::new_v4().to_string();
            let (run, audit_id, audit_name, execution) = (
                host.context.identity().run_id.clone(),
                id.clone(),
                name.clone(),
                origin.context().execution_id.clone(),
            );
            host.family
                .policy
                .shared
                .db
                .call(move |conn| {
                    audit::log(
                        conn,
                        "prime.child_requested",
                        Some(&run),
                        Some(&audit_id),
                        json!({"name":audit_name,"originExecutionId":execution}),
                    )
                })
                .await
                .map_err(prime_error)?;
            origin.check()?;
            let mut work = host.family.work.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            origin.check()?;
            anyhow::ensure!(
                !host.family.closing.load(Ordering::SeqCst) && !host.context.cancel().is_cancelled(),
                "The originating task ended"
            );
            let mut rows = host.family.rows.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            origin.check()?;
            anyhow::ensure!(rows.len() < MAX_RETAINED, "The retained child roster is full for this task");
            anyhow::ensure!(
                !rows.values().any(|row| !row.deleted && row.parent == host.child_id && row.name == name),
                "A direct child already has that name"
            );
            let scratch = host.context.scratch().join(format!("child-{id}"));
            std::fs::create_dir(&scratch)?;
            let session = SessionManager::in_memory(host.context.cwd());
            let context = host.context.child_session(session.get_session_id().into(), &scratch)?;
            let provider = host.provider.for_child(context.clone())?;
            let child = Host {
                family: host.family.clone(),
                context: context.clone(),
                provider: provider.clone(),
                child_id: Some(id.clone()),
                depth: host.depth + 1,
            };
            let mut policy = host.family.policy.clone();
            policy.provider = provider;
            policy.namespace = Some(id.clone());
            policy.children = Some(child.clone());
            origin.check()?;
            rows.insert(
                id.clone(),
                Row {
                    id: id.clone(),
                    name: name.clone(),
                    parent: host.child_id.clone(),
                    context: context.clone(),
                    status: "running",
                    answer: None,
                    error: None,
                    started: Instant::now(),
                    duration: None,
                    deleted: false,
                    note: None,
                    note_at: None,
                },
            );
            drop(rows);
            let worker_id = id.clone();
            work.push(tokio::spawn(async move {
                let _permit = permit;
                let (outcome, cancelled) = run_child(policy, context, session, &request.prompt).await;
                let mut rows = child.family.rows.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let row = rows.get_mut(&worker_id).expect("admitted child remains in its family roster");
                row.duration = Some(row.started.elapsed().as_millis().min(u64::MAX as u128) as u64);
                match outcome {
                    Ok(answer) => {
                        row.status = "completed";
                        row.answer = Some(bounded(&answer, 32 * 1024));
                    }
                    Err(error) => {
                        row.status = if cancelled { "cancelled" } else { "error" };
                        row.error = Some(bounded(&redact(&error.to_string()), 1024));
                    }
                }
                drop(rows);
                child.family.publish_current();
                child.family.changed.notify_waiters();
            }));
            drop(work);
            host.family.publish_current();
            Ok(RlmSpawnHandle { rlm_child_id: id, name, session_dir: scratch.display().to_string(), model: selector })
        })
    }
    fn create_session(&self, _: RlmCreateSessionRequest) -> RlmHostFuture<RlmCreateSessionHandle> {
        Box::pin(async { anyhow::bail!("Resident sessions cannot outlive the current Prime task") })
    }
    fn list_subagents(&self) -> RlmHostFuture<Vec<RlmSubagentEntry>> {
        let host = self.host.clone();
        let origin = self.origin.clone();
        Box::pin(async move {
            origin.check()?;
            Ok(host
                .family
                .rows
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .values()
                .filter(|row| !row.deleted && row.parent == host.child_id)
                .map(Row::roster)
                .collect())
        })
    }
    fn collect(&self, targets: Vec<String>, timeout_ms: u64) -> RlmHostFuture<Vec<RlmChildResult>> {
        let host = self.host.clone();
        let origin = self.origin.clone();
        let selected = self.selected(&targets);
        Box::pin(async move {
            let selected = selected?;
            anyhow::ensure!(timeout_ms <= 60_000, "Child wait exceeds one minute");
            let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
            loop {
                origin.check()?;
                let notified = host.family.changed.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                let results = {
                    let rows = host.family.rows.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    selected.iter().filter_map(|id| rows.get(id)).map(Row::result).collect::<Vec<_>>()
                };
                if results.iter().all(|result| result.settled) || tokio::time::Instant::now() >= deadline {
                    return Ok(results);
                }
                tokio::select! { _=host.context.cancel().cancelled()=>anyhow::bail!("The originating task ended"),_=tokio::time::sleep_until(deadline)=>{},_=notified=>{},_=tokio::time::sleep(Duration::from_millis(20))=>{} }
            }
        })
    }
    fn delete_subagent(&self, target: String) -> RlmHostFuture<RlmDeleteSubagentResult> {
        let host = self.host.clone();
        let origin = self.origin.clone();
        let selected = self.selected(&[target]);
        Box::pin(async move {
            let id = selected?.remove(0);
            origin.check()?;
            {
                let rows = host.family.rows.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                origin.check()?;
                rows[&id].context.revoke();
            }
            let scoped = RequestHost { host: host.clone(), origin: origin.clone() };
            let result = scoped.collect(vec![id.clone()], 4000).await?;
            anyhow::ensure!(result[0].settled, "Child teardown is still draining; its ownership is retained");
            origin.check()?;
            let mut rows = host.family.rows.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            origin.check()?;
            let row = rows.get_mut(&id).unwrap();
            row.deleted = true;
            Ok(RlmDeleteSubagentResult { subagent: row.roster(), outcome: Some("deleted") })
        })
    }
    fn rename(&self, name: String, target: Option<String>) -> RlmHostFuture<String> {
        let host = self.host.clone();
        let origin = self.origin.clone();
        let selected = target.map(|target| self.selected(&[target]));
        Box::pin(async move {
            origin.check()?;
            anyhow::ensure!(
                !name.trim().is_empty() && name.len() <= 256 && !name.chars().any(char::is_control),
                "Invalid child name"
            );
            let id = match selected {
                Some(ids) => ids?.remove(0),
                None => {
                    host.child_id.clone().ok_or_else(|| anyhow::anyhow!("Rename the conversation through the app"))?
                }
            };
            let mut rows = host.family.rows.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            origin.check()?;
            let parent = rows[&id].parent.clone();
            anyhow::ensure!(
                !rows.values().any(|row| row.id != id && !row.deleted && row.parent == parent && row.name == name),
                "A sibling already has that name"
            );
            rows.get_mut(&id).unwrap().name = name.clone();
            Ok(name)
        })
    }
}
async fn run_child(
    policy: SessionPolicy,
    context: Arc<PrimeRunContext>,
    session: SessionManager,
    prompt: &str,
) -> (AppResult<String>, bool) {
    let cancelled;
    let shared = policy.shared.clone();
    let namespace = policy.namespace.clone().expect("a child has its own call namespace");
    let owned = OwnedSession::create(policy, context.clone(), session, None).await;
    let result = match owned {
        Err(error) => {
            cancelled = context.cancel().is_cancelled();
            Err(error)
        }
        Ok(owned) => {
            let observer = Arc::new(PrimeEvents::new(shared.clone(), owned.ended_turn.clone()));
            let subscription = owned
                .engine
                .session
                .agent()
                .subscribe(move |event, _| {
                    let observer = observer.clone();
                    let namespace = namespace.clone();
                    let shared = shared.clone();
                    Box::pin(async move {
                        use pa_agent::types::{AgentEvent as E, AgentMessage, Message};
                        match event {
                            E::MessageEnd { message: AgentMessage::Standard(Message::Assistant(message)) } => {
                                for call in message.tool_calls() {
                                    let id = host_call_id(Some(&namespace), &call.id)?;
                                    shared.ensure_proposed(&id, &call.name, &call.arguments);
                                }
                            }
                            E::ToolExecutionEnd { tool_call_id, tool_name, result, is_error } => {
                                observer
                                    .accept(E::ToolExecutionEnd {
                                        tool_call_id: host_call_id(Some(&namespace), &tool_call_id)?,
                                        tool_name,
                                        result,
                                        is_error,
                                    })
                                    .await?;
                            }
                            _ => {}
                        }
                        Ok(())
                    })
                })
                .await;
            let result = owned.run(prompt, vec![]).await;
            cancelled = context.cancel().is_cancelled();
            let messages = owned.engine.session.agent().state().await.messages;
            let answer = messages.iter().rev().find_map(|message| match message {
                pa_agent::types::AgentMessage::Standard(pa_agent::types::Message::Assistant(message)) => Some(message),
                _ => None,
            });
            let result = result.and_then(|_| {
                let answer =
                    answer.ok_or_else(|| AppError::Internal("Child ended without an authoritative result".into()))?;
                if matches!(
                    answer.stop_reason,
                    pa_agent::types::StopReason::Error
                        | pa_agent::types::StopReason::Aborted
                        | pa_agent::types::StopReason::Length
                ) || (answer.stop_reason == pa_agent::types::StopReason::ToolUse
                    && !owned.ended_turn.load(Ordering::SeqCst))
                {
                    return Err(AppError::Internal(
                        answer
                            .error_message
                            .clone()
                            .unwrap_or_else(|| "Child stopped before completing its task".into()),
                    ));
                }
                let mut text = answer
                    .content
                    .iter()
                    .filter_map(|part| match part {
                        pa_agent::types::AssistantContent::Text(text) => Some(text.text.as_str()),
                        _ => None,
                    })
                    .collect::<String>();
                if text.is_empty() && owned.ended_turn.load(Ordering::SeqCst) {
                    text = messages
                        .iter()
                        .rev()
                        .find_map(|message| match message {
                            pa_agent::types::AgentMessage::Standard(pa_agent::types::Message::ToolResult(message)) => {
                                Some(
                                    message
                                        .content
                                        .iter()
                                        .filter_map(|part| match part {
                                            pa_agent::types::ToolResultContent::Text(text) => Some(text.text.as_str()),
                                            _ => None,
                                        })
                                        .collect::<String>(),
                                )
                            }
                            _ => None,
                        })
                        .unwrap_or_default();
                }
                Ok(text)
            });
            owned.close().await;
            subscription.unsubscribe().await;
            result
        }
    };
    let drained = context.revoke_and_drain().await.map_err(prime_error);
    (drained.and(result), cancelled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pa_core::kernel::process::{KernelHostRequestContext, KernelProcessIdentity};
    struct Origin {
        context: KernelHostRequestContext,
        cancel: CancellationToken,
    }
    impl KernelHostLease for Origin {
        fn context(&self) -> &KernelHostRequestContext {
            &self.context
        }
        fn check(&self) -> anyhow::Result<()> {
            anyhow::ensure!(!self.cancel.is_cancelled(), "Original execution ended");
            Ok(())
        }
    }
    fn fixture() -> (tempfile::TempDir, tempfile::TempDir, RequestHost, CancellationToken) {
        let (assets, scratch, context, _) = crate::agent::prime::host_tests::owner(
            crate::agent::prime::host::ExecutionBudget::new("budget".into(), 8),
            false,
        );
        let shared = super::super::super::broker_tests::shared();
        let provider = PrimeProvider::new(
            context.clone(),
            crate::agent::providers::ProviderHandle::new(ProviderId::OpenAi, "fixture", Some("http://127.0.0.1:1"))
                .unwrap(),
            "host-model".into(),
            Arc::new(crate::agent::providers::guard::ProviderGuard::new(GuardConfig::disabled())),
            ProviderPolicy {
                max_retries: 0,
                retry_base_delay: Duration::ZERO,
                idle_timeout: Duration::from_secs(1),
                max_output_tokens: 30,
                context_tokens: 4096,
                temperature: None,
                reasoning: None,
            },
            ProviderBudget::new("budget".into(), 8, 100_000, 8),
            Arc::new(|_| {}),
        )
        .unwrap();
        let model=serde_json::from_value(json!({"id":"host-model","name":"Host model","provider":"openai","api":"helios-owned","baseUrl":"","input":["text"],"reasoning":false,"contextWindow":4096,"maxTokens":30,"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0}})).unwrap();
        let tools = tools::ToolSet::empty(shared.clone());
        let family = Family::new(SessionPolicy {
            shared,
            provider,
            model,
            system: "Owned instructions".into(),
            tools,
            python_allowed: true,
            executions: crate::agent::prime::host::ExecutionBudget::new("budget".into(), 8),
            namespace: None,
            children: None,
        });
        let cancel = CancellationToken::new();
        let origin = Arc::new(Origin {
            context: KernelHostRequestContext {
                process: KernelProcessIdentity { generation: 1, nonce: "original-process".into() },
                execution_id: Some("original-execution".into()),
                request_id: "request".into(),
            },
            cancel: cancel.clone(),
        });
        (assets, scratch, RequestHost { host: family.root(context), origin }, cancel)
    }
    fn request() -> RlmSpawnRequest {
        RlmSpawnRequest {
            prompt: "Scoped child task".into(),
            name: Some("child".into()),
            model: None,
            thinking: None,
            cwd: None,
            spawned_by_request_id: None,
            factory: None,
        }
    }
    #[tokio::test]
    async fn owned_child_prompt_returns_final_answers_without_unwired_messaging() {
        let (_assets, scratch, scoped, _origin) = fixture();
        let child_dir = scratch.path().join("child");
        std::fs::create_dir(&child_dir).unwrap();
        let session = SessionManager::in_memory(scoped.host.context.cwd());
        let context = scoped.host.context.child_session(session.get_session_id().into(), &child_dir).unwrap();
        let provider = scoped.host.provider.for_child(context.clone()).unwrap();
        let child = Host {
            family: scoped.host.family.clone(),
            context: context.clone(),
            provider: provider.clone(),
            child_id: Some("child".into()),
            depth: 1,
        };
        let mut policy = child.family.policy.clone();
        policy.provider = provider;
        policy.namespace = Some("child".into());
        policy.children = Some(child);
        let owned = OwnedSession::create(policy, context, session, None).await.unwrap();
        let prompt = &owned.engine.system_prompt;
        assert!(owned.engine.skills.is_empty());
        assert!(prompt.contains("Recursive agent depth: 1 (not root)"));
        assert!(prompt.contains("Complete your task with a final answer."));
        assert!(prompt.contains("Your parent retrieves that final answer using `rlm.collect`"));
        assert!(!prompt.contains("agent_message"));
        assert!(!prompt.contains("agent_observe"));
        assert!(!prompt.contains("reply explicitly"));
        owned.close().await;
    }

    #[tokio::test]
    async fn family_limits_depth_concurrency_and_model_grants_before_startup() {
        let (_assets, _scratch, mut scoped, _origin) = fixture();
        let first = scoped.host.family.slots.clone().try_acquire_owned().unwrap();
        let second = scoped.host.family.slots.clone().try_acquire_owned().unwrap();
        assert!(scoped.spawn(request()).await.unwrap_err().to_string().contains("Two child agents"));
        drop((first, second));
        scoped.host.depth = 2;
        assert!(scoped.spawn(request()).await.unwrap_err().to_string().contains("depth limit"));
        scoped.host.depth = 0;
        let mut expanded = request();
        expanded.model = Some("ungranted/model".into());
        assert!(scoped.spawn(expanded).await.unwrap_err().to_string().contains("model grant"));
        let mut expanded = request();
        expanded.thinking = Some("high".into());
        assert!(scoped.spawn(expanded).await.is_err());
        assert!(scoped.host.family.rows.lock().unwrap().is_empty());
        assert!(scoped.host.family.work.lock().unwrap().is_empty());
    }
    #[tokio::test]
    async fn delayed_collect_expires_with_its_original_execution_while_parent_stays_live() {
        let (_assets, scratch, scoped, origin) = fixture();
        let child_dir = scratch.path().join("child");
        std::fs::create_dir(&child_dir).unwrap();
        let context = scoped.host.context.child_session("child".into(), &child_dir).unwrap();
        scoped.host.family.rows.lock().unwrap().insert(
            "child".into(),
            Row {
                id: "child".into(),
                name: "child".into(),
                parent: None,
                context,
                status: "running",
                answer: None,
                error: None,
                started: Instant::now(),
                duration: None,
                deleted: false,
                note: None,
                note_at: None,
            },
        );
        let cancel = async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            origin.cancel();
        };
        let (result, ()) =
            tokio::join!(tokio::time::timeout(Duration::from_secs(1), scoped.collect(vec![], 60_000)), cancel);
        assert!(result.expect("stale host wait must stop promptly").is_err());
        assert!(!scoped.host.context.cancel().is_cancelled());
        assert!(scoped.spawn(request()).await.is_err());
        assert!(scoped.list_subagents().await.is_err());
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn expired_spawn_cannot_cross_a_blocked_admission_lock() {
        struct CountingOrigin {
            context: KernelHostRequestContext,
            cancel: CancellationToken,
            checks: Arc<AtomicUsize>,
        }
        impl KernelHostLease for CountingOrigin {
            fn context(&self) -> &KernelHostRequestContext {
                &self.context
            }
            fn check(&self) -> anyhow::Result<()> {
                anyhow::ensure!(!self.cancel.is_cancelled(), "Original execution ended");
                self.checks.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        }
        let (_assets, _scratch, mut scoped, origin) = fixture();
        let checks = Arc::new(AtomicUsize::new(0));
        scoped.origin = Arc::new(CountingOrigin {
            context: scoped.origin.context().clone(),
            cancel: origin.clone(),
            checks: checks.clone(),
        });
        let family = scoped.host.family.clone();
        let locked_family = family.clone();
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let lock_thread = std::thread::spawn(move || {
            let held = locked_family.work.lock().unwrap();
            locked_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            drop(held);
        });
        locked_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        let result = tokio::spawn(scoped.spawn(request()));
        tokio::time::timeout(Duration::from_secs(1), async {
            while checks.load(Ordering::SeqCst) < 2 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        origin.cancel();
        release_tx.send(()).unwrap();
        lock_thread.join().unwrap();
        let result = tokio::time::timeout(Duration::from_secs(2), result).await.unwrap().unwrap();
        let admitted = family.rows.lock().unwrap().len();
        family.drain().await.unwrap();
        assert!(result.is_err(), "retired execution must not admit a new child");
        assert_eq!(admitted, 0, "no child directory/context/task may pass the retired origin's admission fence");
    }
}
