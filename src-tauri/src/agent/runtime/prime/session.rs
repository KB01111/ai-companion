//! One owned SessionEngine construction and execution path for roots and children.
use super::*;
use crate::agent::prime::host::ExecutionBudget;
use pa_core::{
    session::manager::SessionManager,
    session_engine::engine::{create_session, SessionEngine, SessionEngineConfig},
};

#[derive(Clone)]
pub(super) struct SessionPolicy {
    pub shared: Arc<RunShared>,
    pub provider: Arc<PrimeProvider>,
    pub model: pa_types::ai::Model,
    pub system: String,
    pub tools: tools::ToolSet,
    pub python_allowed: bool,
    pub commands_allowed: bool,
    pub executions: Arc<ExecutionBudget>,
    pub namespace: Option<String>,
    pub children: Option<children::Host>,
}
pub(super) struct OwnedSession {
    pub engine: Arc<SessionEngine>,
    pub ended_turn: Arc<AtomicBool>,
    context: Arc<PrimeRunContext>,
    model: pa_types::ai::Model,
    provider: Arc<PrimeProvider>,
    compact_requested: Arc<AtomicBool>,
    pub commands: Arc<contained_commands::ContainedCommandRunner>,
    pub python_state: Arc<python_state::PythonStateSession>,
    idle: tokio::sync::Mutex<Option<python_state::IdleOwner>>,
}
impl OwnedSession {
    pub async fn create(
        policy: SessionPolicy,
        context: Arc<PrimeRunContext>,
        session: SessionManager,
        namespace: Option<Arc<crate::agent::prime::namespace::OpaqueNamespace>>,
    ) -> AppResult<Self> {
        // No background-shell notice controller is installed. This flag is
        // independent of recursive-agent availability.
        let bootstrap = pa_core::kernel::bootstrap::build_rlm_bootstrap_code(&[], false);
        let python_state = python_state::PythonStateSession::new(
            context.clone(),
            policy.shared.clone(),
            namespace,
            policy.model.context_window,
        );
        let commands = contained_commands::ContainedCommandRunner::new(
            policy.shared.clone(),
            context.clone(),
            policy.executions.clone(),
            policy.commands_allowed,
            false,
            policy.namespace.clone(),
        );
        let host_tools = policy.tools.definitions(context.clone(), policy.executions.clone(), policy.namespace.clone());
        let authority = HostAuthority::new(
            context.clone(),
            policy.executions,
            if policy.children.is_some() {
                children::OPERATIONS.into_iter().map(str::to_string).collect()
            } else {
                HashSet::from(["rlm.end_turn".into()])
            },
            &bootstrap,
            false,
        )
        .map_err(prime_error)?;
        let slot = Arc::new(std::sync::OnceLock::<std::sync::Weak<SessionEngine>>::new());
        let compact_requested = Arc::new(AtomicBool::new(false));
        let ended_turn = Arc::new(AtomicBool::new(false));
        let counter = policy.provider.clone();
        let boundary_slot = slot.clone();
        let boundary_model = policy.model.clone();
        let requested = compact_requested.clone();
        let ended = ended_turn.clone();
        let mut engine = create_session(SessionEngineConfig {
            cwd: context.cwd().into(),
            agent_dir: context.scratch().into(),
            session_manager: Some(session),
            model: Some(pa_agent::types::Model {
                id: policy.model.id.clone(),
                name: policy.model.id.clone(),
                provider: policy.model.provider.clone(),
                api: "helios-owned".into(),
                context_window: policy.model.context_window,
                max_tokens: policy.model.max_tokens,
                max_tokens_explicit: true,
                ..pa_agent::types::Model::unknown()
            }),
            host_provider: Some(policy.provider.host()),
            model_info: Some(policy.model.clone()),
            host_resources: Some(Default::default()),
            custom_system_prompt: Some(policy.system),
            kernel_launcher: Some(Arc::new(MxcKernelLauncher::new(context.clone()))),
            kernel_system_authority: Some(authority.clone()),
            kernel_host_request_authorizer: Some(authority.clone()),
            python_tool_host: Some(Arc::new(PythonBroker {
                shared: policy.shared,
                authority,
                execution_allowed: policy.python_allowed,
                namespace: policy.namespace,
                state: python_state.clone(),
            })),
            tools: host_tools,
            allow_recursion: Some(policy.children.is_some()),
            rlm_depth: policy.children.as_ref().map(|host| host.depth),
            extra_host_handlers: policy.children.as_ref().map(children::Host::handlers),
            daemonless: true,
            prewarm_ipython_kernel: Some(false),
            should_stop_after_turn: Some(Arc::new(move |turn| {
                let stop = counter.main_turns_exhausted();
                let slot = boundary_slot.clone();
                let model = boundary_model.clone();
                let requested = requested.clone();
                let ended = ended.clone();
                Box::pin(async move {
                    if stop {
                        return Ok(true);
                    }
                    if !ended.load(Ordering::SeqCst) && !turn.message.tool_calls().is_empty() {
                        if let Some(engine) = slot.get().and_then(std::sync::Weak::upgrade) {
                            if engine.session.auto_compaction_due(&model).await {
                                requested.store(true, Ordering::SeqCst);
                                return Ok(true);
                            }
                        }
                    }
                    Ok(false)
                })
            })),
            ..Default::default()
        })
        .await
        .map_err(prime_error)?;
        // Namespace inspection may execute user repr/reducers. Review mode grants no probe.
        engine.session.set_kernel_state_probe(None);
        let tools = engine
            .session
            .agent()
            .state()
            .await
            .tools
            .iter()
            .map(|tool| pa_agent::stream::ToolDefinition {
                name: tool.name().into(),
                description: tool.description().into(),
                parameters: tool.parameters().clone(),
            })
            .collect();
        let fixed = serde_json::to_vec(&pa_agent::stream::LlmContext {
            system_prompt: Some(engine.system_prompt.clone()),
            messages: vec![],
            tools,
        })?
        .len() as u64
            + 2048;
        let mut compaction = pa_core::session_engine::compaction::CompactionSettings::default();
        compaction.reserve_tokens = compaction.reserve_tokens.max(fixed);
        compaction.keep_recent_tokens = compaction.keep_recent_tokens.min(
            policy
                .model
                .context_window
                .saturating_sub(policy.model.max_tokens)
                .saturating_sub(compaction.reserve_tokens)
                / 2,
        );
        engine.session.set_compaction_settings(compaction);
        let engine = Arc::new(engine);
        let _ = slot.set(Arc::downgrade(&engine));
        let idle = python_state.attach(engine.kernel_provisioner_weak());
        Ok(Self {
            engine,
            context,
            ended_turn,
            model: policy.model,
            provider: policy.provider,
            compact_requested,
            commands,
            python_state,
            idle: tokio::sync::Mutex::new(Some(idle)),
        })
    }
    pub async fn run(&self, text: &str, images: Vec<pa_agent::types::ImageContent>) -> AppResult<()> {
        use pa_agent::types::{TextContent, UserContent, UserMessage, UserPart};
        let mut parts = vec![UserPart::Text(TextContent { text: text.into(), text_signature: None })];
        parts.extend(images.into_iter().map(UserPart::Image));
        let mut message = UserMessage { content: UserContent::Parts(parts), timestamp: 0 };
        crate::agent::prime::annotate_user_media(&mut message, &self.model.id)?;
        self.run_message(message).await
    }
    pub async fn run_message(&self, message: pa_agent::types::UserMessage) -> AppResult<()> {
        let (text, images) = prime_prompt(&message);
        let workflow = async {
            if self.reached_limit() {
                return Err(AppError::InvalidInput("The shared Prime step budget is exhausted.".into()));
            }
            compact_prime_if_due(&self.engine, &self.model).await?;
            self.engine
                .session
                .prompt_with_images(
                    &text,
                    images,
                    pa_core::session_engine::PromptOptions {
                        host_message: Some(message),
                        expand_prompt_templates: Some(false),
                        ..Default::default()
                    },
                )
                .await
                .map_err(prime_error)?;
            while self.compact_requested.swap(false, Ordering::SeqCst) {
                if self.reached_limit() {
                    break;
                }
                compact_prime_if_due(&self.engine, &self.model).await?;
                self.engine.session.agent().continue_run().await.map_err(prime_error)?;
            }
            Ok(())
        };
        tokio::pin!(workflow);
        tokio::select! {
            biased;
            _=self.context.cancel().cancelled()=>{
                self.engine.session.agent().abort();
                // Prime clears its active-run slot after its executor returns.
                // Keep driving that cleanup instead of dropping the prompt future.
                let _=workflow.await;
                Err(AppError::InvalidInput("Prime run cancelled.".into()))
            }
            result=&mut workflow=>result,
        }
    }
    pub fn reached_limit(&self) -> bool {
        self.provider.main_turns_exhausted()
    }
    pub async fn close(&self) {
        if let Some(idle) = self.idle.lock().await.take() {
            idle.close().await;
        }
        self.engine.session.agent().abort();
        self.context.revoke();
        if let Some(provisioner) = self.engine.kernel_provisioner_weak().upgrade() {
            if let Some(manager) = provisioner.manager() {
                manager.kill();
            }
        }
        self.engine.session.agent().wait_for_idle().await;
        self.engine.dispose_kernel().await;
    }
}
