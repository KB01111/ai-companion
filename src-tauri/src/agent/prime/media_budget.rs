//! Typed media costs and serialized memory bounds are separate admission limits.
use crate::error::{AppError, AppResult};
use base64::Engine;
use pa_agent::{
    stream::LlmContext,
    types::{ImageContent, Message, ToolResultContent, UserContent, UserPart},
};
use std::io::{self, Write};

const MAX_CONTEXT_BYTES: u64 = 96 * 1024 * 1024;
const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;
const MAX_MEDIA_BYTES: u64 = 64 * 1024 * 1024;

struct ByteBound(u64);
impl Write for ByteBound {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let size = self
            .0
            .checked_add(bytes.len() as u64)
            .filter(|size| *size <= MAX_CONTEXT_BYTES)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Prime context byte limit exceeded"))?;
        self.0 = size;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn bad() -> AppError {
    AppError::InvalidInput("Prime media is malformed or exceeds the owned limits (2048 pixels per image side, 32 MiB per image, 25 MB per audio file, 128 attachments and 64 MiB total).".into())
}

fn image_bytes(image: &ImageContent) -> AppResult<u64> {
    let data = image.data.as_bytes();
    // Base64 contains no JSON escapes. Validate that fact before subtracting
    // encoded bytes from the serialized text bound; arbitrary JSON/text never
    // receives this exemption. Only a bounded prefix is decoded for dimensions.
    if data.is_empty()
        || !data.len().is_multiple_of(4)
        || data.len() > MAX_IMAGE_BYTES.div_ceil(3) * 4
        || !matches!(image.mime_type.as_str(), "image/png" | "image/jpeg" | "image/webp" | "image/gif")
    {
        return Err(bad());
    }
    let padding = data.iter().rev().take_while(|byte| **byte == b'=').count();
    if padding > 2
        || !data[..data.len() - padding].iter().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/'))
    {
        return Err(bad());
    }
    base64::engine::general_purpose::STANDARD.decode(&data[data.len() - 4..]).map_err(|_| bad())?;
    let size = (data.len() / 4 * 3 - padding) as u64;
    if size > MAX_IMAGE_BYTES as u64 {
        return Err(bad());
    }
    let prefix = data.len().min(64 * 1024) / 4 * 4;
    let header = base64::engine::general_purpose::STANDARD.decode(&data[..prefix]).map_err(|_| bad())?;
    let dimensions = image::ImageReader::new(io::Cursor::new(header))
        .with_guessed_format()
        .map_err(|_| bad())?
        .into_dimensions()
        .map_err(|_| bad())?;
    if dimensions.0 == 0 || dimensions.1 == 0 || dimensions.0 > 2048 || dimensions.1 > 2048 {
        return Err(bad());
    }
    Ok(size)
}

#[derive(Default)]
struct MediaCost {
    encoded: u64,
    decoded: u64,
    tokens: u64,
    count: usize,
}
impl MediaCost {
    fn add(&mut self, encoded: usize, decoded: u64, tokens: u64) -> AppResult<u64> {
        self.count += 1;
        self.decoded = self.decoded.saturating_add(decoded);
        if self.count > 128 || self.decoded > MAX_MEDIA_BYTES {
            return Err(bad());
        }
        self.encoded = self.encoded.saturating_add(encoded as u64);
        self.tokens = self.tokens.saturating_add(tokens);
        Ok(tokens)
    }
    fn image(&mut self, image: &ImageContent, model: &str) -> AppResult<u64> {
        self.add(
            image.data.len(),
            image_bytes(image)?,
            crate::agent::runtime::context_budget::image_tokens_for_encoded(&image.data, model),
        )
    }
    fn audio(&mut self, audio: &pa_agent::types::AudioContent) -> AppResult<u64> {
        let (tokens, decoded) = crate::audio_input::encoded_tokens(&audio.data, &audio.mime_type)?;
        self.add(audio.data.len(), decoded, tokens)
    }
}

/// Compaction hints are inert planning metadata. Physical provider admission
/// below always validates/recalculates media costs and never trusts this part.
pub(crate) fn annotate_user_media(user: &mut pa_agent::types::UserMessage, model: &str) -> AppResult<()> {
    let UserContent::Parts(parts) = &mut user.content else { return Ok(()) };
    parts.retain(|part| !matches!(part, UserPart::HostMediaBudget(_)));
    let mut cost = MediaCost::default();
    let mut tokens = Vec::with_capacity(parts.len());
    for part in parts.iter() {
        tokens.push(match part {
            UserPart::Text(_) => 0,
            UserPart::Image(image) => cost.image(image, model)?,
            UserPart::Audio(audio) => cost.audio(audio)?,
            UserPart::HostMediaBudget(_) => unreachable!("old hints were removed"),
        });
    }
    if cost.count > 0 {
        parts.push(UserPart::HostMediaBudget(pa_agent::types::HostMediaBudget { tokens }));
    }
    Ok(())
}

/// Screenshots from tool results the model still sees. Older ones describe a screen that has
/// since changed, and resending every one on each step would make long runs grow quadratically.
pub(super) const RECENT_TOOL_IMAGES: usize = 3;

/// Replaces all but the newest `keep` tool-result images with a short text note.
pub(super) fn prune_tool_images(messages: &mut [Message], keep: usize) {
    let mut seen = 0;
    for message in messages.iter_mut().rev() {
        let Message::ToolResult(result) = message else { continue };
        for part in result.content.iter_mut().rev() {
            if matches!(part, ToolResultContent::Image(_)) {
                seen += 1;
                if seen > keep {
                    *part = ToolResultContent::text(
                        "[Earlier screenshot removed to save context. Observe again if you need the current screen.]",
                    );
                }
            }
        }
    }
}

/// The session messages with every tool-result screenshot replaced by a note, for checkpoints.
pub(crate) fn without_tool_images(
    mut messages: Vec<pa_agent::types::AgentMessage>,
) -> Vec<pa_agent::types::AgentMessage> {
    for message in &mut messages {
        if let pa_agent::types::AgentMessage::Standard(Message::ToolResult(result)) = message {
            for part in &mut result.content {
                if matches!(part, ToolResultContent::Image(_)) {
                    *part = ToolResultContent::text("[Screenshot not kept after the run.]");
                }
            }
        }
    }
    messages
}

pub(super) fn measure(context: &LlmContext, model: &str) -> AppResult<u64> {
    // Stream into a counter instead of allocating a second copy of the complete
    // media-bearing context merely to measure it.
    let mut bytes = ByteBound(0);
    serde_json::to_writer(&mut bytes, context)
        .map_err(|_| AppError::InvalidInput("Prime provider context exceeds the host byte limit.".into()))?;
    let mut cost = MediaCost::default();
    for message in &context.messages {
        match message {
            Message::User(user) => {
                if let UserContent::Parts(parts) = &user.content {
                    for part in parts {
                        match part {
                            UserPart::Image(image) => {
                                cost.image(image, model)?;
                            }
                            UserPart::Audio(audio) => {
                                cost.audio(audio)?;
                            }
                            _ => {}
                        }
                    }
                }
            }
            Message::ToolResult(result) => {
                for part in &result.content {
                    if let ToolResultContent::Image(image) = part {
                        cost.image(image, model)?;
                    }
                }
            }
            _ => {}
        }
    }
    // Preserve the exact conservative byte bound for all prose, tool arguments,
    // tool JSON and native-turn diagnostics. Apply the existing media reserve
    // with its 25% margin, plus the already-counted serialized framing.
    Ok(bytes.0.saturating_sub(cost.encoded).saturating_add(cost.tokens.saturating_mul(5).div_ceil(4)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pa_agent::types::{AudioContent, HostMediaBudget, UserMessage};
    fn context(user: UserMessage) -> LlmContext {
        LlmContext { system_prompt: None, messages: vec![Message::User(user)], tools: vec![] }
    }
    #[test]
    fn native_audio_uses_validated_duration_for_planning_but_never_trusts_a_forged_admission_hint() {
        let wav = crate::media_audio::wav(&vec![0; 240_000]);
        let audio =
            AudioContent { data: base64::engine::general_purpose::STANDARD.encode(wav), mime_type: "audio/wav".into() };
        let mut user = UserMessage { content: UserContent::Parts(vec![UserPart::Audio(audio)]), timestamp: 0 };
        annotate_user_media(&mut user, "gpt-audio-1.5").unwrap();
        let stored: pa_types::session::AgentMessage =
            serde_json::from_value(serde_json::to_value(Message::User(user.clone())).unwrap()).unwrap();
        let planned = pa_core::session_engine::compaction::estimate_tokens(&stored);
        assert!(planned < 2000, "Base64 audio is not prose: {planned}");
        assert!(serde_json::to_vec(&stored).unwrap().len() > 500_000);
        let before = measure(&context(user.clone()), "gpt-audio-1.5").unwrap();
        let UserContent::Parts(parts) = &mut user.content else { unreachable!() };
        *parts.last_mut().unwrap() = UserPart::HostMediaBudget(HostMediaBudget { tokens: vec![1] });
        let after = measure(&context(user), "gpt-audio-1.5").unwrap();
        assert!(after > 140 && before.abs_diff(after) < 10, "Physical admission must still charge actual audio cost");
    }
    #[test]
    fn large_native_image_planning_counts_pixels_and_keeps_all_non_media_bytes() {
        let mut seed = 17u32;
        let pixels = (0..512 * 512 * 3)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            })
            .collect();
        let image = image::RgbImage::from_raw(512, 512, pixels).unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let mut user = UserMessage {
            content: UserContent::Parts(vec![UserPart::Image(ImageContent {
                data: base64::engine::general_purpose::STANDARD.encode(png.into_inner()),
                mime_type: "image/png".into(),
            })]),
            timestamp: 0,
        };
        annotate_user_media(&mut user, "gpt-4.1").unwrap();
        let stored: pa_types::session::AgentMessage =
            serde_json::from_value(serde_json::to_value(Message::User(user.clone())).unwrap()).unwrap();
        assert!(serde_json::to_vec(&stored).unwrap().len() > 500_000);
        assert!(pa_core::session_engine::compaction::estimate_tokens(&stored) < 20_000);
        assert!(measure(&context(user), "gpt-4.1").unwrap() < 20_000);
    }
    #[test]
    fn only_the_newest_tool_screenshots_stay_in_context() {
        use pa_agent::types::ToolResultMessage;
        let shot = |n: &str| ToolResultContent::Image(ImageContent { data: n.into(), mime_type: "image/jpeg".into() });
        let result = |content| {
            Message::ToolResult(
                serde_json::from_value::<ToolResultMessage>(serde_json::json!({
                    "toolCallId":"c","toolName":"t","content":content,"isError":false,"timestamp":0
                }))
                .unwrap(),
            )
        };
        let mut messages: Vec<Message> =
            (0..5).map(|i| result(serde_json::to_value(vec![shot(&format!("img{i}"))]).unwrap())).collect();
        prune_tool_images(&mut messages, 3);
        let images: Vec<String> = messages
            .iter()
            .filter_map(|m| match m {
                Message::ToolResult(r) => r.content.iter().find_map(|p| match p {
                    ToolResultContent::Image(i) => Some(i.data.clone()),
                    _ => None,
                }),
                _ => None,
            })
            .collect();
        assert_eq!(images, ["img2", "img3", "img4"]);
    }

    #[test]
    fn media_hints_cannot_discount_text_or_make_invalid_audio_admissible() {
        let mut user = UserMessage {
            content: UserContent::Parts(vec![
                UserPart::Text(pa_agent::types::TextContent { text: "prose".repeat(4000), text_signature: None }),
                UserPart::HostMediaBudget(HostMediaBudget { tokens: vec![1] }),
            ]),
            timestamp: 0,
        };
        let stored: pa_types::session::AgentMessage =
            serde_json::from_value(serde_json::to_value(Message::User(user.clone())).unwrap()).unwrap();
        assert!(pa_core::session_engine::compaction::estimate_tokens(&stored) >= 20_000);
        assert!(measure(&context(user.clone()), "gpt-audio-1.5").unwrap() >= 20_000);
        user.content = UserContent::Parts(vec![
            UserPart::Audio(AudioContent { data: "YWJj".into(), mime_type: "audio/wav".into() }),
            UserPart::HostMediaBudget(HostMediaBudget { tokens: vec![1] }),
        ]);
        assert!(measure(&context(user), "gpt-audio-1.5").is_err());
    }
}
