//! Managed commands use explicit broker actions and a fresh, disposable MXC interpreter.
//! No model-mutated parent namespace, ambient executable, environment or process is reused.
use super::*;
use base64::Engine;
use pa_core::{
    autonomous::GitWorktreeSnapshot,
    host_commands::{HostCommandOutput, HostCommandRequest, HostCommandRunner, ManagedCommand},
    kernel::{
        manager::ReplKernelManager,
        shared::{ExecuteOptions, ExecuteStatus, KernelManagerOptions},
        AbortSignal,
    },
};
use std::path::Path;

const MAX_COMMAND_BYTES: usize = 32 * 1024;
const WRAPPER: &str = include_str!("contained_commands.py");

#[derive(Clone)]
pub(super) struct ContainedCommandRunner {
    shared: Arc<RunShared>,
    context: Arc<PrimeRunContext>,
    budget: Arc<crate::agent::prime::host::ExecutionBudget>,
    commands_allowed: bool,
    state_execution_allowed: bool,
    namespace: Option<String>,
}
impl ContainedCommandRunner {
    pub(super) fn new(
        shared: Arc<RunShared>,
        context: Arc<PrimeRunContext>,
        budget: Arc<crate::agent::prime::host::ExecutionBudget>,
        commands_allowed: bool,
        state_execution_allowed: bool,
        namespace: Option<String>,
    ) -> Arc<Self> {
        Arc::new(Self { shared, context, budget, commands_allowed, state_execution_allowed, namespace })
    }
    pub(super) fn host(self: &Arc<Self>) -> Arc<dyn HostCommandRunner> {
        self.clone()
    }
}
impl HostCommandRunner for ContainedCommandRunner {
    fn run(&self, request: HostCommandRequest) -> pa_core::kernel::process::ProcessFuture<HostCommandOutput> {
        let owner = self.clone();
        let scope = broker::ActionCancellation::new(owner.context.cancel(), None);
        let id = host_call_id(owner.namespace.as_deref(), &format!("command:{}", uuid::Uuid::new_v4()));
        let id = match id {
            Ok(id) => id,
            Err(error) => return Box::pin(async move { Err(error) }),
        };
        let params = match serde_json::to_value(&request) {
            Ok(params) => params,
            Err(error) => return Box::pin(async move { Err(error.into()) }),
        };
        let result = Arc::new(Mutex::new(None));
        let read_only = matches!(&request.command,ManagedCommand::Git {args} if read_only_git(args));
        let tool = Arc::new(CommandCall {
            spec: ToolSpec {
                name: "prime_contained_command",
                description: "Run an explicitly admitted managed command in a fresh private container.",
                input_schema: json!({"type":"object"}),
                output_schema: json!({"type":"object"}),
                permission: if read_only { PermissionLevel::Read } else { PermissionLevel::Write },
            },
            owner: owner.clone(),
            id: id.clone(),
            request,
            original: params.clone(),
            cancel: scope.token.clone(),
            result: result.clone(),
        });
        owner.shared.ensure_proposed(&id, "prime_contained_command", &params);
        let pending = owner.shared.start_native_tool(id, tool, "prime_contained_command".into(), params);
        Box::pin(async move {
            let _scope = scope;
            pending
                .await
                .map_err(|_| anyhow::anyhow!("Contained command broker stopped before audit"))?
                .map_err(|error| anyhow::anyhow!(error.to_string()))?;
            let actual = result
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
                .ok_or_else(|| anyhow::anyhow!("Contained command produced no authoritative result"));
            actual
        })
    }
    fn capture_snapshot(&self, cwd: &Path) -> pa_core::kernel::process::ProcessFuture<Option<GitWorktreeSnapshot>> {
        // Kernel snapshots/reducers and state inspection remain separately disabled.
        // Do not infer that grant from permission to execute one reviewed command.
        let granted = self.state_execution_allowed;
        let owner = self.clone();
        let cwd = cwd.to_path_buf();
        Box::pin(async move {
            if !granted {
                return Ok(None);
            }
            let output =
                owner.run(HostCommandRequest { command: ManagedCommand::GitSnapshot, cwd, timeout_ms: 10_000 }).await?;
            anyhow::ensure!(
                output.status == Some(0) && !output.timed_out && !output.output_truncated && output.error.is_none(),
                "Contained Git snapshot failed"
            );
            let value: Value = serde_json::from_slice(&output.stdout)?;
            let field = |key| {
                value
                    .get(key)
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| anyhow::anyhow!("Invalid contained Git snapshot"))
            };
            Ok(Some(GitWorktreeSnapshot {
                status: field("status")?,
                diff: field("diff")?,
                untracked_hash: field("untrackedHash")?,
            }))
        })
    }
}

