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
