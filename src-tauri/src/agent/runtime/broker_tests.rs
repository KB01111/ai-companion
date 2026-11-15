use super::broker::ToolOutput;
use super::*;
use crate::agent::tools::{PermissionLevel, ToolSpec};

struct EchoTool(ToolSpec, Arc<AtomicUsize>);

struct PartialFailureTool(ToolSpec);
#[async_trait::async_trait]
impl Tool for PartialFailureTool {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }
    async fn prepare(&self, args: &Value, _: &ToolContext) -> Result<Prepared, ToolError> {
        Ok(Prepared { params: args.clone(), gate: Gate::Allow, audit_summary: "Partial result fixture".into() })
    }
    async fn execute(&self, _: &Value, _: &ToolContext, _: &CancellationToken) -> Result<Value, ToolError> {
        Ok(json!({"stdout":"printed before failure","stderr":"test assertion failed","exitCode":1}))
    }
    fn outcome_error(&self, _: &Value) -> Option<String> {
        Some("test assertion failed".into())
    }
}

#[tokio::test]
async fn structured_tool_failure_keeps_actual_output_and_records_failed_audit() {
    let shared = shared();
    let tool = Arc::new(PartialFailureTool(ToolSpec {
        name: "partial_fixture",
        description: "Fixture",
        input_schema: json!({}),
        output_schema: json!({}),
        permission: PermissionLevel::Read,
    }));
    let result =
        shared.start_native_tool("partial".into(), tool, "partial_fixture".into(), json!({})).await.unwrap().unwrap();
    assert_eq!(result["stdout"], "printed before failure");
    assert!(
        shared.parts().iter().any(|part| matches!(part,
        MessagePart::ToolCall { tool_call_id, result: Some(value), is_error: true, .. }
        if tool_call_id == "partial" && value == &result)),
        "partial execution output must be retained as a failed outcome"
    );
    shared
        .db
        .with(|c| {
            let status: String =
                c.query_row("SELECT status FROM tool_executions WHERE tool_call_id='partial'", [], |row| row.get(0))?;
            assert_eq!(status, "failed");
            Ok(())
        })
        .unwrap();
}
#[async_trait::async_trait]
impl Tool for EchoTool {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }
    async fn prepare(&self, args: &Value, _: &ToolContext) -> Result<Prepared, ToolError> {
        Ok(Prepared { params: args.clone(), gate: Gate::Allow, audit_summary: "Echo fixture".into() })
    }
    async fn execute(&self, args: &Value, _: &ToolContext, _: &CancellationToken) -> Result<Value, ToolError> {
        self.1.fetch_add(1, Ordering::SeqCst);
        Ok(args.clone())
    }
}

pub(super) fn shared() -> Arc<RunShared> {
    shared_with(RuntimeConfig::default(), "test")
}

