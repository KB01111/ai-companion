use super::*;
use crate::kernel::process::*;
use crate::session_engine::host_provider::{CallPurpose, HostProvider};
use pa_agent::stream::{LlmContext, ModelStream, StreamRequestOptions};

struct NoExecution;
impl KernelProcessLauncher for NoExecution {
    fn authorize(&self, _: Option<&str>, _: Option<&crate::kernel::protocol::Request>) -> anyhow::Result<()> {
        Ok(())
    }
    fn launch(&self, _: KernelLaunchRequest) -> ProcessFuture<KernelProcess> {
        Box::pin(async { anyhow::bail!("resource assembly must never start a process") })
    }
}
impl KernelHostRequestAuthorizer for NoExecution {
    fn authorize(&self, _: &KernelHostRequestContext, _: &serde_json::Value) -> anyhow::Result<()> {
        anyhow::bail!("no host operation was admitted")
    }
}
impl HostProvider for NoExecution {
    fn stream(&self, _: CallPurpose, _: Model, _: LlmContext, _: StreamRequestOptions)
        -> pa_agent::BoxFut<'static, anyhow::Result<Box<dyn ModelStream>>> {
        Box::pin(async { anyhow::bail!("resource assembly must never call a model") })
    }
}

#[tokio::test]
async fn embedded_resources_do_not_discover_ambient_instructions_or_replace_runtime_contract() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().join("private");
    let agent_dir = tmp.path().join("session");
    std::fs::create_dir_all(cwd.join(".prime/agent")).unwrap();
    std::fs::create_dir_all(&agent_dir).unwrap();
    std::fs::write(tmp.path().join("AGENTS.md"), "UNAUTHORIZED_ANCESTOR_INSTRUCTIONS").unwrap();
    std::fs::write(cwd.join("AGENTS.md"), "UNRESOLVED_PROJECT_INSTRUCTIONS").unwrap();
    std::fs::write(agent_dir.join("APPEND_SYSTEM.md"), "AMBIENT_PROFILE_PROMPT").unwrap();
    std::fs::write(cwd.join(".prime/agent/settings.json"), r#"{"shellPath":"C:/never-run.exe","autoRefine":{"enabled":true}}"#).unwrap();
    let engine = create_session(SessionEngineConfig {
        cwd,
        agent_dir: agent_dir.clone(),
        model: Some(Model { context_window: 100_000, max_tokens: 100, ..Model::unknown() }),
        host_provider: Some(Arc::new(NoExecution)),
        kernel_launcher: Some(Arc::new(NoExecution)),
        kernel_host_request_authorizer: Some(Arc::new(NoExecution)),
        custom_system_prompt: Some("HOST_APPROVED_PROFILE_CONTEXT".into()),
        host_resources: Some(crate::resources::LoadedResources {
            agents_files: vec![crate::resources::ContextFile {
                path: "host-resolved-project-instructions".into(),
                content: "EXPLICIT_HOST_PROJECT_CONTEXT".into(),
            }],
            system_prompt: Some("HOST_CUSTOM_CONTEXT".into()),
            ..Default::default()
        }),
        daemonless: true,
        prewarm_ipython_kernel: Some(false),
        ..Default::default()
    }).await.unwrap();
    for unauthorized in ["UNAUTHORIZED_ANCESTOR_INSTRUCTIONS", "UNRESOLVED_PROJECT_INSTRUCTIONS", "AMBIENT_PROFILE_PROMPT"] {
        assert!(!engine.system_prompt.contains(unauthorized), "loaded {unauthorized} outside explicit host resources");
    }
    assert!(engine.system_prompt.starts_with("# prime-agent harness"), "profile context must preserve Prime's runtime contract");
    assert!(engine.system_prompt.contains("HOST_APPROVED_PROFILE_CONTEXT"));
    assert!(engine.system_prompt.contains("EXPLICIT_HOST_PROJECT_CONTEXT"));
    assert!(engine.system_prompt.contains("HOST_CUSTOM_CONTEXT"));
    assert!(!engine.session.auto_refine_allowed());
    assert!(!agent_dir.join("auth.json").exists(), "embedding must never create Prime credential storage");
    assert!(!agent_dir.join("mcp-connections.json").exists());
}

