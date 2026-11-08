//! Data shapes shared between storage, the agent runtime and the IPC layer.

use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use specta::Type;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    User,
    Assistant,
    System,
}

impl MessageRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::System => "system",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "user" => Some(Self::User),
            "assistant" => Some(Self::Assistant),
            "system" => Some(Self::System),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum MessageStatus {
    Running,
    Complete,
    Incomplete,
    Error,
}

impl MessageStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Complete => "complete",
            Self::Incomplete => "incomplete",
            Self::Error => "error",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "running" => Self::Running,
            "incomplete" => Self::Incomplete,
            "error" => Self::Error,
            _ => Self::Complete,
        }
    }
}

/// One piece of message content. The shape mirrors assistant-ui's content parts so the frontend
/// can use it directly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(tag = "type", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum MessagePart {
    Text {
        text: String,
    },
    Asset {
        asset: AssetRef,
    },
    Citation {
        citation: Citation,
    },
    Artifact {
        artifact: ArtifactVersion,
    },
    Audio {
        asset: AssetRef,
        transcript: Option<String>,
    },
    ReasoningSummary {
        text: String,
    },
    ToolCall {
        tool_call_id: String,
        tool_name: String,
        args: JsonValue,
        args_text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<JsonValue>,
        #[serde(default)]
        is_error: bool,
    },
}

/// Immutable backend metadata. IDs alone never grant access: every read also checks ownership.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AssetRef {
    pub id: String,
    pub conversation_id: String,
    pub project_id: Option<String>,
    pub sha256: String,
    pub mime: String,
    pub size: u64,
    pub filename: String,
    pub provenance: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Citation {
    pub id: String,
    pub url: String,
    pub title: String,
    pub excerpt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieved_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactVersion {
    pub id: String,
    pub version: u32,
    pub title: String,
    pub asset: AssetRef,
}

impl MessagePart {
    pub fn asset(&self) -> Option<&AssetRef> {
        match self {
            Self::Asset { asset } | Self::Audio { asset, .. } => Some(asset),
            Self::Artifact { artifact } => Some(&artifact.asset),
            _ => None,
        }
    }

    /// Readable projection for search, plain export and non-media model context.
    pub fn readable(&self) -> String {
        match self {
            Self::Text { text } | Self::ReasoningSummary { text } => text.clone(),
            Self::Asset { asset } => format!("Attachment: {} ({}, {} bytes)", asset.filename, asset.mime, asset.size),
            Self::Audio { asset, transcript } => {
                format!("Audio: {}\n{}", asset.filename, transcript.as_deref().unwrap_or(""))
            }
            Self::Citation { citation } => format!(
                "[Untrusted web source]\n{}\n{}\n{}{}",
                citation.title,
                citation.url,
                citation.excerpt,
                citation.retrieved_at.map(|t| format!("\nRetrieved at {t} (UTC milliseconds)")).unwrap_or_default()
            ),
            Self::Artifact { artifact } => {
                format!("{} (version {})\n{}", artifact.title, artifact.version, artifact.asset.filename)
            }
            Self::ToolCall { tool_name, result, .. } => {
                format!("Tool: {tool_name}\n{}", result.as_ref().unwrap_or(&JsonValue::Null))
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
}

impl Usage {
    pub fn merge(&mut self, other: &Usage) {
        if other.input_tokens.is_some() {
            self.input_tokens = other.input_tokens;
        }
        if other.output_tokens.is_some() {
            self.output_tokens = other.output_tokens;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StoredMessage {
    pub id: String,
    pub conversation_id: String,
    pub parent_id: Option<String>,
    pub role: MessageRole,
    pub parts: Vec<MessagePart>,
    pub status: MessageStatus,
    pub stop_reason: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub usage: Option<Usage>,
    pub error: Option<String>,
    pub created_at: i64,
}

/// Per-conversation model parameters. Unset temperature uses the provider default;
/// output reserves 1024 tokens and context uses cached metadata or the visible 4096 fallback.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ModelSettings {
    pub temperature: Option<f32>,
    pub max_output_tokens: Option<u32>,
    pub context_window: Option<u32>,
    /// Hash of the exact custom provider/endpoint/model audio accounting declaration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_audio: Option<String>,
}

impl ModelSettings {
    pub fn validate(&self) -> Result<(), String> {
        if self.native_audio.as_ref().is_some_and(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit())) {
            return Err("Declare compatible native audio from model Parameters.".into());
        }
        if let Some(t) = self.temperature {
            if !(0.0..=2.0).contains(&t) {
                return Err("temperature must be between 0 and 2".into());
            }
        }
        if let Some(m) = self.max_output_tokens {
            if !(1..=200_000).contains(&m) {
                return Err("max output tokens must be between 1 and 200000".into());
            }
        }
        if self.context_window.is_some_and(|v| !(256..=10_000_000).contains(&v)) {
            return Err("context window must be between 256 and 10000000".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConversationSummary {
    pub id: String,
    pub profile_id: super::agent_profiles::AgentProfileId,
    pub title: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub model_settings: ModelSettings,
    pub workspace_path: Option<String>,
    pub archived: bool,
    pub pinned: bool,
    pub last_message_at: Option<i64>,
    pub matched_excerpt: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Everything the frontend needs to restore a conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSnapshot {
    pub conversation: ConversationSummary,
    pub messages: Vec<StoredMessage>,
    pub head_id: Option<String>,
}

/// Branch controls never need alternate message bodies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BranchHead {
    pub id: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BranchPage {
    pub conversation: ConversationSummary,
    pub messages: Vec<StoredMessage>,
    pub head_id: Option<String>,
    /// The first displayed message keeps its canonical parent; this cursor fetches that earlier turn.
    pub next_cursor: Option<String>,
    pub branches: Vec<BranchHead>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConversationPage {
    pub conversations: Vec<ConversationSummary>,
    pub next_cursor: Option<String>,
}

/// Plain-text projection of message parts used for search.
pub fn search_text(parts: &[MessagePart]) -> String {
    let mut out = String::new();
    for part in parts {
        if !matches!(part, MessagePart::ToolCall { .. }) {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&part.readable());
        }
    }
    out.chars().take(20_000).collect()
}
