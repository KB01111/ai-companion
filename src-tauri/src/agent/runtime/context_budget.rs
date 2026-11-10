//! Local estimates and request-only trimming. Stored and Rig canonical history stay intact.
use rig_core::message::{Message, UserContent};

/// Byte-level tokenizers cannot produce more text tokens than UTF-8 bytes.
/// Never apply prose ratios to variable input (including code, IDs and tool results).
pub fn estimate(text: &str) -> u64 {
    text.len() as u64
}

/// Only app-owned, fixed prose/schema definitions use this compact overhead estimate.
/// Variable content uses the byte bound above; framing and 25% margin remain additional.
pub fn static_tokens(text: &str) -> u64 {
    (text.len() as u64).div_ceil(3)
}

fn reference() -> &'static serde_json::Value {
    static REFERENCE: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
    REFERENCE.get_or_init(|| {
        serde_json::from_str(include_str!("../../../../src/copilot/context-budget-reference.json"))
            .expect("app-owned context reference is valid JSON")
    })
}

pub fn frontend_tokens(spec: &super::frontend::FrontendToolSpec) -> u64 {
    let value = serde_json::json!({"name":spec.name,"description":spec.description,"parameters":spec.parameters});
    let text = value.to_string();
    if reference()["tools"].as_array().expect("reference tools").contains(&value) {
        static_tokens(&text) + 16
    } else {
        estimate(&text) + 16
    }
}

pub fn system_tokens(custom: Option<&str>, workspace: Option<&str>, tools_enabled: bool) -> u64 {
    let base = super::history::system_prompt(None, workspace.map(|_| ""), tools_enabled);
    static_tokens(&base)
        + estimate(custom.unwrap_or_default())
        + estimate(workspace.unwrap_or_default())
        + if custom.is_some_and(|s| !s.trim().is_empty()) { 16 } else { 0 }
}

pub fn app_section_tokens(section: &str) -> u64 {
    use super::frontend::{CONTEXT_PREFIX, TOOLS_PREFIX, TOOLS_SUFFIX};
    if let Some(data) = section.strip_prefix(CONTEXT_PREFIX) {
        let facts = data
            .lines()
            .map(|line| {
                for fact in reference()["context"].as_array().expect("reference context") {
                    let prefix = format!("- {}: ", fact["description"].as_str().expect("fact description"));
                    if let Some(value) = line.strip_prefix(&prefix) {
                        return static_tokens(&prefix) + estimate(value);
                    }
                }
                estimate(line)
            })
            .sum::<u64>();
        static_tokens(CONTEXT_PREFIX) + facts + data.lines().count().saturating_sub(1) as u64
    } else if let Some(data) = section.strip_prefix(TOOLS_PREFIX).and_then(|s| s.strip_suffix(TOOLS_SUFFIX)) {
        static_tokens(TOOLS_PREFIX) + estimate(data) + static_tokens(TOOLS_SUFFIX)
    } else {
        estimate(section)
    }
}

fn mini_image_tokens(image: &rig_core::message::Image) -> u64 {
    use rig_core::message::DocumentSourceKind;
    let DocumentSourceKind::Base64(encoded) = &image.data else {
        return 100_000;
    };
    image_tokens_for_encoded(encoded, "gpt-4o-mini")
}

/// Shared media reserve for host-materialized images, excluding base64 prose.
pub(crate) fn image_tokens_for_encoded(encoded: &str, model: &str) -> u64 {
    use base64::Engine;
    if !model.contains("gpt-4o-mini") {
        return 8192;
    }
    // Header-only inspection: bounded allocation, no pixel decoding. Unrecognized/oversized
    // inputs keep the prior blanket reserve. The materializer still enforces all media bounds.
    let end = encoded.len().min(64 * 1024) / 4 * 4;
    let Some((width, height)) = base64::engine::general_purpose::STANDARD
        .decode(&encoded[..end])
        .ok()
        .and_then(|bytes| image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok())
        .and_then(|reader| reader.into_dimensions().ok())
    else {
        return 100_000;
    };
    if width == 0 || height == 0 || width > 2048 || height > 2048 {
        return 100_000;
    }
    let (mut width, mut height) = (u64::from(width), u64::from(height));
    let shortest = width.min(height);
    if shortest > 768 {
        width = (width * 768).div_ceil(shortest);
        height = (height * 768).div_ceil(shortest);
    }
    // Official gpt-4o-mini high/auto tariff:2833 base +5667 per512px tile. Round dimensions
    // upward conservatively; the common25% margin, framing and output reserve remain separate.
    2833 + 5667 * width.div_ceil(512) * height.div_ceil(512)
}

