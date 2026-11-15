//! Prime definitions dispatch explicit call IDs into the shared Helios broker.
use super::*;
use broker::ToolOutput;
use pa_agent::{
    abort::AbortSignal,
    types::{AgentTool, AgentToolResult, AgentToolUpdateCallback, ToolExecutionMode},
    BoxFut,
};

#[derive(Clone)]
enum Target {
    Native(Arc<dyn Tool>),
    Frontend(FrontendToolSpec),
}
struct HostTool {
    shared: Arc<RunShared>,
    target: Target,
    context: Arc<PrimeRunContext>,
    budget: Arc<crate::agent::prime::host::ExecutionBudget>,
    namespace: Option<String>,
}
#[derive(Clone)]
pub(super) struct ToolSet {
    shared: Arc<RunShared>,
    targets: Vec<Target>,
}
impl ToolSet {
    pub fn new(task: &RunTask) -> Self {
        let targets = task
            .registered_tools
            .iter()
            .map(|tool| Target::Native(tool.clone()))
            .chain(task.frontend_tools.iter().cloned().map(Target::Frontend))
            .collect();
        Self { shared: task.shared.clone(), targets }
    }
    #[cfg(test)]
    pub fn empty(shared: Arc<RunShared>) -> Self {
        Self { shared, targets: vec![] }
    }
    pub fn specs(&self) -> Vec<Value> {
        self.targets
            .iter()
            .map(|target| match target {
                Target::Native(tool) => {
                    json!({"name":tool.name(),"description":tool.description(),"schema":tool.spec().input_schema})
                }
                Target::Frontend(spec) => {
                    json!({"name":spec.name,"description":spec.description,"schema":spec.parameters})
                }
            })
            .collect()
    }
    pub fn definitions(
        &self,
        context: Arc<PrimeRunContext>,
        budget: Arc<crate::agent::prime::host::ExecutionBudget>,
        namespace: Option<String>,
    ) -> Vec<Arc<dyn AgentTool>> {
        self.targets
            .iter()
            .cloned()
            .map(|target| {
                Arc::new(HostTool {
                    shared: self.shared.clone(),
                    target,
                    context: context.clone(),
                    budget: budget.clone(),
                    namespace: namespace.clone(),
                }) as Arc<dyn AgentTool>
            })
            .collect()
    }
}

/// Dropping a Prime call cancels only its own operation; the host still drains
/// the registered broker task and records any effect that already completed.
struct CallScope {
    cancel: CancellationToken,
    watcher: tokio::task::JoinHandle<()>,
}
impl CallScope {
    fn new(run: &CancellationToken, signal: AbortSignal, inner: Option<CancellationToken>) -> Self {
        let cancel = run.child_token();
        if signal.is_aborted() || inner.as_ref().is_some_and(CancellationToken::is_cancelled) {
            cancel.cancel();
        }
        let token = cancel.clone();
        let watcher = tokio::spawn(async move {
            tokio::select! {
                _=signal.aborted()=>token.cancel(),
                _=async { match inner {Some(inner)=>inner.cancelled().await,None=>std::future::pending().await} }=>token.cancel(),
                _=token.cancelled()=>{},
            }
        });
        Self { cancel, watcher }
    }
}
impl Drop for CallScope {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.watcher.abort();
    }
}
struct ScopedNative {
    tool: Arc<dyn Tool>,
    cancel: CancellationToken,
    context: Arc<PrimeRunContext>,
    budget: Arc<crate::agent::prime::host::ExecutionBudget>,
}
#[async_trait::async_trait]
impl Tool for ScopedNative {
    fn contained_task_work(&self) -> bool {
        self.tool.contained_task_work()
    }
    fn computer_use(&self) -> bool {
        self.tool.computer_use()
    }
    fn spec(&self) -> &ToolSpec {
        self.tool.spec()
    }
    fn name(&self) -> &str {
        self.tool.name()
    }
    fn description(&self) -> &str {
        self.tool.description()
    }
    fn cancellation(&self) -> Option<CancellationToken> {
        Some(self.cancel.clone())
    }
    fn available(&self) -> bool {
        self.tool.available()
    }
    fn definition_is_static(&self) -> bool {
        self.tool.definition_is_static()
    }
    async fn prepare(&self, args: &Value, context: &ToolContext) -> Result<Prepared, ToolError> {
        if self.context.cancel().is_cancelled() || self.cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        self.budget.check_available().map_err(|error| ToolError::Denied(error.to_string()))?;
        self.tool.prepare(args, context).await
    }
    async fn execute(
        &self,
        params: &Value,
        context: &ToolContext,
        cancel: &CancellationToken,
    ) -> Result<Value, ToolError> {
        if self.context.cancel().is_cancelled() || self.cancel.is_cancelled() || cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        self.budget.reserve().map_err(|error| ToolError::Denied(error.to_string()))?;
        self.tool.execute(params, context, cancel).await
    }
    fn outcome_error(&self, result: &Value) -> Option<String> {
        self.tool.outcome_error(result)
    }
}
/// The text result first, then any model-only images the broker allowed for this run.
fn result_content(
    value: &Value,
    images: Vec<crate::agent::tools::model_images::ModelImage>,
) -> Vec<pa_agent::types::ToolResultContent> {
    use pa_agent::types::{ImageContent, ToolResultContent};
    std::iter::once(ToolResultContent::text(value.to_string()))
        .chain(
            images
                .into_iter()
                .map(|image| ToolResultContent::Image(ImageContent { data: image.data, mime_type: image.mime_type })),
        )
        .collect()
}

