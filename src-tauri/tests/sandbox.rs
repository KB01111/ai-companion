//! The sandbox tool against the real Windows containers (no fakes). These start actual processes
//! inside a process container and check what the policy really enforces on this machine.
#![cfg(windows)]

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use helios_ai_lib::{
    agent::tools::{
        sandbox::{default_backend, SandboxJob, SandboxPrefs, SandboxTool},
        Gate, Tool, ToolContext, ToolError,
    },
    security::paths::Workspace,
    settings::SandboxBackendChoice,
};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

struct Env {
    _dir: tempfile::TempDir,
    ws: std::path::PathBuf,
    scratch_root: std::path::PathBuf,
    ctx: ToolContext,
    tool: SandboxTool,
}

/// `None` (with a loud message) when this machine cannot run process containers at all.
fn env(choice: SandboxBackendChoice) -> Option<Env> {
    let backend = default_backend();
    if !backend.available(choice) {
        assert!(
            helios_ai_lib::environment::read("REQUIRE_SANDBOX").unwrap().is_none(),
            "RELEASE GATE: {choice:?} unavailable on this machine"
        );
        eprintln!("SKIPPED: {choice:?} is not available on this machine");
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let ws_path = dir.path().join("ws");
    std::fs::create_dir_all(ws_path.join("sub")).unwrap();
    std::fs::write(ws_path.join("hello.txt"), "workspace-content").unwrap();
    let ws = Workspace::open(&ws_path).unwrap();
    let scratch_root = dir.path().join("scratch");
    let tool = SandboxTool::new(
        backend,
        Arc::new(move || SandboxPrefs { enabled: true, backend: choice }),
        scratch_root.clone(),
    );
    Some(Env { ws: ws.root().to_path_buf(), ctx: ToolContext { workspace: Some(ws) }, scratch_root, tool, _dir: dir })
}

async fn run_tool(env: &Env, args: Value, cancel: &CancellationToken) -> Result<Value, ToolError> {
    let prepared = env.tool.prepare(&args, &env.ctx).await?;
    assert!(matches!(prepared.gate, Gate::RequireApproval(_)), "sandboxed commands are always gated");
    env.tool.execute(&prepared.params, &env.ctx, cancel).await
}

async fn run(env: &Env, command: &str) -> Value {
    run_tool(env, json!({ "command": command, "timeoutSeconds": 30 }), &CancellationToken::new())
        .await
        .unwrap_or_else(|e| panic!("`{command}` failed to run: {e}"))
}

fn stdout(v: &Value) -> &str {
    v["stdout"].as_str().unwrap()
}

#[tokio::test]
async fn a_command_runs_and_its_output_comes_back() {
    let Some(env) = env(SandboxBackendChoice::ProcessContainer) else {
        return;
    };
    let out = run(&env, "cmd /c echo hello-from-the-sandbox").await;
    assert_eq!(out["exitCode"], 0, "{out}");
    assert!(stdout(&out).contains("hello-from-the-sandbox"), "{out}");
    assert_eq!(out["timedOut"], false);
    assert_eq!(out["backend"], "processContainer");
}

#[tokio::test]
async fn the_workspace_is_readable_but_not_writable() {
    let Some(env) = env(SandboxBackendChoice::ProcessContainer) else {
        return;
    };
    let read = run(&env, "cmd /c type %SANDBOX_WORKSPACE%\\hello.txt").await;
    assert_eq!(read["exitCode"], 0, "{read}");
    assert!(stdout(&read).contains("workspace-content"), "{read}");

    let write = run(&env, "cmd /c echo changed> %SANDBOX_WORKSPACE%\\hello.txt").await;
    assert_ne!(write["exitCode"], 0, "writing into the workspace must fail: {write}");
    let create = run(&env, "cmd /c echo new> %SANDBOX_WORKSPACE%\\created.txt").await;
    assert_ne!(create["exitCode"], 0, "creating a file in the workspace must fail: {create}");

    assert_eq!(std::fs::read_to_string(env.ws.join("hello.txt")).unwrap(), "workspace-content");
    assert!(!env.ws.join("created.txt").exists());
}

#[tokio::test]
async fn files_in_the_read_only_workspace_can_be_enumerated_with_cmd_for() {
    let Some(env) = env(SandboxBackendChoice::ProcessContainer) else {
        return;
    };
    // cmd's `dir` does not work in this container at all (it fails even on the writable scratch
    // folder, so it is not about the policy), and PowerShell cannot start in the minimal
    // environment. `for` enumerates through a different path and works, which is what the tool
    // description tells the model to use.
    let out = run(&env, "cmd /c for %f in (%SANDBOX_WORKSPACE%\\*) do @echo %~nxf").await;
    assert_eq!(out["exitCode"], 0, "{out}");
    assert!(stdout(&out).contains("hello.txt"), "{out}");

    let nested = run_tool(
        &env,
        json!({ "command": "cmd /c for %f in (*) do @echo %~nxf", "workingDirectory": "sub" }),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(nested["exitCode"], 0, "{nested}");
}

#[tokio::test]
async fn the_working_directory_is_honoured() {
    let Some(env) = env(SandboxBackendChoice::ProcessContainer) else {
        return;
    };
    let out = run_tool(&env, json!({ "command": "cmd /c cd", "workingDirectory": "sub" }), &CancellationToken::new())
        .await
        .unwrap();
    assert!(stdout(&out).trim().to_lowercase().ends_with("ws\\sub"), "{out}");
}

#[tokio::test]
async fn the_scratch_folder_is_writable_and_deleted_afterwards() {
    let Some(env) = env(SandboxBackendChoice::ProcessContainer) else {
        return;
    };
    let out = run(
        &env,
        "cmd /c echo kept> %SANDBOX_SCRATCH%\\f.txt && type %SANDBOX_SCRATCH%\\f.txt && echo %SANDBOX_SCRATCH%",
    )
    .await;
    assert_eq!(out["exitCode"], 0, "{out}");
    assert!(stdout(&out).contains("kept"), "{out}");
    let leftovers: Vec<_> = std::fs::read_dir(&env.scratch_root).map(|d| d.flatten().collect()).unwrap_or_default();
    assert!(leftovers.is_empty(), "scratch folders must not outlive the call: {leftovers:?}");
}

#[tokio::test]
async fn nothing_is_inherited_from_the_users_environment() {
    let Some(env) = env(SandboxBackendChoice::ProcessContainer) else {
        return;
    };
    std::env::set_var("AI_COMPANION_SANDBOX_CANARY", "canary-secret-value");
    let out = run(&env, "cmd /c set").await;
    std::env::remove_var("AI_COMPANION_SANDBOX_CANARY");
    let text = stdout(&out);
    assert!(!text.contains("canary-secret-value") && !text.contains("AI_COMPANION_SANDBOX_CANARY"), "{text}");

    // Exactly the variables the sandbox defines (plus PROMPT, which cmd.exe adds itself), nothing
    // from this machine's environment, whatever it happens to hold.
    let allowed = [
        "systemroot",
        "windir",
        "comspec",
        "path",
        "pathext",
        "temp",
        "tmp",
        "localappdata",
        "appdata",
        "userprofile",
        "sandbox_scratch",
        "sandbox_workspace",
        "prompt",
    ];
    let vars: std::collections::HashMap<String, String> =
        text.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.to_lowercase(), v.trim().to_string())).collect();
    let unexpected: Vec<_> = vars.keys().filter(|k| !allowed.contains(&k.as_str())).collect();
    assert!(unexpected.is_empty(), "variables that should not exist: {unexpected:?}");

    // The profile-like variables live inside the private scratch folder, not in the user's
    // profile. (The container runtime nests its own package folder under the path it is given.)
    let scratch = Path::new(&vars["sandbox_scratch"]);
    for name in ["userprofile", "appdata", "localappdata", "temp", "tmp"] {
        let value = Path::new(&vars[name]);
        assert!(
            value.to_string_lossy().to_lowercase().starts_with(&scratch.to_string_lossy().to_lowercase()),
            "{name} = {value:?} must be inside {scratch:?}"
        );
    }
    assert_eq!(Path::new(&vars["sandbox_workspace"]), env.ws.as_path());
}