fn message_tokens(message: &Message, model: &str) -> Result<u64, String> {
    // Media is provider input, not base64 prose. Images are bounded/resized by the history
    // materializer to at most 2048px/side; reserve 8192 tokens per image in addition to
    // framing and the 25% margin. gpt-4o-mini uses a separate, much larger image tariff.
    // Keep serialized byte bounds for all text and tool results (including tool JSON).
    // Typed audio reaches this estimator only after the runtime verifies its native route contract.
    Ok(match message {
        Message::User { content } => {
            content
                .iter()
                .map(|part| {
                    Ok(match part {
                        UserContent::Image(image) => {
                            if model.contains("gpt-4o-mini") {
                                mini_image_tokens(image)
                            } else {
                                8192
                            }
                        }
                        UserContent::Audio(audio) => crate::audio_input::tokens(audio).map_err(|e| e.to_string())?,
                        _ => estimate(&serde_json::to_string(part).expect("Rig content serializes")) + 12,
                    })
                })
                .collect::<Result<Vec<u64>, String>>()?
                .iter()
                .sum::<u64>()
                + 12
        }
        _ => estimate(&serde_json::to_string(message).expect("Rig messages serialize")) + 12,
    })
}

pub fn capacity(explicit: Option<u32>, metadata: Option<u32>) -> (u64, bool) {
    let known = explicit.or(metadata).filter(|v| *v > 0);
    (u64::from(known.unwrap_or(4096)), known.is_none())
}

pub fn bounded(
    history: &[Message],
    prompt: &Message,
    original: usize,
    fixed: u64,
    capacity: u64,
    output: u64,
) -> Result<(Vec<Message>, usize, u64), String> {
    bounded_for_model(history, prompt, original, fixed, capacity, output, "")
}

