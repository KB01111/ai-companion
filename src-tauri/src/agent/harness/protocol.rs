//! The JSON-lines protocol with the harness sidecar (`services/harness/src/embedded/protocol.ts`).
//!
//! Pure functions only: building commands and translating what the sidecar wrote. Nothing here
//! touches a process, so it is unit tested directly. The provider key is never part of any command.

use serde_json::{json, Value};

use crate::agent::providers::ProviderId;

/// Version both sides must agree on; the sidecar announces it in `ready`.
pub const PROTOCOL_VERSION: u64 = 1;

/// Provider id the sidecar registers its single model under.
const SIDECAR_PROVIDER_ID: &str = "helios";

/// Wire limits mirrored from `services/harness/src/embedded/protocol.ts` (measured in JS UTF-16 code units).
pub const MAX_TOOLS: usize = 64;
pub const MAX_TOOL_SCHEMA_BYTES: usize = 16 * 1024;
pub const MAX_TOOL_DESCRIPTION_UTF16: usize = 2_000;
pub const MAX_MESSAGE_UTF16: usize = 400_000;
pub const MAX_RESULT_UTF16: usize = 200_000;

/// Built-in harness tool names a host tool must never shadow (`services/harness/src/embedded/host-tools.ts`).
const RESERVED_TOOL_NAMES: &[&str] = &[
    "advisor_consult",
    "artifact_read",
    "codemode",
    "domain_lookup_record",
    "domain_mutate_record",
    "domain_request_approval",
    "file_find",
    "file_index_map",
    "file_search",
    "file_symbol_def",
    "mcp_discover",
    "mcp_list_servers",
    "memory_forget",
    "memory_pin",
    "memory_search",
    "plan_set",
    "plan_update",
    "plan_view",
    "skill_read",
    "subagent_delegate",
    "subagent_parallel",
    "tool_search",
];

/// Parameter property keys rejected by `createTenantScopedTool` (`services/harness/src/tools/tool-pack.ts`).
const FORBIDDEN_TENANT_KEYS: &[&str] = &["tenantId", "tenant_id", "userId", "user_id"];

/// A tool the harness may call, executed here.
#[derive(Debug, Clone, PartialEq)]
pub struct WireTool {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    pub read_only: bool,
}

/// Truncate `text` to at most `max_units` UTF-16 code units (matching JS `string.length`).
pub fn truncate_utf16(text: &str, max_units: usize) -> String {
    let mut units = 0usize;
    let mut end = 0usize;
    for (idx, ch) in text.char_indices() {
        let next = units + ch.len_utf16();
        if next > max_units {
            break;
        }
        units = next;
        end = idx + ch.len_utf8();
    }
    text[..end].to_string()
}

/// Same rule the sidecar enforces. A tool that fails it is not offered, rather than failing the run.
pub fn is_valid_tool_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && name.len() <= 64
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

pub fn is_reserved_tool_name(name: &str) -> bool {
    RESERVED_TOOL_NAMES.contains(&name)
}

pub fn has_forbidden_tenant_param(schema: &Value) -> bool {
    schema
        .get("properties")
        .and_then(Value::as_object)
        .is_some_and(|props| props.keys().any(|key| FORBIDDEN_TENANT_KEYS.contains(&key.as_str())))
}

/// Normalize a user reasoning setting to a thinking level the sidecar accepts.
pub fn normalize_thinking_level(raw: Option<&str>) -> Option<&'static str> {
    match raw?.trim().to_ascii_lowercase().as_str() {
        "off" | "none" => Some("off"),
        "minimal" => Some("minimal"),
        "low" => Some("low"),
        "medium" => Some("medium"),
        "high" => Some("high"),
        "xhigh" => Some("xhigh"),
        "max" => Some("max"),
        _ => None,
    }
}

/// Which API the sidecar speaks to a provider, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub api: &'static str,
    pub base_url: String,
}

/// Mirrors how Helios talks to each provider elsewhere: official OpenAI uses the Responses API and
/// every custom or OpenAI-compatible destination uses Chat Completions; Anthropic uses Messages.
pub fn route(provider: ProviderId, endpoint_override: Option<&str>) -> Route {
    let base_url = endpoint_override.map(str::trim).filter(|e| !e.is_empty()).unwrap_or(provider.default_endpoint());
    let base_url = base_url.trim_end_matches('/').to_string();
    let api = match provider {
        ProviderId::Anthropic => "anthropic-messages",
        ProviderId::OpenAi if base_url == provider.default_endpoint().trim_end_matches('/') => "openai-responses",
        _ => "openai-completions",
    };
    Route { api, base_url }
}