#[tokio::test]
async fn other_folders_cannot_be_read() {
    let Some(env) = env(SandboxBackendChoice::ProcessContainer) else {
        return;
    };
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.txt"), "outside-secret").unwrap();
    let out = run(&env, &format!("cmd /c type \"{}\"", outside.path().join("secret.txt").display())).await;
    assert_ne!(out["exitCode"], 0, "{out}");
    assert!(!stdout(&out).contains("outside-secret"), "{out}");

    let profile = std::env::var("USERPROFILE").unwrap();
    let listing = run(&env, &format!("cmd /c dir \"{profile}\" /b")).await;
    assert_ne!(listing["exitCode"], 0, "the user's profile must not be listable: {listing}");
}

#[tokio::test]
async fn the_network_cannot_be_reached() {
    let Some(env) = env(SandboxBackendChoice::ProcessContainer) else {
        return;
    };
    let out = run(&env, "C:\\Windows\\System32\\curl.exe -s -m 8 -o NUL -w %{http_code} https://example.com").await;
    assert_ne!(out["exitCode"], 0, "{out}");
    assert!(!stdout(&out).contains("200"), "{out}");
}

#[tokio::test]
async fn a_runaway_command_is_stopped_at_the_time_limit() {
    let Some(env) = env(SandboxBackendChoice::ProcessContainer) else {
        return;
    };
    let started = Instant::now();
    let out = run_tool(
        &env,
        json!({ "command": "cmd /c \"for /l %i in (1,1,999999999) do @rem\"", "timeoutSeconds": 2 }),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(out["timedOut"], true, "{out}");
    assert!(out["exitCode"].is_null(), "{out}");
    assert!(started.elapsed() < Duration::from_secs(15), "took {:?}", started.elapsed());
}

#[tokio::test]
async fn cancelling_stops_a_running_command_promptly() {
    let Some(env) = env(SandboxBackendChoice::ProcessContainer) else {
        return;
    };
    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(700)).await;
        trigger.cancel();
    });
    let started = Instant::now();
    let result = run_tool(
        &env,
        json!({ "command": "cmd /c \"for /l %i in (1,1,999999999) do @rem\"", "timeoutSeconds": 60 }),
        &cancel,
    )
    .await;
    assert!(matches!(result, Err(ToolError::Cancelled)), "{result:?}");
    assert!(started.elapsed() < Duration::from_secs(15), "took {:?}", started.elapsed());
    let leftovers = std::fs::read_dir(&env.scratch_root).map(|d| d.count()).unwrap_or(0);
    assert_eq!(leftovers, 0, "a cancelled call still cleans up its scratch folder");
}