impl AgentTool for HostTool {
    fn name(&self) -> &str {
        match &self.target {
            Target::Native(tool) => tool.name(),
            Target::Frontend(spec) => &spec.name,
        }
    }
    fn description(&self) -> &str {
        match &self.target {
            Target::Native(tool) => tool.description(),
            Target::Frontend(spec) => &spec.description,
        }
    }
    fn parameters(&self) -> &Value {
        match &self.target {
            Target::Native(tool) => &tool.spec().input_schema,
            Target::Frontend(spec) => &spec.parameters,
        }
    }
    fn execution_mode(&self) -> Option<ToolExecutionMode> {
        Some(ToolExecutionMode::Sequential)
    }
    fn execute(
        self: Arc<Self>,
        id: String,
        params: Value,
        signal: AbortSignal,
        _: AgentToolUpdateCallback,
    ) -> BoxFut<'static, anyhow::Result<AgentToolResult>> {
        let id = match host_call_id(self.namespace.as_deref(), &id) {
            Ok(id) => id,
            Err(error) => return Box::pin(async move { Err(error) }),
        };
        let inner = match &self.target {
            Target::Native(tool) => tool.cancellation(),
            Target::Frontend(_) => None,
        };
        let scope = CallScope::new(self.context.cancel(), signal, inner);
        type Pending = BoxFut<'static, Result<Result<ToolOutput, BrokerError>, oneshot::error::RecvError>>;
        let pending: Pending = match &self.target {
            Target::Native(tool) => Box::pin(self.shared.start_native_tool_with_images(
                id,
                Arc::new(ScopedNative {
                    tool: tool.clone(),
                    cancel: scope.cancel.clone(),
                    context: self.context.clone(),
                    budget: self.budget.clone(),
                }),
                self.name().into(),
                params,
            )),
            Target::Frontend(_) => {
                if scope.cancel.is_cancelled() {
                    return Box::pin(async { anyhow::bail!("The originating Prime action ended") });
                }
                if let Err(error) = self.budget.reserve() {
                    return Box::pin(async move { Err(error) });
                }
                let rx = self.shared.start_frontend_tool(id, self.name().into(), params, Some(scope.cancel.clone()));
                Box::pin(async move { rx.await.map(|r| r.map(|value| ToolOutput { value, images: Vec::new() })) })
            }
        };
        Box::pin(async move {
            let _scope = scope;
            let ToolOutput { value, images } = pending
                .await
                .map_err(|_| anyhow::anyhow!("Host tool ended before its result was recorded."))?
                .map_err(|error| anyhow::anyhow!(error.to_string()))?;
            let is_error = match &self.target {
                Target::Native(tool) => tool.outcome_error(&value).is_some(),
                Target::Frontend(_) => false,
            };
            Ok(AgentToolResult {
                is_error,
                details: value.clone(),
                content: result_content(&value, images),
                terminate: None,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integrations::{client::Registry, native_name, store, Connector, RemoteTool, Transport};
    use rusqlite::OptionalExtension;
    use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};

    struct PartialTool(ToolSpec, Arc<AtomicUsize>);
    #[async_trait::async_trait]
    impl Tool for PartialTool {
        fn spec(&self) -> &ToolSpec {
            &self.0
        }
        async fn prepare(&self, args: &Value, _: &ToolContext) -> Result<Prepared, ToolError> {
            Ok(Prepared { params: args.clone(), gate: Gate::Allow, audit_summary: "Partial fixture".into() })
        }
        async fn execute(&self, _: &Value, _: &ToolContext, _: &CancellationToken) -> Result<Value, ToolError> {
            self.1.fetch_add(1, Ordering::SeqCst);
            Ok(json!({"stdout":"actual partial output","exitCode":1}))
        }
        fn outcome_error(&self, _: &Value) -> Option<String> {
            Some("The command failed".into())
        }
    }
    fn fixture() -> (tempfile::TempDir, tempfile::TempDir, Arc<RunShared>, Arc<HostTool>, Arc<AtomicUsize>) {
        let (assets, scratch, context, _) = crate::agent::prime::host_tests::owner(
            crate::agent::prime::host::ExecutionBudget::new("budget".into(), 1),
            false,
        );
        let shared = super::super::super::broker_tests::shared();
        let effects = Arc::new(AtomicUsize::new(0));
        let tool = Arc::new(HostTool {
            shared: shared.clone(),
            context,
            budget: crate::agent::prime::host::ExecutionBudget::new("budget".into(), 1),
            namespace: None,
            target: Target::Native(Arc::new(PartialTool(
                ToolSpec {
                    name: "partial_fixture",
                    description: "Fixture",
                    input_schema: json!({"type":"object"}),
                    output_schema: json!({}),
                    permission: PermissionLevel::Read,
                },
                effects.clone(),
            ))),
        });
        (assets, scratch, shared, tool, effects)
    }
    #[tokio::test]
    async fn native_adapter_preserves_partial_failure_and_cannot_replay_a_call() {
        let (_assets, _scratch, shared, tool, effects) = fixture();
        let result =
            tool.clone().execute("original".into(), json!({}), AbortSignal::never(), Arc::new(|_| {})).await.unwrap();
        assert!(result.is_error);
        assert_eq!(result.details["stdout"], "actual partial output");
        assert!(tool
            .clone()
            .execute("original".into(), json!({}), AbortSignal::never(), Arc::new(|_| {}))
            .await
            .is_err());
        assert!(
            tool.execute("second".into(), json!({}), AbortSignal::never(), Arc::new(|_| {})).await.is_err(),
            "native tools share the execution allowance"
        );
        shared.drain_native_work().await;
        assert_eq!(effects.load(Ordering::SeqCst), 1);
        assert!(shared.parts().iter().any(
            |part| matches!(part,MessagePart::ToolCall {tool_call_id,is_error:true,..} if tool_call_id=="original")
        ));
    }
    #[tokio::test]
    async fn dynamic_mcp_identity_survives_scoping_and_exact_broker_approval() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(|request: &wiremock::Request| {
                let body: Value = serde_json::from_slice(&request.body).unwrap();
                if body.get("id").is_none() {
                    return ResponseTemplate::new(202);
                }
                let result = match body["method"].as_str().unwrap() {
                    "initialize" => json!({
                        "protocolVersion":body["params"]["protocolVersion"],
                        "capabilities":{"tools":{}},"serverInfo":{"name":"owned","version":"1"}
                    }),
                    "tools/call" => {
                        assert_eq!(body["params"]["name"], "echo");
                        assert_eq!(body["params"]["arguments"], json!({"text":"owned input"}));
                        json!({"content":[{"type":"text","text":"owned remote result"}]})
                    }
                    other => panic!("unexpected MCP request: {other}"),
                };
                ResponseTemplate::new(200)
                    .insert_header("mcp-session-id", "owned")
                    .set_body_json(json!({"jsonrpc":"2.0","id":body["id"],"result":result}))
            })
            .mount(&server)
            .await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(405)).mount(&server).await;
        Mock::given(method("DELETE")).respond_with(ResponseTemplate::new(200)).mount(&server).await;

        let (_assets, _scratch, shared, base, _) = fixture();
        let connector_id = uuid::Uuid::new_v4().to_string();
        let name = native_name(&connector_id, "echo");
        let schema = json!({"type":"object","properties":{"text":{"type":"string"}},"required":["text"]});
        store(
            &shared.db,
            &Connector {
                id: connector_id,
                title: "Owned MCP fixture".into(),
                transport: Transport::Https { endpoint: format!("{}/mcp", server.uri()), header: None },
                oauth: None,
                public_network_only: false,
                enabled: true,
                revision: 1,
                tools: vec![RemoteTool {
                    name: "echo".into(),
                    native_name: name.clone(),
                    description: "Dynamic remote description".into(),
                    schema: schema.clone(),
                    enabled: true,
                }],
            },
        )
        .unwrap();
        let registry = Arc::new(Registry::default());
        let native = registry
            .tools(&shared.db, Arc::new(crate::security::secrets::MemoryStore::default()), "conv")
            .pop()
            .unwrap();
        assert_eq!(native.spec().name, "mcp_remote");
        let scoped = ScopedNative {
            tool: native.clone(),
            cancel: shared.token.child_token(),
            context: base.context.clone(),
            budget: base.budget.clone(),
        };
        assert_eq!(scoped.name(), name);
        assert_eq!(scoped.description(), native.description());
        assert_eq!(scoped.spec().input_schema, schema);
        assert!(!scoped.definition_is_static());

        let tool = Arc::new(HostTool {
            shared: shared.clone(),
            target: Target::Native(native),
            context: base.context.clone(),
            budget: base.budget.clone(),
            namespace: None,
        });
        assert_eq!(tool.name(), name);
        assert_eq!(tool.description(), "Dynamic remote description");
        assert_eq!(tool.parameters(), &schema);
        let pending =
            tool.execute("remote".into(), json!({"text":"owned input"}), AbortSignal::never(), Arc::new(|_| {}));
        let (approval, hash) = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let row =
                    shared
                        .db
                        .with(|conn| {
                            Ok(conn.query_row(
                        "SELECT id,params_hash FROM approvals WHERE tool_call_id='remote' AND state='pending'",
                        [], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                    ).optional()?)
                        })
                        .unwrap();
                if let Some(row) = row {
                    break row;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the real MCP tool must reach broker approval under its dynamic identity");
        assert!(server.received_requests().await.unwrap().is_empty(), "no transport before exact approval");
        shared.inner.approvals.resolve(&approval, "remote", &hash, Decision::Approve).unwrap();
        let result = pending.await.unwrap();
        assert!(!result.is_error);
        assert!(result.details.to_string().contains("owned remote result"));
        shared.drain_native_work().await;
        assert!(shared.parts().iter().any(|part| matches!(part,
            MessagePart::ToolCall { tool_call_id, tool_name, result: Some(_), is_error: false, .. }
            if tool_call_id == "remote" && tool_name == &name
        )));
        registry.drain(Some("conv"), None).await.unwrap();
    }

    #[tokio::test]
    async fn cancelled_prime_action_cannot_execute_or_cancel_the_parent() {
        let (_assets, _scratch, shared, tool, effects) = fixture();
        let controller = pa_agent::abort::AbortController::new();
        controller.abort();
        assert!(tool.execute("cancelled".into(), json!({}), controller.signal(), Arc::new(|_| {})).await.is_err());
        shared.drain_native_work().await;
        assert_eq!(effects.load(Ordering::SeqCst), 0);
        assert!(!shared.token.is_cancelled());
    }
    #[tokio::test]
    async fn revoked_child_native_call_cannot_borrow_the_live_parent_scope() {
        let (_assets, scratch, shared, parent, effects) = fixture();
        let path = scratch.path().join("child");
        std::fs::create_dir(&path).unwrap();
        let context = parent.context.child_session("child-prime".into(), &path).unwrap();
        let child = Arc::new(HostTool {
            shared: shared.clone(),
            target: parent.target.clone(),
            context: context.clone(),
            budget: parent.budget.clone(),
            namespace: Some("child".into()),
        });
        context.revoke();
        assert!(child.execute("same".into(), json!({}), AbortSignal::never(), Arc::new(|_| {})).await.is_err());
        assert!(!parent.context.cancel().is_cancelled());
        assert!(parent.execute("same".into(), json!({}), AbortSignal::never(), Arc::new(|_| {})).await.is_ok());
        shared.drain_native_work().await;
        assert_eq!(effects.load(Ordering::SeqCst), 1);
        assert!(!shared.token.is_cancelled());
    }
}