pub struct RunInput<'a> {
    pub run_id: &'a str,
    pub message: &'a str,
    pub instructions: &'a str,
    pub max_turns: u32,
    pub provider: ProviderId,
    pub endpoint_override: Option<&'a str>,
    pub model: &'a str,
    pub context_window: Option<u32>,
    pub max_tokens: Option<u32>,
    pub temperature: Option<f32>,
    pub thinking_level: Option<&'a str>,
    pub model_timeout_ms: Option<u64>,
    pub model_max_retries: Option<u32>,
    pub subagents: bool,
    pub tools: &'a [WireTool],
}

/// The first line sent to the sidecar. Ends with a line feed.
pub fn run_command(input: &RunInput<'_>) -> String {
    let route = route(input.provider, input.endpoint_override);
    let tools: Vec<Value> = input
        .tools
        .iter()
        .take(MAX_TOOLS)
        .map(|tool| {
            json!({
                "name": tool.name,
                "description": truncate_utf16(&tool.description, MAX_TOOL_DESCRIPTION_UTF16),
                "parameters": tool.parameters,
                "readOnly": tool.read_only,
            })
        })
        .collect();
    let thinking_level = normalize_thinking_level(input.thinking_level);
    let reasoning_enabled = thinking_level.is_some_and(|lvl| lvl != "off");
    let mut provider = json!({
        "id": SIDECAR_PROVIDER_ID,
        "displayName": input.provider.label(),
        "api": route.api,
        "baseUrl": route.base_url,
        "modelId": input.model,
    });
    if let Some(window) = input.context_window.filter(|w| *w > 0) {
        provider["contextWindow"] = json!(window);
    }
    if let Some(max) = input.max_tokens.filter(|m| *m > 0) {
        provider["maxTokens"] = json!(max);
    }
    if let Some(temp) = input.temperature.filter(|t| t.is_finite() && (0.0..=2.0).contains(t)) {
        provider["temperature"] = json!(temp);
    }
    if reasoning_enabled {
        provider["reasoning"] = json!(true);
    }
    let message = truncate_utf16(input.message, MAX_MESSAGE_UTF16);
    let mut command = json!({
        "type": "run",
        "runId": input.run_id,
        "message": message,
        "maxTurns": input.max_turns.max(1),
        "subagents": input.subagents,
        "provider": provider,
        "tools": tools,
    });
    if let Some(level) = thinking_level {
        command["thinkingLevel"] = json!(level);
    }
    if let Some(ms) = input.model_timeout_ms.filter(|ms| *ms > 0) {
        command["modelTimeoutMs"] = json!(ms.min(3_600_000));
    }
    if let Some(retries) = input.model_max_retries {
        command["modelMaxRetries"] = json!(retries.min(10));
    }
    if !input.instructions.trim().is_empty() {
        command["instructions"] = json!(truncate_utf16(input.instructions, MAX_MESSAGE_UTF16));
    }
    format!("{command}\n")
}

pub fn tool_result_command(call_id: &str, is_error: bool, content: &str) -> String {
    format!("{}\n", json!({ "type": "tool_result", "callId": call_id, "isError": is_error, "content": content }))
}

pub fn abort_command() -> String {
    format!("{}\n", json!({ "type": "abort" }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Done,
    Unanswered,
}

/// What the sidecar reported, in the terms the run driver acts on.
#[derive(Debug, Clone, PartialEq)]
pub enum HarnessAction {
    Ready,
    Text(String),
    /// A tool the harness runs itself (plan, artifacts, subagents). Shown for transparency.
    ToolStart {
        id: String,
        name: String,
    },
    ToolEnd {
        id: String,
        name: String,
        is_error: bool,
        output: String,
    },
    /// The harness wants Helios to execute one of Helios's tools.
    HostTool {
        id: String,
        name: String,
        args: Value,
    },
    Usage {
        input: u32,
        output: u32,
    },
    Done {
        status: Answer,
        answer: String,
        reason: Option<String>,
        detail: Option<String>,
    },
    Error(String),
}

fn text(record: &Value, key: &str) -> Option<String> {
    record.get(key).and_then(Value::as_str).map(str::to_string)
}

fn count(record: &Value, key: &str) -> u32 {
    record.get(key).and_then(Value::as_u64).map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX))
}

