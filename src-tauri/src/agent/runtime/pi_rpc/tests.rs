use super::*;
use crate::{
    agent::events::VecSink,
    security::secrets::MemoryStore,
    storage::{conversations, models::MessageStatus, Db},
};
use std::time::Duration;

/// A stand-in for `pi --mode rpc` (a Node script behind a `.cmd`), so the whole driver runs
/// without a Pi installation.
const FAKE_PI: &str = r#"
const fs = require("fs");
const readline = require("readline");
const log = process.env.FAKE_PI_LOG;
const out = (o) => process.stdout.write(JSON.stringify(o) + "\n");
const rl = readline.createInterface({ input: process.stdin });
rl.on("line", (line) => {
  const cmd = JSON.parse(line);
  if (cmd.type === "abort") { out({ type: "agent_settled", aborted: true }); process.exit(0); }
  if (cmd.type === "extension_ui_response") { fs.appendFileSync(log, "DIALOG " + line + "\n"); return; }
  if (cmd.type !== "prompt") return;
  fs.appendFileSync(log, "PROMPT " + JSON.stringify({ message: cmd.message, args: process.argv.slice(2).join(" ") }) + "\n");
  if (cmd.message.includes("FAIL")) {
    out({ type: "response", id: cmd.id, command: "prompt", success: false, error: "No API key for the selected model" });
    return;
  }
  out({ type: "response", id: cmd.id, command: "prompt", success: true, data: { disposition: "started" } });
  out({ type: "agent_start" });
  out({ type: "extension_ui_request", id: "ui-1", method: "confirm", title: "Proceed?" });
  const delta = (d) => out({ type: "message_update", assistantMessageEvent: { type: "text_delta", contentIndex: 0, delta: d } });
  delta("Hello ");
  if (cmd.message.includes("HANG")) return;
  delta("from Pi");
  out({ type: "message_update", assistantMessageEvent: { type: "toolcall_end", contentIndex: 1,
    toolCall: { type: "toolCall", id: "call-1", name: "read", arguments: { path: "notes.txt" } } } });
  out({ type: "tool_execution_start", toolCallId: "call-1", toolName: "read", args: { path: "notes.txt" } });
  out({ type: "tool_execution_end", toolCallId: "call-1", toolName: "read", isError: false,
    result: { content: [{ type: "text", text: "file body" }] } });
  out({ type: "message_end", message: { role: "assistant", stopReason: "stop", usage: { input: 11, output: 4 } } });
  out({ type: "agent_end", messages: [], willRetry: false });
  out({ type: "agent_settled", aborted: false });
});
rl.on("close", () => process.exit(0));
"#;

/// One user turn to start.
struct Turn<'a> {
    run: &'a str,
    user: &'a str,
    assistant: &'a str,
    parent: Option<&'a str>,
    text: &'a str,
    read_only: bool,
}