struct CommandCall {
    spec: ToolSpec,
    owner: ContainedCommandRunner,
    id: String,
    request: HostCommandRequest,
    original: Value,
    cancel: CancellationToken,
    result: Arc<Mutex<Option<HostCommandOutput>>>,
}
#[async_trait::async_trait]
impl Tool for CommandCall {
    fn contained_task_work(&self) -> bool {
        true
    }
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    fn cancellation(&self) -> Option<CancellationToken> {
        Some(self.cancel.clone())
    }
    async fn prepare(&self, params: &Value, _context: &ToolContext) -> Result<Prepared, ToolError> {
        if self.cancel.is_cancelled() || self.owner.context.cancel().is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        if !self.owner.commands_allowed {
            return Err(ToolError::Denied("Commands are outside this run's tool grants".into()));
        }
        self.owner.budget.check_available().map_err(|error| ToolError::Denied(error.to_string()))?;
        if params != &self.original {
            return Err(ToolError::Denied("Command parameters differ from their original host action".into()));
        }
        validate_request(&self.request, &self.owner.context)?;
        if matches!(self.request.command, ManagedCommand::GitSnapshot) && !self.owner.state_execution_allowed {
            return Err(ToolError::Denied("Git snapshots require a separate state-inspection grant".into()));
        }
        let read_only = matches!(&self.request.command,ManagedCommand::Git {args} if read_only_git(args));
        Ok(Prepared {
            params: params.clone(),
            audit_summary: format!(
                "Contained managed command; parameters {}",
                crate::agent::tools::hash_params(params)
            ),
            gate: if read_only {
                Gate::Allow
            } else {
                Gate::RequireApproval(ApprovalPreview {
                    action: "Run a managed command in the private working folder".into(),
                    target: self.request.cwd.to_string_lossy().into_owned(),
                    params: vec![
                        PreviewField {
                            label: "Exact operation".into(),
                            value: serde_json::to_string(&self.request.command).unwrap_or_default(),
                        },
                        PreviewField {
                            label: "Time limit".into(),
                            value: format!("{} milliseconds", self.request.timeout_ms),
                        },
                    ],
                    effect: "May read and change private session files and start contained child commands.".into(),
                    diff: None,
                })
            },
        })
    }
    async fn execute(
        &self,
        params: &Value,
        _context: &ToolContext,
        cancel: &CancellationToken,
    ) -> Result<Value, ToolError> {
        self.prepare(params, &ToolContext { workspace: None }).await?;
        if cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        let output = run_fresh(self, cancel).await.map_err(|error| ToolError::Failed(error.to_string()))?;
        let value = json!({"stdout":String::from_utf8_lossy(&output.stdout),"stderr":String::from_utf8_lossy(&output.stderr),"exitCode":output.status,"timedOut":output.timed_out,"outputTruncated":output.output_truncated,"error":output.error});
        *self.result.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(output);
        Ok(value)
    }
    fn outcome_error(&self, result: &Value) -> Option<String> {
        (result["exitCode"].as_i64() != Some(0)
            || result["timedOut"] == true
            || result["outputTruncated"] == true
            || !result["error"].is_null())
        .then(|| "Contained command failed. Its actual output and exit status were recorded.".into())
    }
}