/// Translate one sidecar record. Unknown record types are ignored so newer sidecars stay compatible.
pub fn parse(record: &Value) -> Option<HarnessAction> {
    Some(match record.get("type")?.as_str()? {
        "ready" => {
            if record.get("protocol").and_then(Value::as_u64) == Some(PROTOCOL_VERSION) {
                HarnessAction::Ready
            } else {
                HarnessAction::Error("The harness speaks an incompatible protocol version.".into())
            }
        }
        "text" => HarnessAction::Text(text(record, "delta").filter(|d| !d.is_empty())?),
        "tool_start" => HarnessAction::ToolStart { id: text(record, "callId")?, name: text(record, "name")? },
        "tool_end" => HarnessAction::ToolEnd {
            id: text(record, "callId")?,
            name: text(record, "name")?,
            is_error: record.get("isError").and_then(Value::as_bool).unwrap_or(false),
            output: text(record, "output").unwrap_or_default(),
        },
        "host_tool" => HarnessAction::HostTool {
            id: text(record, "callId")?,
            name: text(record, "name")?,
            args: record.get("args").cloned().filter(Value::is_object).unwrap_or_else(|| json!({})),
        },
        "usage" => HarnessAction::Usage { input: count(record, "input"), output: count(record, "output") },
        "done" => HarnessAction::Done {
            status: if record.get("status").and_then(Value::as_str) == Some("done") {
                Answer::Done
            } else {
                Answer::Unanswered
            },
            answer: text(record, "answer").unwrap_or_default(),
            reason: text(record, "reason"),
            detail: text(record, "detail"),
        },
        "error" => HarnessAction::Error(text(record, "message").unwrap_or_else(|| "The harness failed.".into())),
        _ => return None,
    })
}