fn shared_with(config: RuntimeConfig, model_name: &str) -> Arc<RunShared> {
    let db = Db::open_in_memory().unwrap();
    db.with(|c| {
        conversations::create(c, "conv", None, None, None)?;
        audit::run_started(c, "run", "conv", "answer", "openai", "test")?;
        c.execute(
            "INSERT INTO messages(id, conversation_id, role, created_at) VALUES ('user', 'conv', 'user', 0)",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let runtime = AgentRuntime::new(
        db.clone(),
        Arc::new(crate::security::secrets::MemoryStore::default()),
        Arc::new(ToolRegistry::builtin()),
        None,
        RuntimeConfig::default(),
    );
    Arc::new(RunShared {
        db,
        inner: runtime.inner.clone(),
        config,
        sink: Arc::new(super::super::events::VecSink::default()),
        run_id: "run".into(),
        conversation_id: "conv".into(),
        assistant_id: "answer".into(),
        user_id: "user".into(),
        provider: "openai".into(),
        model_name: model_name.into(),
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
    })
}

/// Returns a result carrying one model-only screenshot, like a computer-use driver.
struct ScreenshotTool(ToolSpec, bool);
#[async_trait::async_trait]
impl Tool for ScreenshotTool {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }
    fn computer_use(&self) -> bool {
        self.1
    }
    async fn prepare(&self, args: &Value, _: &ToolContext) -> Result<Prepared, ToolError> {
        Ok(Prepared { params: args.clone(), gate: Gate::Allow, audit_summary: "Screenshot fixture".into() })
    }
    async fn execute(&self, _: &Value, _: &ToolContext, _: &CancellationToken) -> Result<Value, ToolError> {
        use base64::Engine;
        let image = image::RgbImage::from_pixel(8, 8, image::Rgb([1, 2, 3]));
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
        Ok(
            json!({"window":"Notepad", crate::agent::tools::model_images::MODEL_IMAGES_KEY:[{"mimeType":"image/png","data":data}]}),
        )
    }
}

fn screenshot_tool(computer_use: bool) -> Arc<ScreenshotTool> {
    Arc::new(ScreenshotTool(
        ToolSpec {
            name: "screenshot_fixture",
            description: "Fixture",
            input_schema: json!({}),
            output_schema: json!({}),
            permission: PermissionLevel::Read,
        },
        computer_use,
    ))
}

async fn screenshot_run(config: RuntimeConfig, model: &str, computer_use: bool) -> (Arc<RunShared>, ToolOutput) {
    let shared = shared_with(config, model);
    let tool = screenshot_tool(computer_use);
    let output = shared
        .start_native_tool_with_images("shot".into(), tool, "screenshot_fixture".into(), json!({}))
        .await
        .unwrap()
        .unwrap();
    (shared, output)
}

#[tokio::test]
async fn screenshots_reach_only_an_opted_in_vision_model_and_never_storage() {
    let allowed = RuntimeConfig { model_images: true, ..RuntimeConfig::default() };
    let (shared, output) = screenshot_run(allowed.clone(), "gpt-4.1", true).await;
    assert_eq!(output.images.len(), 1);
    assert_eq!(output.images[0].mime_type, "image/jpeg");
    assert_eq!(output.value, json!({"window":"Notepad","screenshots":1}));
    let stored = shared.parts();
    assert!(stored.iter().any(|part| matches!(part,
        MessagePart::ToolCall { tool_call_id, result: Some(value), .. } if tool_call_id == "shot" && value == &output.value)));
    assert!(!serde_json::to_string(&stored).unwrap().contains("modelImages"));

    // Opted out, a model without vision, or a tool that is not a computer-use tool: text only.
    for (config, model, computer_use) in
        [(RuntimeConfig::default(), "gpt-4.1", true), (allowed.clone(), "o3-mini", true), (allowed, "gpt-4.1", false)]
    {
        let (_, output) = screenshot_run(config, model, computer_use).await;
        assert!(output.images.is_empty());
        assert_eq!(output.value, json!({"window":"Notepad","screenshots":1}));
    }
}

fn echo() -> Arc<EchoTool> {
    Arc::new(EchoTool(
        ToolSpec {
            name: "generate_image",
            description: "Fixture",
            input_schema: json!({}),
            output_schema: json!({}),
            permission: PermissionLevel::Read,
        },
        Arc::new(AtomicUsize::new(0)),
    ))
}

struct ReviewedFixture {
    spec: ToolSpec,
    contained: bool,
    effects: Arc<AtomicUsize>,
}
#[async_trait::async_trait]
impl Tool for ReviewedFixture {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    fn contained_task_work(&self) -> bool {
        self.contained
    }
    async fn prepare(&self, params: &Value, _: &ToolContext) -> Result<Prepared, ToolError> {
        Ok(Prepared {
            params: params.clone(),
            audit_summary: "Reviewed fixture".into(),
            gate: Gate::RequireApproval(crate::agent::tools::ApprovalPreview {
                action: "Change fixture".into(),
                target: "Private folder".into(),
                params: vec![],
                effect: "Fixture change".into(),
                diff: None,
            }),
        })
    }
    async fn execute(&self, params: &Value, _: &ToolContext, cancel: &CancellationToken) -> Result<Value, ToolError> {
        if cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        self.effects.fetch_add(1, Ordering::SeqCst);
        Ok(params.clone())
    }
}
fn reviewed(contained: bool) -> Arc<ReviewedFixture> {
    Arc::new(ReviewedFixture {
        spec: ToolSpec {
            name: "reviewed_fixture",
            description: "Fixture",
            input_schema: json!({}),
            output_schema: json!({}),
            permission: PermissionLevel::Write,
        },
        contained,
        effects: Arc::new(AtomicUsize::new(0)),
    })
}
async fn pending(shared: &RunShared, call: &str) -> (String, String) {
    let until = Instant::now() + Duration::from_secs(3);
    loop {
        let row = shared
            .db
            .with(|conn| {
                use rusqlite::OptionalExtension;
                Ok(conn
                    .query_row(
                        "SELECT id,params_hash FROM approvals WHERE tool_call_id=?1 AND state='pending'",
                        [call],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?)
            })
            .unwrap();
        if let Some(row) = row {
            return row;
        }
        assert!(Instant::now() < until, "approval was not requested for {call}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
fn policy_shared(mode: crate::storage::agent_profiles::ApprovalMode) -> Arc<RunShared> {
    let mut shared = shared();
    Arc::get_mut(&mut shared).unwrap().approval_policy = approval_policy::RunApprovalPolicy::contained(
        mode,
        json!({"runId":"run","profileId":"coding","revision":1,"privateCheckout":"fixture","maximumActions":8}),
    );
    shared
}

#[tokio::test]
async fn review_each_action_keeps_exact_hashes_and_rejects_replayed_approval() {
    let shared = policy_shared(crate::storage::agent_profiles::ApprovalMode::ReviewEachAction);
    let tool = reviewed(true);
    for call in ["first", "second"] {
        let params = json!({"action":call});
        let result = shared.start_native_tool(call.into(), tool.clone(), tool.name().into(), params.clone());
        let (id, hash) = pending(&shared, call).await;
        assert_eq!(hash, crate::agent::tools::hash_params(&params));
        shared.inner.approvals.resolve(&id, call, &hash, Decision::Approve).unwrap();
        result.await.unwrap().unwrap();
        assert!(shared.inner.approvals.resolve(&id, call, &hash, Decision::Approve).is_err());
    }
    assert_eq!(tool.effects.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn one_task_grant_covers_concurrent_contained_calls_but_not_external_actions_or_the_next_task() {
    use crate::storage::agent_profiles::ApprovalMode;
    let shared = policy_shared(ApprovalMode::TaskApproval);
    let tool = reviewed(true);
    let first = shared.start_native_tool("first".into(), tool.clone(), tool.name().into(), json!({"a":1}));
    let (id, hash) = pending(&shared, "first").await;
    let second = shared.start_native_tool("second".into(), tool.clone(), tool.name().into(), json!({"a":2}));
    assert_ne!(
        hash,
        crate::agent::tools::hash_params(&json!({"a":1})),
        "the reviewed hash includes the immutable task scope"
    );
    shared.inner.approvals.resolve(&id, "first", &hash, Decision::Approve).unwrap();
    first.await.unwrap().unwrap();
    second.await.unwrap().unwrap();
    assert_eq!(
        shared
            .db
            .with(|conn| Ok(conn.query_row("SELECT count(*) FROM approvals", [], |row| row.get::<_, i64>(0))?))
            .unwrap(),
        1
    );
    let external = reviewed(false);
    let action = shared.start_native_tool("external".into(), external.clone(), external.name().into(), json!({}));
    let (id, hash) = pending(&shared, "external").await;
    shared.inner.approvals.resolve(&id, "external", &hash, Decision::Reject).unwrap();
    assert!(action.await.unwrap().is_err());
    assert_eq!(external.effects.load(Ordering::SeqCst), 0);
    shared.token.cancel();
    assert!(shared
        .start_native_tool("revoked".into(), tool.clone(), tool.name().into(), json!({}))
        .await
        .unwrap()
        .is_err());
    let next = policy_shared(ApprovalMode::TaskApproval);
    assert!(!*next.approval_policy.task.lock().await, "a fresh task has no previous grant");
}

#[tokio::test]
async fn full_accept_audits_contained_calls_and_keeps_unknown_effects_on_exact_review() {
    let shared = policy_shared(crate::storage::agent_profiles::ApprovalMode::FullAccept);
    let tool = reviewed(true);
    shared.start_native_tool("contained".into(), tool.clone(), tool.name().into(), json!({})).await.unwrap().unwrap();
    shared
        .db
        .with(|conn| {
            assert_eq!(conn.query_row("SELECT count(*) FROM approvals", [], |row| row.get::<_, i64>(0))?, 0);
            assert_eq!(
                conn.query_row("SELECT count(*) FROM audit_log WHERE kind='approval.acceptedByPolicy'", [], |row| row
                    .get::<_, i64>(0))?,
                1
            );
            Ok(())
        })
        .unwrap();
    let tool = reviewed(false);
    let result = shared.start_native_tool("external".into(), tool.clone(), tool.name().into(), json!({}));
    let (id, hash) = pending(&shared, "external").await;
    shared.inner.approvals.resolve(&id, "external", &hash, Decision::Reject).unwrap();
    assert!(result.await.unwrap().is_err());
    assert_eq!(tool.effects.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_duplicate_call_is_refused_before_execution_even_while_the_first_waits() {
    let shared = shared();
    let ordered = shared.image_work.lock().await;
    let tool = echo();
    let effects = tool.1.clone();
    let original = shared.start_native_tool("once".into(), tool.clone(), "generate_image".into(), json!({}));
    let duplicate = shared.start_native_tool("once".into(), tool, "generate_image".into(), json!({}));
    assert!(duplicate.await.unwrap().is_err());
    drop(ordered);
    original.await.unwrap().unwrap();
    shared.drain_native_work().await;
    assert_eq!(effects.load(Ordering::SeqCst), 1, "a replay must never perform the effect twice");
    assert_eq!(shared.state.lock().unwrap().claimed_calls.len(), 1);
    let executions = shared
        .db
        .with(|c| Ok(c.query_row("SELECT count(*) FROM tool_executions", [], |r| r.get::<_, i64>(0))?))
        .unwrap();
    assert_eq!(executions, 1, "one approved identity must have only one actual execution");
}

#[tokio::test]
async fn claimed_tool_parameters_cannot_be_relabelled_while_action_waits() {
    let shared = shared();
    let ordered = shared.image_work.lock().await;
    let original = shared.start_native_tool("bound".into(), echo(), "generate_image".into(), json!({"value": 1}));
    shared.ensure_proposed("bound", "generate_image", &json!({"value": 2}));
    drop(ordered);
    original.await.unwrap().unwrap();
    shared.drain_native_work().await;
    assert!(
        shared.parts().iter().any(|part| matches!(part,
            MessagePart::ToolCall { tool_call_id, args, result: Some(value), .. }
            if tool_call_id == "bound" && args == &json!({"value": 1}) && value == args
        )),
        "the proposed parameters must remain bound to the actual execution"
    );
}

#[test]
fn served_effect_metadata_cannot_be_relabelled_replayed_or_borrowed_from_a_later_attempt() {
    let old = RigCallMap::default();
    let later = RigCallMap::default();
    let effect = EffectId::from_raw(1);
    old.record(effect, "old_call", "read", r#"{"b":2,"a":1}"#).unwrap();
    later.record(effect, "new_call", "read", r#"{"a":1,"b":2}"#).unwrap();
    assert_eq!(old.take(effect, "read", &json!({"a":1,"b":2})).unwrap(), "old_call");
    assert!(old.take(effect, "read", &json!({"a":1,"b":2})).is_err());
    assert_eq!(later.take(effect, "read", &json!({"a":1,"b":2})).unwrap(), "new_call");
    old.record(effect, "tampered", "read", r#"{"a":1}"#).unwrap();
    assert!(old.take(effect, "write", &json!({"a":1})).is_err());
    assert!(old.call_id_for_context(&rig_agent::tool::ToolContext::new(), "read", &json!({})).is_err());
}

#[tokio::test]
async fn tool_call_identity_is_captured_before_ordered_action_wait() {
    let shared = shared();
    let ordered = shared.image_work.lock().await;
    let result =
        shared.start_native_tool("call_original".into(), echo(), "generate_image".into(), json!({ "value": 1 }));
    tokio::task::yield_now().await;
    shared.ensure_proposed("call_later", "generate_image", &json!({ "value": 2 }));
    drop(ordered);
    result.await.unwrap().unwrap();
    shared.drain_native_work().await;
    let parts = shared.parts();
    assert!(
        parts.iter().any(|part| matches!(part, MessagePart::ToolCall { tool_call_id, result: Some(_), .. }
        if tool_call_id == "call_original")),
        "the original call must own its actual result: {parts:?}"
    );
}