fn read_only_git(args: &[String]) -> bool {
    let args = if args.first().is_some_and(|arg| arg == "--no-optional-locks") { &args[1..] } else { args };
    let exact = [
        vec!["--version"],
        vec!["rev-parse", "--show-toplevel"],
        vec!["rev-parse", "HEAD"],
        vec!["branch", "--show-current"],
        vec!["ls-files", "-t", "-z"],
    ];
    exact.iter().any(|expected| args.iter().map(String::as_str).eq(expected.iter().copied()))
        || (args.len() == 4
            && args[0] == "ls-tree"
            && args[1] == "-r"
            && args[2] == "-z"
            && matches!(args[3].len(), 40 | 64)
            && args[3].bytes().all(|byte| byte.is_ascii_hexdigit()))
}
fn validate_request(request: &HostCommandRequest, context: &PrimeRunContext) -> Result<(), ToolError> {
    if !(1..=60_000).contains(&request.timeout_ms) {
        return Err(ToolError::InvalidArgs("Command time limit must be 1–60000 milliseconds".into()));
    }
    let bytes = serde_json::to_vec(request).map_err(|error| ToolError::InvalidArgs(error.to_string()))?;
    if bytes.len() > MAX_COMMAND_BYTES {
        return Err(ToolError::InvalidArgs("Contained command exceeds its byte limit".into()));
    }
    let values = match &request.command {
        ManagedCommand::PowerShell { command } => vec![command],
        ManagedCommand::Git { args } => {
            if !read_only_git(args) {
                return Err(ToolError::Denied(
                    "Git metadata arguments are outside the exact read-only allowlist".into(),
                ));
            }
            args.iter().collect()
        }
        ManagedCommand::Probe { args, .. } => args.iter().collect(),
        ManagedCommand::GitSnapshot => Vec::new(),
    };
    if values.len() > 256 || values.iter().any(|value| value.contains('\0')) {
        return Err(ToolError::InvalidArgs("Invalid contained command arguments".into()));
    }
    let cwd = dunce::canonicalize(&request.cwd).map_err(|error| ToolError::Denied(error.to_string()))?;
    if cwd != context.cwd() || request.cwd.as_path() != context.cwd() {
        return Err(ToolError::Denied("Command cwd differs from the immutable private working folder".into()));
    }
    Ok(())
}