/// Backstop for a final answer. The sidecar already reconciles streamed text with every committed
/// message, so deltas normally add up to the answer; only when no text arrived at all is the
/// answer itself the text. It is never appended to text that was streamed, so nothing is doubled.
pub fn answer_if_nothing_streamed(streamed_any: bool, answer: &str) -> Option<&str> {
    (!streamed_any && !answer.trim().is_empty()).then_some(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools() -> Vec<WireTool> {
        vec![WireTool {
            name: "read_file".into(),
            description: "Read".into(),
            parameters: json!({"type":"object","properties":{"path":{"type":"string"}}}),
            read_only: true,
        }]
    }

    fn input<'a>(tools: &'a [WireTool], provider: ProviderId, endpoint: Option<&'a str>) -> RunInput<'a> {
        RunInput {
            run_id: "run-1",
            message: "hello",
            instructions: "be brief",
            max_turns: 24,
            provider,
            endpoint_override: endpoint,
            model: "gpt-x",
            context_window: Some(128_000),
            max_tokens: Some(4096),
            temperature: Some(0.4),
            thinking_level: Some("medium"),
            model_timeout_ms: Some(120_000),
            model_max_retries: Some(2),
            subagents: true,
            tools,
        }
    }

    #[test]
    fn tool_names_follow_the_provider_function_name_rule() {
        for ok in ["read_file", "a", "mcp_github_0123456789abcdef0123", "do-it"] {
            assert!(is_valid_tool_name(ok), "{ok}");
        }
        for bad in ["", "1abc", "has space", "dot.name", "_x", &"a".repeat(65)] {
            assert!(!is_valid_tool_name(bad), "{bad}");
        }
    }

    #[test]
    fn routes_each_provider_to_the_api_helios_uses_for_it() {
        let official = route(ProviderId::OpenAi, None);
        assert_eq!((official.api, official.base_url.as_str()), ("openai-responses", "https://api.openai.com/v1"));
        // A trailing slash on the saved endpoint is still the official one.
        assert_eq!(route(ProviderId::OpenAi, Some("https://api.openai.com/v1/")).api, "openai-responses");
        assert_eq!(route(ProviderId::OpenAi, Some("http://127.0.0.1:1234/v1")).api, "openai-completions");
        assert_eq!(route(ProviderId::Anthropic, None).api, "anthropic-messages");
        for provider in [
            ProviderId::OpenRouter,
            ProviderId::OpenCodeGo,
            ProviderId::CommandCode,
            ProviderId::Accounts,
            ProviderId::LocalAi,
        ] {
            assert_eq!(route(provider, None).api, "openai-completions", "{provider:?}");
        }
        assert_eq!(route(ProviderId::LocalAi, Some("  ")).base_url, "http://127.0.0.1:8321/v1");
    }

    #[test]
    fn the_run_command_carries_no_credential_and_is_one_line() {
        let tools = tools();
        let line = run_command(&input(&tools, ProviderId::OpenRouter, None));
        assert!(line.ends_with('\n') && line.matches('\n').count() == 1);
        let value: Value = serde_json::from_str(line.trim_end()).unwrap();
        assert_eq!(value["type"], "run");
        assert_eq!(value["provider"]["api"], "openai-completions");
        assert_eq!(value["provider"]["baseUrl"], "https://openrouter.ai/api/v1");
        assert_eq!(value["provider"]["contextWindow"], 128_000);
        assert_eq!(value["tools"][0]["readOnly"], true);
        assert_eq!(value["instructions"], "be brief");
        assert!(!line.to_ascii_lowercase().contains("apikey"));
    }

    #[test]
    fn optional_fields_are_omitted_and_turns_are_at_least_one() {
        let mut run = input(&[], ProviderId::LocalAi, None);
        run.instructions = "  ";
        run.context_window = None;
        run.max_tokens = Some(0);
        run.max_turns = 0;
        let value: Value = serde_json::from_str(run_command(&run).trim_end()).unwrap();
        assert!(value.get("instructions").is_none());
        assert!(value["provider"].get("contextWindow").is_none());
        assert!(value["provider"].get("maxTokens").is_none());
        assert_eq!(value["maxTurns"], 1);
    }

    #[test]
    fn commands_keep_u2028_inside_the_json_line() {
        let line = tool_result_command("call_1", true, "a\u{2028}b\nc");
        assert_eq!(line.matches('\n').count(), 1, "an embedded newline must be escaped");
        let value: Value = serde_json::from_str(line.trim_end()).unwrap();
        assert_eq!(value["content"], "a\u{2028}b\nc");
        assert_eq!(value["isError"], true);
        assert_eq!(serde_json::from_str::<Value>(abort_command().trim_end()).unwrap()["type"], "abort");
    }

    #[test]
    fn translates_every_sidecar_message() {
        assert_eq!(parse(&json!({"type":"ready","protocol":1})), Some(HarnessAction::Ready));
        assert!(matches!(parse(&json!({"type":"ready","protocol":99})), Some(HarnessAction::Error(_))));
        assert_eq!(parse(&json!({"type":"text","delta":"hi"})), Some(HarnessAction::Text("hi".into())));
        assert_eq!(parse(&json!({"type":"text","delta":""})), None);
        assert_eq!(
            parse(&json!({"type":"tool_start","callId":"c1","name":"plan_set"})),
            Some(HarnessAction::ToolStart { id: "c1".into(), name: "plan_set".into() })
        );
        assert_eq!(
            parse(&json!({"type":"tool_end","callId":"c1","name":"plan_set","isError":true,"output":"no"})),
            Some(HarnessAction::ToolEnd {
                id: "c1".into(),
                name: "plan_set".into(),
                is_error: true,
                output: "no".into()
            })
        );
        assert_eq!(
            parse(&json!({"type":"host_tool","callId":"c2","name":"read_file","args":{"path":"a"}})),
            Some(HarnessAction::HostTool { id: "c2".into(), name: "read_file".into(), args: json!({"path":"a"}) })
        );
        // Arguments that are not an object become an empty one rather than reaching a tool as-is.
        assert!(matches!(
            parse(&json!({"type":"host_tool","callId":"c2","name":"x","args":"oops"})),
            Some(HarnessAction::HostTool { args, .. }) if args == json!({})
        ));
        assert_eq!(
            parse(&json!({"type":"usage","input":10,"output":5})),
            Some(HarnessAction::Usage { input: 10, output: 5 })
        );
        assert_eq!(
            parse(&json!({"type":"done","status":"done","answer":"ok"})),
            Some(HarnessAction::Done { status: Answer::Done, answer: "ok".into(), reason: None, detail: None })
        );
        assert!(matches!(
            parse(&json!({"type":"done","status":"unanswered","answer":"","reason":"turn_limit"})),
            Some(HarnessAction::Done { status: Answer::Unanswered, reason: Some(r), .. }) if r == "turn_limit"
        ));
        assert_eq!(parse(&json!({"type":"error","message":"boom"})), Some(HarnessAction::Error("boom".into())));
    }

    #[test]
    fn ignores_unknown_and_malformed_records() {
        assert_eq!(parse(&json!({"type":"future_thing"})), None);
        assert_eq!(parse(&json!({"nope":1})), None);
        assert_eq!(parse(&json!({"type":"tool_start","name":"x"})), None);
        assert_eq!(parse(&json!("string")), None);
    }

    #[test]
    fn the_answer_is_only_used_when_nothing_was_streamed() {
        assert_eq!(answer_if_nothing_streamed(false, "Hello"), Some("Hello"));
        assert_eq!(answer_if_nothing_streamed(true, "Hello"), None);
        assert_eq!(answer_if_nothing_streamed(false, "  "), None);
    }
}