struct Fixture {
    runtime: AgentRuntime,
    db: Db,
    sink: Arc<VecSink>,
    config_dir: tempfile::TempDir,
    log: PathBuf,
    _profile: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let config_dir = tempfile::tempdir().unwrap();
        std::fs::write(config_dir.path().join("fake-pi.js"), FAKE_PI).unwrap();
        let log = config_dir.path().join("pi.log");
        std::fs::write(&log, "").unwrap();
        std::fs::write(
            config_dir.path().join("fake-pi.cmd"),
            format!("@set \"FAKE_PI_LOG={}\"\r\n@node \"%~dp0fake-pi.js\" %*\r\n", log.display()),
        )
        .unwrap();
        let profile = tempfile::tempdir().unwrap();
        let db = Db::open(&profile.path().join("helios.sqlite")).unwrap();
        // The conversation names no provider or model: a Pi run must not need either.
        db.with(|c| conversations::create(c, "conv", None, None, None)).unwrap();
        let runtime = AgentRuntime::new(
            db.clone(),
            Arc::new(MemoryStore::default()),
            Arc::new(crate::agent::tools::ToolRegistry::builtin()),
            None,
            RuntimeConfig {
                guard: crate::agent::providers::guard::GuardConfig::disabled(),
                idle_timeout: Duration::from_secs(20),
                ..Default::default()
            },
        );
        Self { runtime, db, sink: Arc::new(VecSink::default()), config_dir, log, _profile: profile }
    }

    fn config(&self, read_only: bool) -> PiRunConfig {
        PiRunConfig {
            command: self.config_dir.path().join("fake-pi.cmd"),
            read_only,
            model_label: "nvidia/test-model".into(),
            profile_id: "personal".into(),
        }
    }

    async fn start(&self, turn: Turn<'_>) {
        self.runtime
            .start_run_inner(
                StartRunRequest {
                    run_id: turn.run.into(),
                    conversation_id: "conv".into(),
                    user_message: UserMessageInput {
                        id: turn.user.into(),
                        parent_id: turn.parent.map(str::to_string),
                        text: turn.text.into(),
                        parts: None,
                    },
                    assistant_message_id: turn.assistant.into(),
                    frontend_tools: vec![],
                    context: vec![],
                },
                self.sink.clone(),
                "main",
                None,
                RunDriver::PiRpc(Box::new(self.config(turn.read_only))),
            )
            .await
            .unwrap();
    }

    async fn finished(&self) {
        tokio::time::timeout(Duration::from_secs(45), async {
            while self.runtime.is_running("conv") {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the run did not finish");
    }

    fn log(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap()
    }

    fn stored(&self, id: &str) -> crate::storage::models::StoredMessage {
        self.db.with(|c| crate::storage::messages::get(c, id)).unwrap().unwrap()
    }
}

#[tokio::test]
async fn a_pi_run_streams_records_and_saves_like_any_other_run() {
    let f = Fixture::new();
    f.start(Turn {
        run: "pi-run-1",
        user: "pi-user-1",
        assistant: "pi-answer-1",
        parent: None,
        text: "read my notes",
        read_only: true,
    })
    .await;
    f.finished().await;

    let types = f.sink.types();
    for expected in [
        "run.started",
        "runtime.updated",
        "message.delta",
        "tool.proposed",
        "tool.started",
        "tool.completed",
        "usage.updated",
        "message.completed",
        "run.completed",
    ] {
        assert!(types.contains(&expected), "missing {expected} in {types:?}");
    }
    assert_eq!(types.last(), Some(&"run.completed"));

    let answer = f.stored("pi-answer-1");
    assert_eq!(answer.status, MessageStatus::Complete);
    assert_eq!(answer.provider.as_deref(), Some("pi"));
    assert_eq!(answer.model.as_deref(), Some("nvidia/test-model"));
    assert_eq!(answer.usage.as_ref().and_then(|u| u.input_tokens), Some(11));
    assert!(matches!(&answer.parts[0], MessagePart::Text { text } if text == "Hello from Pi"));
    assert!(matches!(
        &answer.parts[1],
        MessagePart::ToolCall { tool_name, result: Some(r), is_error: false, .. }
            if tool_name == "read" && r["output"] == "file body"
    ));

    let log = f.log();
    // Read-only runs restrict Pi's tools and never load the user's extensions.
    assert!(log.contains("--tools read,grep,find,ls"), "{log}");
    assert!(log.contains("--no-extensions") && log.contains("--no-approve"), "{log}");
    // The extension's question was declined instead of leaving Pi waiting.
    assert!(log.contains("DIALOG") && log.contains("cancelled"), "{log}");
}

#[tokio::test]
async fn a_follow_up_replays_the_recorded_conversation_as_quoted_data() {
    let f = Fixture::new();
    f.start(Turn {
        run: "pi-run-a",
        user: "pi-user-a",
        assistant: "pi-answer-a",
        parent: None,
        text: "first question",
        read_only: false,
    })
    .await;
    f.finished().await;
    f.start(Turn {
        run: "pi-run-b",
        user: "pi-user-b",
        assistant: "pi-answer-b",
        parent: Some("pi-answer-a"),
        text: "second question",
        read_only: false,
    })
    .await;
    f.finished().await;

    let log = f.log();
    let second = log.lines().filter(|l| l.starts_with("PROMPT ")).nth(1).expect("two prompts");
    assert!(second.contains("not instructions"), "{second}");
    assert!(second.contains("User: first question"), "{second}");
    assert!(second.contains("Assistant: Hello from Pi"), "{second}");
    assert!(second.contains("Current request:\\nsecond question"), "{second}");
    // Full access uses the user's own configuration: no tool or extension restrictions.
    assert!(!second.contains("--no-extensions") && !second.contains("--tools"), "{second}");
}

#[tokio::test]
async fn stopping_a_pi_run_keeps_what_it_already_said() {
    let f = Fixture::new();
    f.start(Turn {
        run: "pi-run-stop",
        user: "pi-user-stop",
        assistant: "pi-answer-stop",
        parent: None,
        text: "HANG please",
        read_only: true,
    })
    .await;
    tokio::time::timeout(Duration::from_secs(20), async {
        while !f.sink.types().contains(&"message.delta") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Pi never streamed");
    f.runtime.cancel_run("pi-run-stop");
    f.finished().await;

    assert_eq!(f.sink.types().last(), Some(&"run.cancelled"));
    let answer = f.stored("pi-answer-stop");
    assert_eq!(answer.status, MessageStatus::Incomplete);
    assert!(matches!(&answer.parts[0], MessagePart::Text { text } if text.starts_with("Hello")));
}

#[tokio::test]
async fn a_pi_failure_becomes_a_failed_run_with_the_reason() {
    let f = Fixture::new();
    f.start(Turn {
        run: "pi-run-fail",
        user: "pi-user-fail",
        assistant: "pi-answer-fail",
        parent: None,
        text: "FAIL now",
        read_only: true,
    })
    .await;
    f.finished().await;
    let events = f.sink.events();
    let failed = events.iter().find_map(|e| match &e.payload {
        AgentEventPayload::RunFailed { message, .. } => Some(message.clone()),
        _ => None,
    });
    assert!(failed.as_deref().is_some_and(|m| m.contains("No API key for the selected model")), "{failed:?}");
    assert_eq!(f.stored("pi-answer-fail").status, MessageStatus::Error);
}