#[tokio::test]
async fn output_is_capped_while_it_is_produced() {
    let Some(env) = env(SandboxBackendChoice::ProcessContainer) else {
        return;
    };
    let backend = default_backend();
    let scratch = env.scratch_root.join("run-manual");
    std::fs::create_dir_all(&scratch).unwrap();
    let job = SandboxJob {
        limits: None,
        command: format!("cmd /c \"for /l %i in (1,1,3000) do @echo {}\"", "a".repeat(60)),
        backend: SandboxBackendChoice::ProcessContainer,
        workspace_root: Some(env.ws.clone()),
        working_directory: Some(env.ws.clone()),
        scratch_dir: scratch,
        timeout: Duration::from_secs(30),
        max_output_bytes: 1000,
    };
    let run = backend.run(job, &CancellationToken::new()).await.unwrap();
    assert_eq!(run.exit_code, Some(0));
    assert_eq!(run.stdout.len(), 1000, "exactly the cap is kept");
    assert!(run.stdout_truncated);
}

#[tokio::test]
async fn a_command_that_reads_input_sees_end_of_file_instead_of_hanging() {
    let Some(env) = env(SandboxBackendChoice::ProcessContainer) else {
        return;
    };
    let started = Instant::now();
    let out = run(&env, "cmd /c more").await;
    assert!(started.elapsed() < Duration::from_secs(15));
    assert_eq!(out["timedOut"], false, "{out}");
}

#[tokio::test]
async fn a_missing_program_is_reported_not_hidden() {
    let Some(env) = env(SandboxBackendChoice::ProcessContainer) else {
        return;
    };
    let result =
        run_tool(&env, json!({ "command": "definitely-not-a-real-program.exe" }), &CancellationToken::new()).await;
    // Either the sandbox refuses to start it or the command exits non-zero; never a silent success.
    match result {
        Err(ToolError::Failed(message)) => assert!(!message.is_empty()),
        Ok(out) => assert!(out["exitCode"] != 0, "{out}"),
        Err(other) => panic!("unexpected error kind: {other:?}"),
    }
}

/// Starts a separate Windows user session: slow (seconds) and heavy, so opt-in:
/// `cargo test --test sandbox -- --ignored`.
#[tokio::test]
#[ignore = "slow: creates a Windows isolation session"]
async fn the_isolation_session_backend_runs_a_command() {
    let Some(env) = env(SandboxBackendChoice::IsolationSession) else {
        return;
    };
    let out = run_tool(
        &env,
        json!({ "command": "cmd /c echo hello-from-isolation", "timeoutSeconds": 90 }),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(out["exitCode"], 0, "{out}");
    assert!(stdout(&out).contains("hello-from-isolation"), "{out}");
    assert_eq!(out["backend"], "isolationSession");
    // It is a different user: the workspace is not reachable.
    let hidden = run_tool(
        &env,
        json!({ "command": format!("cmd /c type \"{}\"", Path::new(&env.ws).join("hello.txt").display()), "timeoutSeconds": 90 }),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_ne!(hidden["exitCode"], 0, "{hidden}");
    assert!(!stdout(&hidden).contains("workspace-content"), "{hidden}");
}