async fn run_fresh(call: &CommandCall, cancel: &CancellationToken) -> anyhow::Result<HostCommandOutput> {
    let path = call.owner.context.scratch().join(format!("command-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&path)?;
    let child = call.owner.context.child_session(format!("command-{}", uuid::Uuid::new_v4()), &path)?;
    let outcome: anyhow::Result<HostCommandOutput> = async {
        let authority = HostAuthority::new(child.clone(), call.owner.budget.clone(), HashSet::new(), "", false)?;
        let payload = base64::engine::general_purpose::STANDARD
            .encode(serde_json::to_vec(&json!({"request":call.request,"scratch":path}))?);
        let code = format!("{WRAPPER}\n_helios_contained_command(json.loads(base64.b64decode({payload:?})))\n");
        let receipt = authority.after_broker_approval(&call.id, &code, call.cancel.clone())?;
        let kernel = ReplKernelManager::new(KernelManagerOptions {
            launcher: Some(Arc::new(MxcKernelLauncher::new(child.clone()))),
            host_request_authorizer: Some(authority.clone()),
            system_authority: Some(authority),
            cwd: Some(child.cwd().into()),
            session_id: Some(child.identity().prime_session_id.clone()),
            ..Default::default()
        });
        let result = kernel
            .execute(
                &code,
                ExecuteOptions {
                    host_receipt: Some(receipt),
                    signal: Some(AbortSignal::from_token(cancel.clone())),
                    max_output_chars: Some(192 * 1024),
                    cell_timeout_ms: Some(call.request.timeout_ms + 5000),
                    ..Default::default()
                },
            )
            .await;
        // Kill every descendant and finish pipe cleanup even after cancellation/error. No snapshots,
        // user reducers or parent-kernel globals are consulted by this command lane.
        kernel.dispose_sync();
        let result = result?;
        let mut output = parse_output(&result.stdout)?;
        if result.status != ExecuteStatus::Ok {
            output.error = Some(
                result
                    .error
                    .map(|error| error.evalue)
                    .unwrap_or_else(|| "Contained command was cancelled or interrupted".into()),
            );
            output.timed_out |= result.timed_out_after_ms.is_some();
        }
        Ok(output)
    }
    .await;
    let drained = child.revoke_and_drain().await;
    drop(child);
    // This is a freshly generated direct child of the pinned session scratch.
    // Only a successful whole-Job drain permits its namespace to be removed.
    let cleanup = match drained {
        Ok(()) => std::fs::remove_dir_all(&path).map_err(anyhow::Error::from),
        Err(error) => {
            // No subsequent model call or tool can borrow authority while an
            // owned descendant's failed cleanup is being reconciled by the root.
            call.owner.context.revoke();
            Err(error)
        }
    };
    let mut output = outcome?;
    if let Err(error) = cleanup {
        let message = format!("Contained command cleanup failed: {}", redact(&error.to_string()));
        output.error = Some(match output.error.take() {
            Some(prior) => format!("{prior}; {message}"),
            None => message,
        });
    }
    Ok(output)
}
fn parse_output(stdout: &str) -> anyhow::Result<HostCommandOutput> {
    let mut output = HostCommandOutput::default();
    let mut done = false;
    for line in stdout.lines() {
        let value: Value = serde_json::from_str(line)?;
        if done {
            anyhow::bail!("Contained command emitted data after its terminal record")
        }
        if value["heliosContainedChunk"] == true {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(value["bytes"].as_str().ok_or_else(|| anyhow::anyhow!("Invalid contained output frame"))?)?;
            let (target, cap) = match value["stream"].as_str() {
                Some("stdout") => (&mut output.stdout, 65536),
                Some("stderr") => (&mut output.stderr, 16384),
                _ => anyhow::bail!("Invalid contained output stream"),
            };
            anyhow::ensure!(target.len() + bytes.len() <= cap, "Contained output exceeded its host byte limit");
            target.extend(bytes);
        } else if value["heliosContainedDone"] == true {
            done = true;
            output.status = value["status"].as_i64().map(i32::try_from).transpose()?;
            output.timed_out =
                value["timedOut"].as_bool().ok_or_else(|| anyhow::anyhow!("Invalid contained terminal record"))?;
            output.output_truncated = value["outputTruncated"]
                .as_bool()
                .ok_or_else(|| anyhow::anyhow!("Invalid contained terminal record"))?;
            output.error = value["error"].as_str().map(str::to_string);
        } else {
            anyhow::bail!("Unexpected contained output record")
        }
    }
    if !done {
        output.error = Some("Contained command ended before its exit status was known".into())
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "prime-runtime-mxc-tests")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires immutable packaged runtime and a real Windows MXC host"]
    async fn contained_command_real_gate_probe_git_partial_failure_and_shared_budget() {
        use pa_core::autonomous::{GateCommandRunner, ShellGateRunner};
        let root = PathBuf::from(std::env::var("HELIOS_PRIME_MXC_TEST_ROOT").unwrap());
        let assets = VerifiedPrimeAssets::verify(
            &root,
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/prime-runtime.lock.json")),
            &CancellationToken::new(),
        )
        .unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let sink = Arc::new(crate::agent::events::VecSink::default());
        let mut shared = crate::agent::runtime::broker_tests::shared();
        Arc::get_mut(&mut shared).unwrap().sink = sink.clone();
        let runtime = AgentRuntime { inner: shared.inner.clone() };
        let context = PrimeRunContext::from_host_authorization(
            PrimeRunIdentity {
                run_id: "run".into(),
                conversation_id: "conv".into(),
                prime_session_id: "commands".into(),
                profile_id: "coding".into(),
                branch_id: "branch".into(),
                workspace_id: "private".into(),
                grants_revision: 1,
                budget_id: "commands-budget".into(),
            },
            assets,
            scratch.path(),
            None,
            None,
            shared.token.clone(),
        )
        .unwrap();
        let budget = crate::agent::prime::host::ExecutionBudget::new("commands-budget".into(), 6);
        let runner = ContainedCommandRunner::new(shared.clone(), context.clone(), budget.clone(), true, false, None);
        let host = runner.host();
        let gates = ShellGateRunner::with_host_runner(context.cwd(), host.clone());
        assert!(gates.capture_snapshot().await.is_none());
        let approve = |nth: usize| {
            let sink = sink.clone();
            let runtime = runtime.clone();
            async move {
                let (id, approval, hash) = tokio::time::timeout(Duration::from_secs(30), async {
                    loop {
                        let approvals = sink
                            .events()
                            .into_iter()
                            .filter_map(|event| match event.payload {
                                AgentEventPayload::ToolApprovalRequired {
                                    tool_call_id,
                                    approval_id,
                                    params_hash,
                                    ..
                                } => Some((tool_call_id, approval_id, params_hash)),
                                _ => None,
                            })
                            .collect::<Vec<_>>();
                        if let Some(approval) = approvals.get(nth) {
                            break approval.clone();
                        }
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                })
                .await
                .unwrap();
                assert!(id.starts_with("command:"));
                runtime.resolve_approval(&approval, &id, &hash, Decision::Approve).await.unwrap();
            }
        };
        let (gate, ()) = tokio::join!(
            gates.run_gate(
                "Write-Output 'CONTAINED_GATE'; [Console]::Error.WriteLine('before failure'); exit 7",
                10_000
            ),
            approve(0)
        );
        let gate = gate.unwrap();
        assert_eq!(gate.status, Some(7));
        assert_eq!(gate.error, None, "{gate:?}");
        assert!(gate.stdout.contains("CONTAINED_GATE"), "{gate:?}");
        assert!(gate.stderr.contains("before failure"), "{gate:?}");
        assert!(shared.parts().iter().any(|part| matches!(part, MessagePart::ToolCall { is_error: true, result: Some(value), .. } if value["exitCode"] == 7)));
        let (probe, ()) = tokio::join!(
            pa_core::host_commands::probe_managed_executable(
                Some(&host),
                pa_core::host_commands::ManagedExecutable::Python,
                vec!["-c".into(), "print('CONTAINED_PROBE')".into()],
                context.cwd(),
                10_000
            ),
            approve(1),
        );
        let probe = probe.unwrap();
        assert_eq!(probe.status, Some(0));
        assert_eq!(probe.error, None, "{probe:?}");
        assert!(probe.stdout.starts_with(b"CONTAINED_PROBE"));
        let git = runner
            .run(HostCommandRequest {
                command: ManagedCommand::Git { args: vec!["--version".into()] },
                cwd: context.cwd().into(),
                timeout_ms: 10_000,
            })
            .await
            .unwrap();
        assert_eq!(git.status, Some(0));
        assert_eq!(git.error, None, "{git:?}");
        assert!(git.stdout.starts_with(b"git version 2.54."), "{git:?}");
        let managed_git = root.join("git/bin/git.exe").to_string_lossy().replace('\'', "''");
        let setup = format!(
            r#"$ErrorActionPreference='Stop'; $PSNativeCommandUseErrorActionPreference=$true
$git='{managed_git}'
# A minimally shaped GUI PE must fail in the explicit console-only classifier,
# before Windows loading or any ShellExecute fallback can be attempted.
$image=[byte[]]::new(160)
[BitConverter]::GetBytes([uint16]0x5a4d).CopyTo($image,0)
[BitConverter]::GetBytes([uint32]64).CopyTo($image,60)
[BitConverter]::GetBytes([uint32]0x4550).CopyTo($image,64)
[BitConverter]::GetBytes([uint16]70).CopyTo($image,84)
[BitConverter]::GetBytes([uint16]0x20b).CopyTo($image,88)
[BitConverter]::GetBytes([uint16]2).CopyTo($image,156)
[IO.File]::WriteAllBytes('rejected.exe',$image)
try {{ & '.\rejected.exe'; throw 'Expected console-only rejection' }}
catch {{ if ($_.Exception.ToString() -notmatch 'requires a Windows console executable') {{ throw }} }}
[IO.File]::Delete('rejected.exe')
Write-Output 'CONSOLE_ONLY_CLASSIFIER'
& $git init --quiet
[IO.File]::WriteAllText('tracked.txt', 'first' + [char]10)
& $git add -- tracked.txt
& $git -c user.name=Fixture -c user.email=fixture@example.invalid commit --quiet -m base
[IO.File]::WriteAllText('tracked.txt', 'second' + [char]10)
[IO.File]::WriteAllText('untracked.txt', 'original untracked')
"#
        );
        let (setup, ()) = tokio::join!(
            runner.run(HostCommandRequest {
                command: ManagedCommand::PowerShell { command: setup },
                cwd: context.cwd().into(),
                timeout_ms: 10_000
            }),
            approve(2),
        );
        assert_eq!(setup.as_ref().unwrap().status, Some(0), "{setup:?}");
        assert_eq!(setup.as_ref().unwrap().error, None, "{setup:?}");
        assert!(setup
            .unwrap()
            .stdout
            .windows(b"CONSOLE_ONLY_CLASSIFIER".len())
            .any(|window| window == b"CONSOLE_ONLY_CLASSIFIER"));
        let state_runner =
            ContainedCommandRunner::new(shared.clone(), context.clone(), budget.clone(), true, true, None);
        let (first, ()) = tokio::join!(state_runner.capture_snapshot(context.cwd()), approve(3));
        let first = first.unwrap().expect("an explicitly granted snapshot must capture actual Git evidence");
        assert!(first.status.contains("tracked.txt") && first.status.contains("untracked.txt"), "{first:?}");
        assert!(first.diff.contains("+second"), "{first:?}");
        // Simulate a workspace revision between two separately reviewed captures.
        std::fs::write(context.cwd().join("untracked.txt"), "changed untracked").unwrap();
        let (second, ()) = tokio::join!(state_runner.capture_snapshot(context.cwd()), approve(4));
        let second = second.unwrap().unwrap();
        assert_ne!(first.untracked_hash, second.untracked_hash);
        assert!(budget.check_available().is_err(), "fresh kernels must share the parent's action allowance");
        shared.drain_native_work().await;
        context.revoke_and_drain().await.unwrap();
        assert!(
            std::fs::read_dir(scratch.path()).unwrap().all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("command-")),
            "all disposable command scratch must be released after drain"
        );
        assert_eq!(
            sink.events()
                .iter()
                .filter(|event| matches!(event.payload, AgentEventPayload::ToolApprovalRequired { .. }))
                .count(),
            5,
            "only exact read-only Git metadata runs freely"
        );
    }
    #[test]
    fn contained_command_git_allowlist_does_not_admit_options_hooks_or_aliases() {
        let args = |values: &[&str]| values.iter().map(|value| (*value).into()).collect::<Vec<String>>();
        assert!(read_only_git(&args(&["rev-parse", "HEAD"])));
        // Worktree status can invoke repository-configured clean filters. It
        // belongs in an explicitly approved shell action, not the free read lane.
        assert!(!read_only_git(&args(&[
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "-z",
            "--branch",
            "--no-renames",
            "--untracked-files=all"
        ])));
        for bad in [
            &["-c", "core.fsmonitor=evil", "status"][..],
            &["status", "--porcelain=v2", "--exec=evil"][..],
            &["custom-alias"][..],
            &["diff", "--ext-diff"][..],
            &["ls-tree", "-r", "-z", "HEAD;evil"][..],
        ] {
            assert!(!read_only_git(&args(bad)), "{bad:?}");
        }
    }
    #[test]
    fn contained_command_partial_binary_output_and_unknown_exit_are_preserved() {
        let output =
            parse_output("{\"heliosContainedChunk\":true,\"stream\":\"stdout\",\"bytes\":\"YQD/\"}\n").unwrap();
        assert_eq!(output.stdout, b"a\0\xff");
        assert_eq!(output.status, None);
        assert!(output.error.is_some());
        let output = parse_output(
            "{\"heliosContainedDone\":true,\"status\":7,\"timedOut\":false,\"outputTruncated\":false,\"error\":null}\n",
        )
        .unwrap();
        assert_eq!(output.status, Some(7));
        assert!(parse_output("{\"heliosContainedDone\":true,\"status\":0,\"timedOut\":false,\"outputTruncated\":false,\"error\":null}\n{}\n").is_err());
    }
    #[tokio::test]
    async fn contained_command_scope_and_separate_state_grant_are_enforced_before_startup() {
        let budget = crate::agent::prime::host::ExecutionBudget::new("budget".into(), 1);
        let (_assets, _scratch, context, _authority) = crate::agent::prime::host_tests::owner(budget.clone(), false);
        let shared = crate::agent::runtime::broker_tests::shared();
        let runner = ContainedCommandRunner::new(shared.clone(), context.clone(), budget, true, false, None);
        assert!(runner.capture_snapshot(context.cwd()).await.unwrap().is_none());
        assert!(shared.parts().is_empty(), "a missing snapshot grant cannot create an implicit action");
        let request = HostCommandRequest {
            command: ManagedCommand::PowerShell { command: "Write-Output exact-review".into() },
            cwd: context.cwd().into(),
            timeout_ms: 1000,
        };
        let tool = CommandCall {
            spec: ToolSpec {
                name: "prime_contained_command",
                description: "Fixture",
                input_schema: json!({}),
                output_schema: json!({}),
                permission: PermissionLevel::Write,
            },
            owner: (*runner).clone(),
            id: "fixture-command".into(),
            original: serde_json::to_value(&request).unwrap(),
            request: request.clone(),
            cancel: context.cancel().child_token(),
            result: Default::default(),
        };
        let prepared = tool.prepare(&tool.original, &ToolContext { workspace: None }).await.unwrap();
        assert!(matches!(prepared.gate, Gate::RequireApproval(_)), "arbitrary commands require exact review");
        let mut invalid = request.clone();
        invalid.cwd = context.scratch().join("outside-cwd");
        assert!(validate_request(&invalid, &context).is_err());
        context.revoke();
        assert!(runner.run(request).await.is_err());
        shared.drain_native_work().await;
        assert!(!shared.token.is_cancelled(), "a command scope cannot cancel the parent runtime");
    }
}