pub fn bounded_for_model(
    history: &[Message],
    prompt: &Message,
    original: usize,
    fixed: u64,
    capacity: u64,
    output: u64,
    model: &str,
) -> Result<(Vec<Message>, usize, u64), String> {
    // The original history length is fixed at run start. Later User(ToolResult) messages
    // belong to the current request and can never become removable old turns.
    let original = original.min(history.len());
    let mut starts = vec![0];
    starts.extend((1..original).filter(|&i| matches!(&history[i], Message::User { content } if content.iter().any(|c| !matches!(c, UserContent::ToolResult(_))))));
    if original > 0 {
        starts.push(original);
    }
    let history_tokens = history.iter().map(|m| message_tokens(m, model)).collect::<Result<Vec<_>, _>>()?;
    let mut input = fixed + message_tokens(prompt, model)? + history_tokens.iter().sum::<u64>();
    let mut previous = 0;
    for start in starts {
        input -= history_tokens[previous..start].iter().sum::<u64>();
        previous = start;
        let total = input.saturating_add(input.div_ceil(4)).saturating_add(128).saturating_add(output);
        if total <= capacity {
            return Ok((history[start..].to_vec(), start, total));
        }
    }
    Err(format!("The current request and its tool results exceed the {capacity}-token context window (including {output} output tokens). Shorten the request or app context, reduce max output tokens, or set a larger supported context window in model Parameters."))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn valid_ten_second_imported_audio_uses_calibrated_media_tokens_with_text_bounds() {
        use base64::Engine;
        use rig_core::message::{Audio, AudioMediaType, DocumentSourceKind};
        let wav = crate::media_audio::wav(&vec![0; 240_000]);
        assert_eq!(wav.len(), 480_044);
        let encoded = base64::engine::general_purpose::STANDARD.encode(&wav);
        assert_eq!(encoded.len(), 640_060);
        let mut content = vec![UserContent::Audio(Audio {
            data: DocumentSourceKind::Base64(encoded),
            media_type: Some(AudioMediaType::WAV),
        })];
        let prompt = Message::User { content: content.clone() };
        let (_, _, tokens) = bounded_for_model(&[], &prompt, 0, 100, 128_000, 1024, "gpt-audio-1.5").unwrap();
        assert!(tokens < 2_000, "10s audio is100 input tokens plus normal overhead/output, got {tokens}");
        assert_eq!(capacity(None, None), (4096, true));
        content.push(UserContent::text("aZ9_Q2x7".repeat(20_000)));
        assert!(bounded_for_model(&[], &Message::User { content }, 0, 100, 128_000, 1024, "gpt-audio-1.5").is_err());
    }
    #[test]
    fn ordinary_typed_image_is_budgeted_as_media_instead_of_base64_text() {
        use rig_core::message::{DocumentSourceKind, Image, ImageMediaType};
        let prompt = Message::User {
            content: vec![UserContent::Image(Image {
                data: DocumentSourceKind::Base64("A".repeat(400_000)),
                media_type: Some(ImageMediaType::PNG),
                ..Default::default()
            })],
        };
        assert!(bounded(&[], &prompt, 0, 100, 16_384, 1024).is_ok());
        // Text/tool byte bounds remain intact even in a mixed media request.
        let Message::User { mut content } = prompt else { unreachable!() };
        content.push(UserContent::text("x".repeat(20_000)));
        assert!(bounded(&[], &Message::User { content }, 0, 100, 16_384, 1024).is_err());
    }
    #[test]
    fn variable_text_is_bounded_by_utf8_bytes_even_near_capacity() {
        for text in
            ["aZ9_Q2x7".repeat(438), "fn dense_identifier42(x:u64)->u64{x^0xDEADBEEF}".repeat(70), "界😀é".repeat(350)]
        {
            assert!(estimate(&text) >= text.len() as u64);
            // Content plus output alone exceeds this window, before protocol overhead.
            let capacity = text.len() as u64 + 1024 - 1;
            assert!(bounded(&[], &Message::user(text), 0, 0, capacity, 1024).is_err());
        }
    }

    #[test]
    fn custom_instructions_and_frontend_schema_strings_keep_the_byte_bound() {
        let dense = "aZ9_Q2x7".repeat(438);
        let base = system_tokens(None, Some(""), true);
        assert!(system_tokens(Some(&dense), Some(&dense), true) >= base + 2 * dense.len() as u64);
        let reference: serde_json::Value =
            serde_json::from_str(include_str!("../../../../src/copilot/context-budget-reference.json")).unwrap();
        for field in ["description", "parameters"] {
            let mut value = reference["tools"][0].clone();
            // Even an otherwise built-in tool loses its compact allowance when changed.
            if field == "description" {
                value["description"] = serde_json::json!(dense);
            } else {
                value["parameters"]["description"] = serde_json::json!(dense);
            }
            let spec: super::super::frontend::FrontendToolSpec = serde_json::from_value(value.clone()).unwrap();
            assert!(frontend_tokens(&spec) >= value.to_string().len() as u64);
        }
        let context = super::super::frontend::context_prompt(&[super::super::frontend::ContextItem {
            description: dense.clone(),
            value: dense.clone(),
        }])
        .unwrap();
        // The renderer limits descriptions/values to 120/600 characters.
        assert!(app_section_tokens(&context) >= 720);
        let context = super::super::frontend::context_prompt(&[super::super::frontend::ContextItem {
            description: "Title of the current conversation".into(),
            value: dense,
        }])
        .unwrap();
        assert!(app_section_tokens(&context) >= 600, "known labels must never discount variable values");
    }

    #[test]
    fn dense_current_tool_result_cannot_fit_below_its_byte_bound() {
        use rig_core::message::{ToolCall, ToolFunction, ToolName, ToolResultContent};
        let dense = "aZ9_Q2x7".repeat(438);
        let call = ToolCall::from_wire(
            "call1",
            ToolFunction::new(ToolName::new("read_text_file").unwrap(), serde_json::json!({})),
        );
        let result = Message::tool_results(vec![call.result(vec![ToolResultContent::text(&dense)])]);
        assert!(bounded(&[], &result, 0, 0, dense.len() as u64 + 1023, 1024).is_err());
    }

    #[test]
    fn omits_complete_old_turns_without_mutating_history() {
        let history = vec![
            Message::user("old".repeat(4000)),
            Message::assistant("answer"),
            Message::user("recent"),
            Message::assistant("answer"),
        ];
        let (sent, omitted, total) = bounded(&history, &Message::user("current"), 4, 100, 4096, 1024).unwrap();
        assert_eq!(omitted, 2);
        assert_eq!(sent, history[2..]);
        assert_eq!(history.len(), 4);
        assert!(total <= 4096);
    }
    #[test]
    fn rejects_oversize_unicode_current_request() {
        assert!(bounded(&[], &Message::user("界😀".repeat(4000)), 0, 100, 4096, 1024)
            .unwrap_err()
            .contains("context window"));
    }
    #[test]
    fn never_trims_current_request_on_later_rounds() {
        let history = vec![
            Message::user("old".repeat(4000)),
            Message::assistant("done"),
            Message::user("current".repeat(4000)),
            Message::assistant("tool call"),
        ];
        assert!(bounded(&history, &Message::user("tool result"), 2, 100, 4096, 1024).is_err());
    }
    #[test]
    fn capacity_precedence_and_unknown_fallback() {
        assert_eq!(capacity(Some(8192), Some(32768)), (8192, false));
        assert_eq!(capacity(None, Some(32768)), (32768, false));
        assert_eq!(capacity(None, None), (4096, true));
    }
    #[test]
    fn fallback_fits_normal_request_with_all_native_tool_schemas() {
        use crate::agent::tools::{
            sandbox::{SandboxPrefs, SandboxTool, UnavailableBackend},
            ToolRegistry,
        };
        use std::sync::Arc;
        let tools = ToolRegistry::builtin()
            .with(Arc::new(crate::agent::tools::memory::ProposeMemory::new(
                crate::storage::Db::open_in_memory().unwrap(),
                "c".into(),
                "u".into(),
            )))
            .with(Arc::new(SandboxTool::new(
                Arc::new(UnavailableBackend),
                Arc::new(|| SandboxPrefs {
                    enabled: true,
                    backend: crate::settings::SandboxBackendChoice::ProcessContainer,
                }),
                std::env::temp_dir(),
            )));
        let definitions = tools
            .all()
            .iter()
            .map(|t| {
                let s = t.spec();
                static_tokens(
                    &serde_json::json!({"name":s.name,"description":s.description,"parameters":s.input_schema})
                        .to_string(),
                ) + 16
            })
            .sum::<u64>();
        let extras: serde_json::Value =
            serde_json::from_str(include_str!("../../../../src/copilot/context-budget-reference.json")).unwrap();
        let frontend: Vec<super::super::frontend::FrontendToolSpec> =
            serde_json::from_value(extras["tools"].clone()).unwrap();
        let mut context: Vec<super::super::frontend::ContextItem> =
            serde_json::from_value(extras["context"].clone()).unwrap();
        context[2].value =
            "Investigate normal model context budgeting for desktop tools now".chars().take(60).collect();
        assert_eq!(context[2].value.len(), 60);
        let workspace =
            format!("C:\\Users\\kevin\\.codex\\worktrees\\production-release\\KB-LLM\\{}", "workspace\\".repeat(5));
        assert!(workspace.len() >= 100);
        let prompt = "Please read the project README and explain how the desktop application handles messages and local tools. Include the main safety checks and useful next steps now.";
        assert!(prompt.len() >= 160);
        let definitions = definitions + frontend.iter().map(frontend_tokens).sum::<u64>();
        let system = system_tokens(None, Some(&workspace), true)
            + app_section_tokens(&super::super::frontend::context_prompt(&context).unwrap())
            + app_section_tokens(&super::super::frontend::tools_prompt(&frontend).unwrap())
            + 4; // The runtime inserts two newlines before each app section.
        let (_, _, total) = bounded(&[], &Message::user(prompt), 0, system + definitions, 4096, 1024).unwrap();
        assert!(total <= 4096);
    }
    #[test]
    fn old_tool_exchanges_are_indivisible_and_current_results_cannot_be_trimmed() {
        use rig_core::message::{
            AssistantContent, AssistantMessage, ToolCall, ToolFunction, ToolName, ToolResultContent,
        };
        let call = ToolCall::from_wire(
            "call1",
            ToolFunction::new(ToolName::new("read_text_file").unwrap(), serde_json::json!({})),
        );
        let assistant = Message::Assistant(AssistantMessage::new(vec![AssistantContent::ToolCall(call.clone())]));
        let result = Message::tool_results(vec![call.result(vec![ToolResultContent::text("x".repeat(12000))])]);
        let old = vec![Message::user("old request"), assistant.clone(), result.clone(), Message::assistant("done")];
        let (sent, omitted, _) = bounded(&old, &Message::user("new request"), 4, 100, 4096, 1024).unwrap();
        assert!(sent.is_empty());
        assert_eq!(omitted, 4);
        let mut later = old.clone();
        later.extend([Message::user("current request"), assistant]);
        assert!(bounded(&later, &result, 4, 100, 4096, 1024).is_err());
    }
}
