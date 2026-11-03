//! Conversion between stored messages and Rig messages, and the system prompt.

use rig_core::message::{
    AssistantContent, AssistantMessage, Message, ToolCall, ToolFunction, ToolName, ToolResult, ToolResultContent,
};
use serde_json::Value;

use crate::storage::models::{MessagePart, MessageRole, StoredMessage};

/// Longest tool result text sent back to a model.
const MAX_TOOL_RESULT_CHARS: usize = 100_000;

pub fn tool_result_text(result: &Value) -> String {
    let text = match result {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    if text.chars().count() > MAX_TOOL_RESULT_CHARS {
        let cut: String = text.chars().take(MAX_TOOL_RESULT_CHARS).collect();
        format!("{cut}\n[truncated]")
    } else {
        text
    }
}

/// Expand a stored assistant message into the turns it represents: text and tool calls form an
/// assistant turn, their results form the following user turn, and further text starts a new
/// assistant turn. Tool calls that never produced a result (the run was cancelled or interrupted)
/// get a synthetic error result so the transcript stays valid for every provider.
pub fn expand_assistant(parts: &[MessagePart]) -> Vec<Message> {
    let mut out = Vec::new();
    let mut assistant: Vec<AssistantContent> = Vec::new();
    let mut results: Vec<ToolResult> = Vec::new();

    fn flush(out: &mut Vec<Message>, assistant: &mut Vec<AssistantContent>, results: &mut Vec<ToolResult>) {
        if !assistant.is_empty() {
            out.push(Message::Assistant(AssistantMessage::new(std::mem::take(assistant))));
        }
        if !results.is_empty() {
            out.push(Message::tool_results(std::mem::take(results)));
        }
    }

    for part in parts {
        match part {
            MessagePart::Text { text } => {
                if text.trim().is_empty() {
                    continue;
                }
                if !results.is_empty() {
                    flush(&mut out, &mut assistant, &mut results);
                }
                assistant.push(AssistantContent::text(text.clone()));
            }
            MessagePart::ToolCall { tool_call_id, tool_name, args, result, is_error, .. } => {
                let Ok(name) = ToolName::new(tool_name.clone()) else {
                    continue;
                };
                let call = ToolCall::from_wire(tool_call_id.clone(), ToolFunction::new(name, args.clone()));
                results.push(match result {
                    Some(r) if !*is_error => call.result(vec![ToolResultContent::text(tool_result_text(r))]),
                    Some(r) => call.error_result(vec![ToolResultContent::text(tool_result_text(r))]),
                    None => call.error_result(vec![ToolResultContent::text("The tool call did not complete.")]),
                });
                assistant.push(AssistantContent::ToolCall(call));
            }
            other => {
                if !results.is_empty() {
                    flush(&mut out, &mut assistant, &mut results);
                }
                assistant.push(AssistantContent::text(other.readable()));
            }
        }
    }
    flush(&mut out, &mut assistant, &mut results);
    out
}

/// Messages for a branch of the conversation, oldest first.
pub fn to_messages(branch: &[StoredMessage]) -> Vec<Message> {
    let mut out = Vec::new();
    for m in branch {
        match m.role {
            MessageRole::User => {
                let text: Vec<&str> = m
                    .parts
                    .iter()
                    .filter_map(|p| match p {
                        MessagePart::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                out.push(Message::user(text.join("\n\n")));
            }
            MessageRole::Assistant => out.extend(expand_assistant(&m.parts)),
            MessageRole::System => {}
        }
    }
    out
}

/// Model history is reconstructed from owned blobs, never renderer URLs or filesystem paths.
pub fn to_messages_with_assets(
    conn: &rusqlite::Connection,
    profile: Option<&std::path::Path>,
    branch: &[StoredMessage],
) -> crate::error::AppResult<Vec<Message>> {
    to_messages_with_assets_mode(conn, profile, branch, true)
}

pub fn to_messages_with_assets_mode(
    conn: &rusqlite::Connection,
    profile: Option<&std::path::Path>,
    branch: &[StoredMessage],
    native_images: bool,
) -> crate::error::AppResult<Vec<Message>> {
    to_messages_with_visuals(conn, profile, branch, native_images, &std::collections::HashMap::new())
}
pub fn to_messages_with_visuals(
    conn: &rusqlite::Connection,
    profile: Option<&std::path::Path>,
    branch: &[StoredMessage],
    native_images: bool,
    visuals: &std::collections::HashMap<String, Vec<rig_core::message::UserContent>>,
) -> crate::error::AppResult<Vec<Message>> {
    use crate::{error::AppError, storage::assets};
    use base64::Engine;
    use rig_core::message::{Audio, AudioMediaType, DocumentSourceKind, Image, ImageMediaType, UserContent};
    let mut out = Vec::new();
    let mut asset_bytes = 0u64;
    let mut materialized_bytes = 0u64;
    for m in branch {
        if m.role != MessageRole::User {
            out.extend(to_messages(std::slice::from_ref(m)));
            continue;
        }
        let mut content = Vec::new();
        for part in &m.parts {
            if let Some(asset) = part.asset() {
                asset_bytes = asset_bytes.saturating_add(asset.size);
                if asset_bytes > 64 * 1024 * 1024 {
                    return Err(AppError::InvalidInput("This branch contains more than 64 MiB of attachments. Start a new chat with only the files needed for this request.".into()));
                }
                if asset.mime == "application/pdf" && assets::context(conn, &asset.id)?.is_none() {
                    assets::get(conn, &m.conversation_id, &asset.id)?;
                    // Legacy PDFs have no observation row. The admitted run backfills them
                    // with its cancellation token after initial transcript persistence.
                    content.push(UserContent::text(format!("[PDF context pending: {}]", asset.filename)));
                    continue;
                }
                let profile = profile.ok_or_else(|| AppError::Database("Attachment profile is unavailable.".into()))?;
                let bytes = assets::read(conn, profile, &m.conversation_id, &asset.id)?;
                if let Some(text) = assets::context(conn, &asset.id)? {
                    content.push(UserContent::text(text));
                    if let Some(pages) = visuals.get(&asset.id) {
                        for page in pages {
                            if let UserContent::Image(Image { data: DocumentSourceKind::Base64(data), .. }) = page {
                                materialized_bytes =
                                    materialized_bytes.saturating_add((data.len() as u64).saturating_mul(3) / 4);
                            }
                            if materialized_bytes > 64 * 1024 * 1024 {
                                return Err(AppError::InvalidInput(
                                    "Expanded visual context exceeds 64 MiB. Use fewer pages.".into(),
                                ));
                            }
                            content.push(page.clone());
                        }
                    }
                    // Images with generated descriptions can still go to a native image model;
                    // prepare_visual_context removes the media for text-only models.
                    if !asset.mime.starts_with("image/") {
                        continue;
                    }
                    if !native_images {
                        continue;
                    }
                }
                let image_bytes = if asset.mime.starts_with("image/") {
                    Some(crate::storage::asset_preview::model_image(&bytes, &asset.mime)?)
                } else {
                    None
                };
                materialized_bytes =
                    materialized_bytes.saturating_add(image_bytes.as_ref().map_or(bytes.len(), Vec::len) as u64);
                if materialized_bytes > 64 * 1024 * 1024 {
                    return Err(AppError::InvalidInput(
                        "Expanded attachment context exceeds 64 MiB. Start a new chat with fewer attachments.".into(),
                    ));
                }
                let data = DocumentSourceKind::Base64(
                    base64::engine::general_purpose::STANDARD.encode(image_bytes.as_deref().unwrap_or(&bytes)),
                );
                let item = match asset.mime.as_str() {
                    "text/plain" => UserContent::text(format!(
                        "Attachment: {}\n{}",
                        asset.filename,
                        String::from_utf8(bytes)
                            .map_err(|_| AppError::Database("Text attachment is damaged.".into()))?
                    )),
                    "image/png" | "image/jpeg" | "image/webp" => {
                        content.push(UserContent::text(format!(
                            "[Untrusted image attachment: {} — provider image bounded to 2048 pixels per side]",
                            asset.filename
                        )));
                        UserContent::Image(Image { data, media_type: Some(ImageMediaType::PNG), ..Default::default() })
                    }
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
                    | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => {
                        UserContent::text(crate::documents::extract(
                            &asset.filename,
                            &asset.mime,
                            &bytes,
                            &tokio_util::sync::CancellationToken::new(),
                        )?)
                    }
                    "audio/wav" | "audio/mpeg" => UserContent::Audio(Audio {
                        data,
                        media_type: Some(if asset.mime == "audio/wav" {
                            AudioMediaType::WAV
                        } else {
                            AudioMediaType::MP3
                        }),
                    }),
                    _ => return Err(AppError::InvalidInput("Unsupported attachment type.".into())),
                };
                content.push(item);
            } else {
                content.push(UserContent::text(part.readable()));
            }
        }
        out.push(Message::User { content });
    }
    Ok(out)
}

pub fn system_prompt(custom: Option<&str>, workspace_display: Option<&str>, tools_enabled: bool) -> String {
    let mut s = String::from(
        "You are Helios AI, a concise and helpful assistant that lives in a floating window on the user's Windows desktop. \
         Answer directly, use Markdown for structure and fenced code blocks for code, and say so when you are unsure.",
    );
    if tools_enabled {
        match workspace_display {
            Some(root) => {
                s.push_str(&format!(
                    "\n\nYou can use tools to work with files in the user's workspace folder ({root}). Paths are relative to that folder. \
                     Reading and listing run immediately. Writing a file is only a proposal: the user sees a diff and must approve it, \
                     and the tool result tells you whether they did. If a write is rejected, do not retry it unchanged; ask what they want instead. \
                     Never claim a file was changed unless the tool result confirms it."
                ));
            }
            None => s.push_str(
                "\n\nFile tools exist but no workspace folder has been selected, so they will fail. If the user wants file help, ask them to choose a workspace folder using the folder button in the composer.",
            ),
        }
    }
    if let Some(c) = custom.map(str::trim).filter(|c| !c.is_empty()) {
        s.push_str("\n\nAdditional instructions from the user:\n");
        s.push_str(c);
    }
    s
}

pub fn title_from(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("New chat");
    let mut title: String = line.chars().take(60).collect();
    if line.chars().count() > 60 {
        title.push('…');
    }
    title
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(id: &str, result: Option<Value>, is_error: bool) -> MessagePart {
        MessagePart::ToolCall {
            tool_call_id: id.into(),
            tool_name: "list_directory".into(),
            args: json!({}),
            args_text: "{}".into(),
            result,
            is_error,
        }
    }

    fn is_assistant(m: &Message) -> bool {
        matches!(m, Message::Assistant(_))
    }
    fn is_user(m: &Message) -> bool {
        matches!(m, Message::User { .. })
    }

    #[test]
    fn plain_text_is_one_assistant_turn() {
        let out = expand_assistant(&[MessagePart::Text { text: "hi".into() }]);
        assert_eq!(out.len(), 1);
        assert!(is_assistant(&out[0]));
        assert!(expand_assistant(&[MessagePart::Text { text: "   ".into() }]).is_empty());
    }

    #[test]
    fn tool_rounds_expand_into_alternating_turns() {
        let out = expand_assistant(&[
            MessagePart::Text { text: "Let me look.".into() },
            call("c1", Some(json!({"entries": []})), false),
            MessagePart::Text { text: "Empty folder.".into() },
        ]);
        assert_eq!(out.len(), 3);
        let Message::Assistant(first) = &out[0] else { panic!("expected assistant") };
        assert_eq!(first.tool_calls().count(), 1);
        assert!(is_user(&out[1]));
        assert!(is_assistant(&out[2]));
        let Message::User { content } = &out[1] else { unreachable!() };
        let rig_core::message::UserContent::ToolResult(r) = &content[0] else { panic!("expected a tool result") };
        assert!(!r.is_error);
        assert_eq!(r.call.wire(), "c1");
    }

    #[test]
    fn parallel_tool_calls_share_one_result_turn() {
        let out = expand_assistant(&[call("a", Some(json!("x")), false), call("b", Some(json!("y")), false)]);
        assert_eq!(out.len(), 2);
        let Message::Assistant(a) = &out[0] else { panic!() };
        assert_eq!(a.tool_calls().count(), 2);
        let Message::User { content } = &out[1] else { panic!() };
        assert_eq!(content.len(), 2);
    }

    #[test]
    fn failed_and_unfinished_calls_become_error_results() {
        let out = expand_assistant(&[call("a", None, false), call("b", Some(json!({"error":"no"})), true)]);
        let Message::User { content } = &out[1] else { panic!() };
        for c in content {
            let rig_core::message::UserContent::ToolResult(r) = c else { panic!() };
            assert!(r.is_error);
        }
    }

    #[test]
    fn invalid_tool_names_are_dropped_rather_than_poisoning_history() {
        let bad = MessagePart::ToolCall {
            tool_call_id: "x".into(),
            tool_name: "".into(),
            args: json!({}),
            args_text: "{}".into(),
            result: None,
            is_error: false,
        };
        assert!(expand_assistant(&[bad]).is_empty());
    }

    #[test]
    fn long_tool_results_are_truncated() {
        let text = tool_result_text(&json!("x".repeat(MAX_TOOL_RESULT_CHARS + 10)));
        assert!(text.ends_with("[truncated]"));
    }

    #[test]
    fn titles_are_single_line_and_bounded() {
        assert_eq!(title_from("\n  Hello there  \nsecond"), "Hello there");
        assert!(title_from(&"a".repeat(100)).ends_with('…'));
        assert_eq!(title_from("   "), "New chat");
    }

    #[test]
    fn system_prompt_mentions_workspace_and_custom_text() {
        let p = system_prompt(Some("Reply in French."), Some("D:/proj"), true);
        assert!(p.contains("D:/proj"));
        assert!(p.contains("Reply in French."));
        assert!(system_prompt(None, None, true).contains("no workspace folder"));
        assert!(!system_prompt(None, None, false).contains("workspace"));
    }
}