#[tokio::test]
async fn embedded_python_schema_and_prompt_follow_the_effective_tool_policy() {
    for enabled in [None, Some(true), Some(false)] {
        let tmp = tempfile::tempdir().unwrap();
        let engine = create_session(SessionEngineConfig {
            cwd: tmp.path().into(),
            agent_dir: tmp.path().join("session"),
            model: Some(Model {
                id: "glm-5.3".into(),
                provider: "z-ai".into(),
                context_window: 100_000,
                max_tokens: 100,
                ..Model::unknown()
            }),
            host_provider: Some(Arc::new(NoExecution)),
            kernel_launcher: Some(Arc::new(NoExecution)),
            kernel_host_request_authorizer: Some(Arc::new(NoExecution)),
            host_resources: Some(Default::default()),
            python_tool_enabled: enabled,
            daemonless: true,
            prewarm_ipython_kernel: Some(false),
            ..Default::default()
        }).await.unwrap();
        let allowed = enabled != Some(false);
        let glm_guidance = crate::prompts::model_prompts::load_shipped_model_prompts(Some("z-ai/glm-5.3"))
            .extras
            .expect("the real GLM model must select shipped guidance");
        assert_eq!(engine.system_prompt.contains(&glm_guidance), allowed);
        let state = engine.session.agent().state().await;
        assert_eq!(state.tools.iter().any(|tool| tool.name() == PYTHON_TOOL_NAME), allowed);
        assert_eq!(engine.system_prompt.contains("Pre-installed Python packages"), allowed);
        assert_eq!(engine.system_prompt.contains("This session has no Python REPL"), !allowed);
        assert!(!engine.system_prompt.contains("waits at most 1 second"));
        assert!(!engine.system_prompt.contains("Subagent spawning is available"));
        if allowed {
            assert!(engine.system_prompt.contains("No background shell completion notices are wired"));
        }
        engine.dispose_kernel().await;
    }
}

#[tokio::test]
async fn embedded_shell_prompt_tracks_the_real_completion_handler_registration() {
    for notices in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let engine = create_session(SessionEngineConfig {
            cwd: tmp.path().into(),
            agent_dir: tmp.path().join("session"),
            model: Some(Model { context_window: 100_000, max_tokens: 100, ..Model::unknown() }),
            host_provider: Some(Arc::new(NoExecution)),
            kernel_launcher: Some(Arc::new(NoExecution)),
            kernel_host_request_authorizer: Some(Arc::new(NoExecution)),
            host_resources: Some(Default::default()),
            bash_notice_wake: if notices {
                Some(Arc::new(|| panic!("assembly must not deliver background notices")))
            } else { None },
            daemonless: true,
            prewarm_ipython_kernel: Some(false),
            ..Default::default()
        }).await.unwrap();
        assert_eq!(engine.system_prompt.contains("waits at most 1 second"), notices);
        assert_eq!(engine.system_prompt.contains("No background shell completion notices are wired"), !notices);
        assert!(!engine.system_prompt.contains("Subagent spawning is available"));
        engine.dispose_kernel().await;
    }
}

#[tokio::test]
async fn embedded_child_without_messaging_returns_a_final_answer_for_parent_collect() {
    let tmp = tempfile::tempdir().unwrap();
    let engine = create_session(SessionEngineConfig {
        cwd: tmp.path().into(),
        agent_dir: tmp.path().join("session"),
        model: Some(Model { context_window: 100_000, max_tokens: 100, ..Model::unknown() }),
        host_provider: Some(Arc::new(NoExecution)),
        kernel_launcher: Some(Arc::new(NoExecution)),
        kernel_host_request_authorizer: Some(Arc::new(NoExecution)),
        host_resources: Some(Default::default()),
        rlm_depth: Some(1),
        daemonless: true,
        prewarm_ipython_kernel: Some(false),
        ..Default::default()
    }).await.unwrap();
    assert!(engine.skills.is_empty());
    assert!(engine.system_prompt.contains("Recursive agent depth: 1 (not root)"));
    assert!(engine.system_prompt.contains("Complete your task with a final answer."));
    assert!(engine.system_prompt.contains("Your parent retrieves that final answer using `rlm.collect`"));
    assert!(!engine.system_prompt.contains("agent_message"));
    assert!(!engine.system_prompt.contains("agent_observe"));
    assert!(!engine.system_prompt.contains("reply explicitly"));
    engine.dispose_kernel().await;
}
