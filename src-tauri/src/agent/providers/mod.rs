//! LLM providers, built on [Rig](https://rig.rs).
//!
//! Rig supplies the provider clients (OpenAI, Anthropic, OpenRouter), request/stream encoding and
//! decoding, model listing and credential verification. This module is the thin layer that
//! (a) maps the app's provider identities, stored keys and endpoint overrides onto Rig clients,
//! and (b) maps Rig's errors onto the app's error taxonomy, redacting anything key-shaped.

pub mod guard;

use std::{collections::HashMap, time::Duration};

use http::header::RETRY_AFTER;
#[cfg(test)]
use rig_agent::run::PromptError;
use rig_core::{
    error::{ErrorKind, ErrorReport},
    operation::Completion,
    providers::{
        anthropic::{Anthropic, AnthropicConfig},
        openai::{wire::OPENROUTER, OpenAI, OpenAIConfig},
    },
    DynModel,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use specta::Type;

use crate::{
    error::AppResult,
    security::{endpoint::validate_endpoint, redact::redact},
    storage::kv,
};

pub const ENDPOINTS_KEY: &str = "providerEndpoints";
pub const ANTHROPIC_DEFAULT_MAX_TOKENS: u64 = 8192;

// ---------------------------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum ProviderErrorKind {
    Auth,
    RateLimited { retry_after_secs: Option<u64> },
    Network,
    Timeout,
    BadRequest,
    ModelNotFound,
    Server,
    Protocol,
    Cancelled,
    NotConfigured,
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct ProviderError {
    pub kind: ProviderErrorKind,
    pub message: String,
}

impl ProviderError {
    pub fn new(kind: ProviderErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: redact(&message.into()) }
    }

    pub fn protocol(message: impl Into<String>) -> Self {
        Self::new(ProviderErrorKind::Protocol, message)
    }

    pub fn not_configured(provider: ProviderId) -> Self {
        Self::new(
            ProviderErrorKind::NotConfigured,
            match provider {
                ProviderId::Accounts => {
                    "Accounts are not connected. Add your CLIProxyAPI client key in Settings.".to_string()
                }
                ProviderId::LocalAi => {
                    "The local AI is not set up. Choose Set up for me in Settings > Providers.".to_string()
                }
                _ => format!("No API key is configured for {}. Add one in Settings.", provider.label()),
            },
        )
    }

    /// Whether retrying the same request (before any output was produced) can help.
    pub fn retryable(&self) -> bool {
        matches!(
            self.kind,
            ProviderErrorKind::RateLimited { .. }
                | ProviderErrorKind::Network
                | ProviderErrorKind::Timeout
                | ProviderErrorKind::Server
        )
    }

    pub fn retry_after(&self) -> Option<Duration> {
        match self.kind {
            ProviderErrorKind::RateLimited { retry_after_secs: Some(s) } => Some(Duration::from_secs(s)),
            _ => None,
        }
    }

    /// Classify an HTTP failure by status code.
    pub fn from_status(status: Option<u16>, body: &str, retry_after_secs: Option<u64>) -> Self {
        let detail = extract_error_message(body);
        let kind = match status {
            Some(401) | Some(403) => ProviderErrorKind::Auth,
            Some(404) => ProviderErrorKind::ModelNotFound,
            Some(408) => ProviderErrorKind::Timeout,
            Some(429) => ProviderErrorKind::RateLimited { retry_after_secs },
            Some(500..=599) => ProviderErrorKind::Server,
            Some(_) => ProviderErrorKind::BadRequest,
            None => ProviderErrorKind::Protocol,
        };
        let prefix = match (&kind, status) {
            (ProviderErrorKind::Auth, _) => "The provider rejected the API key".to_string(),
            (ProviderErrorKind::RateLimited { .. }, _) => "Rate limit reached".to_string(),
            (ProviderErrorKind::ModelNotFound, _) => "Model or endpoint not found".to_string(),
            (ProviderErrorKind::Server, Some(s)) => format!("The provider had a server error ({s})"),
            (_, Some(s)) => format!("The provider rejected the request ({s})"),
            (_, None) => "The provider reported an error".to_string(),
        };
        let message = if detail.is_empty() { prefix } else { format!("{prefix}: {detail}") };
        Self::new(kind, message)
    }

    /// Map a Rig provider error.
    pub fn from_rig(e: &rig_core::ProviderError) -> Self {
        use rig_core::ProviderError as R;
        match e {
            R::InvalidAuthentication(resp) => Self::from_status(Some(401), &resp.body, None),
            R::ProviderResponse(resp) => {
                let retry = resp
                    .headers
                    .as_ref()
                    .and_then(|h| h.get(RETRY_AFTER))
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.trim().parse::<u64>().ok());
                Self::from_status(resp.status.map(|s| s.as_u16()), &resp.body, retry)
            }
            R::Http(inner) => {
                let text = inner.to_string();
                let lower = text.to_ascii_lowercase();
                let kind = if lower.contains("timed out") || lower.contains("timeout") {
                    ProviderErrorKind::Timeout
                } else {
                    ProviderErrorKind::Network
                };
                Self::new(kind, format!("network error: {text}"))
            }
            R::Truncated => {
                Self::new(ProviderErrorKind::Network, "The connection ended before the model finished its reply.")
            }
            R::Relayed(report) => Self::from_report(report),
            other => Self::protocol(other.to_string()),
        }
    }

    /// Map the structured report Rig's agent bus relays for stream failures.
    pub fn from_report(report: &ErrorReport) -> Self {
        if let Some(resp) = &report.provider_response {
            let retry = resp
                .headers
                .as_ref()
                .and_then(|h| h.get(RETRY_AFTER))
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok());
            return Self::from_status(resp.status.map(|s| s.as_u16()).or(report.http_status), &resp.body, retry);
        }
        if let Some(status) = report.http_status {
            return Self::from_status(Some(status), &report.message, None);
        }
        let lower = report.message.to_ascii_lowercase();
        match report.kind {
            ErrorKind::Timeout => Self::new(ProviderErrorKind::Timeout, report.message.clone()),
            ErrorKind::Cancelled => Self::new(ProviderErrorKind::Cancelled, report.message.clone()),
            ErrorKind::Http if lower.contains("timed out") || lower.contains("timeout") => {
                Self::new(ProviderErrorKind::Timeout, format!("network error: {}", report.message))
            }
            ErrorKind::Http => Self::new(ProviderErrorKind::Network, format!("network error: {}", report.message)),
            _ if report.retryable => Self::new(ProviderErrorKind::Network, report.message.clone()),
            _ => Self::protocol(report.message.clone()),
        }
    }

    /// Map an error from Rig's agent loop.
    #[cfg(test)]
    pub fn from_prompt(e: &PromptError) -> Self {
        match e {
            PromptError::Provider(p) => Self::from_rig(p),
            PromptError::Report(report) => Self::from_report(report),
            PromptError::Cancelled { .. } => Self::new(ProviderErrorKind::Cancelled, "The run was cancelled."),
            PromptError::UnknownToolCall { tool_name, .. } => {
                Self::protocol(format!("The model tried to call an unavailable tool ('{tool_name}')."))
            }
            other => Self::protocol(other.to_string()),
        }
    }
}

/// Pull a human message out of the common `{"error": {"message": ...}}` shapes.
pub fn extract_error_message(body: &str) -> String {
    let trimmed = body.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        let candidates =
            [v.pointer("/error/message"), v.pointer("/error"), v.pointer("/message"), v.pointer("/detail")];
        for c in candidates.into_iter().flatten() {
            if let Some(s) = c.as_str() {
                return s.chars().take(500).collect();
            }
        }
    }
    trimmed.chars().take(300).collect()
}

// ---------------------------------------------------------------------------------------------
// Provider identities
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum ProviderId {
    OpenAi,
    Anthropic,
    OpenRouter,
    /// OpenCode Go subscription, reached with an API key over an OpenAI-compatible endpoint.
    OpenCodeGo,
    /// Command Code, reached with an API key over an OpenAI-compatible endpoint.
    CommandCode,
    /// The user's own ChatGPT, Claude, Grok or Meta AI sign-ins, reached through a local
    /// [CLIProxyAPI](https://github.com/router-for-me/CLIProxyAPI) server. It holds the account
    /// logins; this app only ever has the proxy's own client key.
    Accounts,
    /// A model that runs on this PC: a pinned llama.cpp server with an Unsloth GGUF model, which
    /// this app installs and starts when the user asks (see `crate::localai`). To the app it is an
    /// OpenAI-compatible server with one client key.
    LocalAi,
}

impl ProviderId {
    pub const ALL: [ProviderId; 7] = [
        Self::OpenAi,
        Self::Anthropic,
        Self::OpenRouter,
        Self::OpenCodeGo,
        Self::CommandCode,
        Self::Accounts,
        Self::LocalAi,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::OpenRouter => "openrouter",
            Self::OpenCodeGo => "opencodego",
            Self::CommandCode => "commandcode",
            Self::Accounts => "accounts",
            Self::LocalAi => "localai",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::Anthropic => "Anthropic",
            Self::OpenRouter => "OpenRouter",
            Self::OpenCodeGo => "OpenCode Go",
            Self::CommandCode => "Command Code",
            Self::Accounts => "Accounts",
            Self::LocalAi => "Local AI",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.as_str() == s)
    }

    pub fn default_endpoint(&self) -> &'static str {
        match self {
            Self::OpenAi => "https://api.openai.com/v1",
            Self::Anthropic => "https://api.anthropic.com/v1",
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::OpenCodeGo => "https://opencode.ai/zen/go/v1",
            Self::CommandCode => "https://api.commandcode.ai/provider/v1",
            Self::Accounts => "http://127.0.0.1:8317/v1",
            Self::LocalAi => "http://127.0.0.1:8321/v1",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: String,
    pub name: Option<String>,
    pub context_window: Option<u32>,
}

/// Conservative built-in limits for exact supported model families. Provider metadata and
/// explicit user overrides take precedence; unknown/local IDs keep the visible fallback.
///
/// OpenCode Go and Command Code list models through an OpenAI-compatible `/models` endpoint
/// that only returns ids (no `context_length`), so Rig cannot fill `ModelInfo::context_window`.
/// Without these entries every Zen/CommandCode model falls back to 4096 tokens and Prime
/// immediately reports "context exceeds the host token budget" even though the key is valid.
pub fn known_context(provider: ProviderId, model: &str) -> Option<u32> {
    let m = model.rsplit('/').next().unwrap_or(model);
    let lower = m.to_ascii_lowercase();
    if provider == ProviderId::Accounts {
        // One server, several vendors' models: recognise each family by its own name.
        return known_context(ProviderId::Anthropic, m).or_else(|| known_context(ProviderId::OpenAi, m));
    }
    if provider == ProviderId::LocalAi {
        // The managed server runs each model with the window pinned for it.
        return crate::localai::context_window(model);
    }
    match provider {
        ProviderId::OpenCodeGo => {
            // Verified against https://opencode.ai/zen/go/v1/models: beam-free serves
            // 1_048_576 context / 131_072 output through chat/completions.
            if lower == "beam-free" || lower.starts_with("beam-") {
                Some(1_048_576)
            } else if lower.starts_with("deepseek") {
                Some(128_000)
            } else if lower.starts_with("kimi") || lower.starts_with("qwen") {
                Some(256_000)
            } else if lower.starts_with("glm")
                || lower.starts_with("grok")
                || lower.starts_with("gpt-")
                || lower.starts_with("muse-spark")
                || lower.starts_with("minimax")
                || lower.starts_with("mimo")
                || lower.starts_with("longcat")
                || lower.starts_with("hy-")
            {
                Some(200_000)
            } else {
                // Generic Zen-hosted model: large enough for Prime + KB/history.
                Some(200_000)
            }
        }
        ProviderId::CommandCode => {
            // Official base is https://api.commandcode.ai/provider/v1 (Bearer CMD_API_KEY).
            // Mirrors the pi-commandcode-provider fallback of 131072 context / 32768 output.
            if lower.starts_with("deepseek") {
                Some(128_000)
            } else if lower.starts_with("kimi") || lower.starts_with("qwen") {
                Some(256_000)
            } else {
                Some(131_072)
            }
        }
        ProviderId::Anthropic
            if m.starts_with("claude-3")
                || m.starts_with("claude-sonnet-4")
                || m.starts_with("claude-opus-4")
                || m.starts_with("claude-haiku-4") =>
        {
            Some(200_000)
        }
        ProviderId::OpenAi | ProviderId::OpenRouter => {
            if m.starts_with("gpt-4.1") {
                Some(1_047_576)
            } else if m.starts_with("gpt-4o") || m.starts_with("gpt-4-turbo") {
                Some(128_000)
            } else if m.starts_with("gpt-5")
                || m == "o3"
                || m.starts_with("o3-")
                || m == "o4-mini"
                || m.starts_with("o4-mini-")
            {
                Some(200_000)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// How long a reply may stay silent before the run treats it as stalled. A model on this PC reads
/// the whole prompt before its first word, which on a processor takes minutes for a long chat, so it
/// gets far more room than a hosted provider; every other provider keeps the configured limit.
pub fn idle_timeout(provider: ProviderId, configured: Duration) -> Duration {
    if provider == ProviderId::LocalAi {
        configured.max(Duration::from_secs(600))
    } else {
        configured
    }
}

/// Per-provider base URL overrides chosen by the user (validated when saved).
pub fn endpoint_overrides(conn: &rusqlite::Connection) -> AppResult<HashMap<String, String>> {
    Ok(kv::get::<HashMap<String, String>>(conn, ENDPOINTS_KEY)?.unwrap_or_default())
}

// ---------------------------------------------------------------------------------------------
// Rig clients
// ---------------------------------------------------------------------------------------------

/// A provider bound to a credential and optional endpoint override. Rig clients are cheap to
/// build, so they are created per use and never hold a key longer than the operation.
pub struct ProviderHandle {
    pub id: ProviderId,
    api_key: String,
    endpoint: Option<String>,
}

enum Client {
    OpenAi { client: Box<OpenAI>, custom_endpoint: bool },
    Anthropic(Box<Anthropic>),
}

impl ProviderHandle {
    pub fn new(id: ProviderId, api_key: &str, endpoint: Option<&str>) -> AppResult<Self> {
        let endpoint = endpoint.map(str::trim).filter(|e| !e.is_empty());
        if let Some(e) = endpoint {
            validate_endpoint(e)?;
        }
        Ok(Self { id, api_key: api_key.trim().to_string(), endpoint: endpoint.map(str::to_string) })
    }

    fn client(&self) -> Client {
        let base = self.endpoint.as_deref().map(|e| e.trim_end_matches('/').to_string());
        match self.id {
            ProviderId::OpenAi => {
                let mut config = OpenAIConfig::new(self.api_key.clone());
                if let Some(b) = &base {
                    config = config.with_base_url(b.clone());
                }
                Client::OpenAi { client: Box::new(config.client()), custom_endpoint: base.is_some() }
            }
            ProviderId::Accounts | ProviderId::OpenCodeGo | ProviderId::CommandCode | ProviderId::LocalAi => {
                let base = base.unwrap_or_else(|| self.id.default_endpoint().to_string());
                let config = OpenAIConfig::new(self.api_key.clone()).with_base_url(base);
                Client::OpenAi { client: Box::new(config.client()), custom_endpoint: true }
            }
            ProviderId::OpenRouter => {
                let mut config = OpenAIConfig::with_key(&OPENROUTER, self.api_key.clone());
                if let Some(b) = &base {
                    config = config.with_base_url(b.clone());
                }
                Client::OpenAi { client: Box::new(config.client()), custom_endpoint: false }
            }
            ProviderId::Anthropic => {
                let mut config = AnthropicConfig::new(self.api_key.clone());
                if let Some(b) = &base {
                    config = config.with_base_url(b);
                }
                Client::Anthropic(Box::new(config.client()))
            }
        }
    }

    /// Command Code exposes Anthropic Messages at the same API root as its OpenAI-compatible
    /// endpoint. Rig's Messages client owns the wire format and appends `/v1/messages`, so its
    /// base must be the provider root rather than the saved `/v1` endpoint.
    ///
    /// Command Code documents Bearer authentication for this route, but Rig's Anthropic wire
    /// sends the key only as `x-api-key`, and `AnthropicConfig` has no header/auth-mode option.
    /// Rig's supported extension point is transport middleware, so the shared transport gets a
    /// middleware that adds `Authorization: Bearer <key>` alongside Rig's `x-api-key`.
    fn command_code_messages_client(&self) -> Anthropic {
        let endpoint = self.endpoint.as_deref().unwrap_or_else(|| self.id.default_endpoint());
        let root = endpoint.trim_end_matches('/').trim_end_matches("/v1");
        let http = rig_reqwest::shared().with_middleware(BearerAuthMiddleware(self.api_key.clone()));
        AnthropicConfig::new(self.api_key.clone()).with_base_url(root).connect(http)
    }

    /// Both providers serve their catalog at `<base>/models`, the same root as Chat Completions.
    fn catalog_endpoint(&self) -> Option<String> {
        matches!(self.id, ProviderId::OpenCodeGo | ProviderId::CommandCode).then(|| {
            format!(
                "{}/models",
                self.endpoint.as_deref().unwrap_or_else(|| self.id.default_endpoint()).trim_end_matches('/')
            )
        })
    }

    async fn provider_catalog(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        let endpoint = self
            .catalog_endpoint()
            .expect("provider_catalog is only used by providers with an explicit catalog endpoint");
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| ProviderError::new(ProviderErrorKind::Network, format!("network error: {error}")))?;
        let response =
            client.get(&endpoint).bearer_auth(&self.api_key).send().await.map_err(provider_catalog_request_error)?;
        let status = response.status();
        let retry_after_secs = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok());
        let body = response.text().await.map_err(provider_catalog_request_error)?;
        if !status.is_success() {
            return Err(ProviderError::from_status(Some(status.as_u16()), &body, retry_after_secs));
        }
        parse_provider_catalog(self.id, &body)
    }

    pub fn embedding_model(
        &self,
        model: &str,
        dimension: usize,
    ) -> AppResult<DynModel<rig_core::operation::Embedding>> {
        match self.client() {
            Client::OpenAi { client, .. } => Ok(client.embedding(model, Some(dimension)).erase()),
            Client::Anthropic(_) => {
                Err(crate::error::AppError::InvalidInput("this provider does not support embeddings".into()))
            }
        }
    }

    /// The streaming-capable completion model for `model`.
    ///
    /// Official OpenAI uses Rig's default route (the Responses API). A custom OpenAI endpoint is
    /// assumed to be an OpenAI-compatible server and uses Chat Completions, which those servers
    /// implement far more widely.
    pub fn completion_model(&self, model: &str) -> DynModel<Completion> {
        if self.id == ProviderId::CommandCode && is_claude_model(model) {
            let client = self.command_code_messages_client();
            let mut model = client.completion(model);
            if model.wire.default_max_tokens.is_none() {
                model.wire = model.wire.with_default_max_tokens(ANTHROPIC_DEFAULT_MAX_TOKENS);
            }
            return model.erase();
        }
        match self.client() {
            Client::OpenAi { client, custom_endpoint: true } => client.chat(model).erase(),
            Client::OpenAi { client, custom_endpoint: false } => {
                if self.id == ProviderId::OpenAi && crate::audio_input::known_model(model) {
                    client.chat(model).erase()
                } else {
                    client.completion(model).erase()
                }
            }
            Client::Anthropic(client) => {
                // The Messages API requires `max_tokens`. Rig knows sensible defaults for the
                // models it has seen; for any other id (a newer model, a typed-in name) fall back
                // to a fixed value so the request is still valid. A conversation's own limit wins.
                let mut model = client.completion(model);
                if model.wire.default_max_tokens.is_none() {
                    model.wire = model.wire.with_default_max_tokens(ANTHROPIC_DEFAULT_MAX_TOKENS);
                }
                model.erase()
            }
        }
    }

    pub async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        if matches!(self.id, ProviderId::OpenCodeGo | ProviderId::CommandCode) {
            return self.provider_catalog().await;
        }
        let list = match self.client() {
            Client::OpenAi { client, .. } => client.list_models().await,
            Client::Anthropic(client) => client.list_models().await,
        }
        .map_err(|e| ProviderError::from_rig(&e))?;

        // OpenAI's own catalog mixes in embeddings, speech and image models, so it is narrowed to
        // chat models. A custom endpoint (LM Studio, Ollama, vLLM, ...) names its models however it
        // likes and serves what it lists, so nothing may be hidden there.
        let narrow_to_chat = narrows_to_chat_models(self.id, self.endpoint.as_deref());
        let mut models: Vec<ModelInfo> = list
            .into_iter()
            .filter(|m| !narrow_to_chat || is_openai_chat_model(&m.id))
            .map(|m| ModelInfo { name: m.name.filter(|n| n != &m.id), context_window: m.context_length, id: m.id })
            .collect();
        models.sort_by(|a, b| a.id.cmp(&b.id));
        models.dedup_by(|a, b| a.id == b.id);
        Ok(models)
    }

    /// Check that the provider accepts the credential, without generating tokens.
    pub async fn verify(&self) -> Result<String, ProviderError> {
        if matches!(self.id, ProviderId::OpenCodeGo | ProviderId::CommandCode) {
            self.provider_catalog().await?;
            return Ok(format!("Connected to {}. The API key was accepted.", self.id.label()));
        }
        match self.client() {
            Client::OpenAi { client, .. } => client.verify().await,
            Client::Anthropic(client) => client.verify().await,
        }
        .map_err(|e| ProviderError::from_rig(&e))?;
        Ok(match self.id {
            ProviderId::Accounts => "Connected to CLIProxyAPI. Its client key was accepted.".to_string(),
            ProviderId::LocalAi => "Connected to the local AI server. Its client key was accepted.".to_string(),
            id => format!("Connected to {}. The API key was accepted.", id.label()),
        })
    }
}

fn provider_catalog_request_error(error: reqwest::Error) -> ProviderError {
    let kind = if error.is_timeout() { ProviderErrorKind::Timeout } else { ProviderErrorKind::Network };
    ProviderError::new(kind, format!("network error: {error}"))
}

fn parse_provider_catalog(provider: ProviderId, body: &str) -> Result<Vec<ModelInfo>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::protocol(format!("invalid model catalog response: {error}")))?;
    let rows = value
        .get("data")
        .or_else(|| value.get("models"))
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::protocol("invalid model catalog response: missing model list"))?;
    let mut models: Vec<ModelInfo> = rows
        .iter()
        .filter(|row| provider != ProviderId::CommandCode || command_code_supports_chat(row))
        .filter_map(model_info_from_catalog_row)
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    models.dedup_by(|a, b| a.id == b.id);
    Ok(models)
}

fn model_info_from_catalog_row(row: &Value) -> Option<ModelInfo> {
    let id = row.get("id").and_then(Value::as_str)?.to_string();
    let name = ["name", "display_name", "displayName"]
        .into_iter()
        .find_map(|field| row.get(field).and_then(Value::as_str))
        .filter(|name| *name != id.as_str())
        .map(str::to_string);
    let context_window = ["context_length", "context_window", "contextWindow"]
        .into_iter()
        .find_map(|field| row.get(field).and_then(Value::as_u64))
        .and_then(|length| u32::try_from(length).ok());
    Some(ModelInfo { id, name, context_window })
}

fn command_code_supports_chat(row: &Value) -> bool {
    row.get("supported_endpoints").or_else(|| row.get("supportedEndpoints")).and_then(Value::as_array).is_some_and(
        |endpoints| {
            endpoints.iter().filter_map(Value::as_str).any(|endpoint| {
                matches!(
                    endpoint.to_ascii_lowercase().as_str(),
                    "chat completions"
                        | "chat_completions"
                        | "chat/completions"
                        | "anthropic messages"
                        | "anthropic_messages"
                        | "messages"
                )
            })
        },
    )
}

fn is_claude_model(model: &str) -> bool {
    model.rsplit('/').next().unwrap_or(model).to_ascii_lowercase().contains("claude")
}

/// Rig transport middleware that sends the API key as `Authorization: Bearer <key>` on every
/// request, in addition to whatever credential header the provider wire already sets.
struct BearerAuthMiddleware(String);

impl rig_core::http_client::middleware::HttpMiddleware for BearerAuthMiddleware {
    fn before_request_headers<'a>(
        &'a self,
        _method: &'a rig_core::http_client::Method,
        _uri: &'a rig_core::http_client::Uri,
        headers: &'a mut rig_core::http_client::HeaderMap,
    ) -> rig_core::wasm_compat::WasmBoxedFuture<'a, rig_core::http_client::Result<()>> {
        Box::pin(async move { rig_core::http_client::bearer_auth_header(headers, &self.0) })
    }
}

/// Whether a provider's model list is narrowed to chat models: only OpenAI's own catalog, which
/// is the one that mixes in other kinds. Any custom endpoint is shown as it lists itself.
pub fn narrows_to_chat_models(provider: ProviderId, endpoint: Option<&str>) -> bool {
    provider == ProviderId::OpenAi && endpoint.is_none()
}

/// The OpenAI catalog mixes chat models with embeddings, speech, image and moderation models.
pub fn is_openai_chat_model(id: &str) -> bool {
    const EXCLUDE: &[&str] = &[
        "embedding",
        "whisper",
        "tts",
        "dall-e",
        "moderation",
        "transcribe",
        "realtime",
        "audio",
        "image",
        "davinci",
        "babbage",
        "sora",
        "search-preview",
        "instruct",
    ];
    let looks_like_chat =
        id.starts_with("gpt-") || id.starts_with("chatgpt-") || id.starts_with('o') || id.starts_with("codex");
    looks_like_chat && !EXCLUDE.iter().any(|x| id.contains(x))
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::StatusCode;

    #[test]
    fn a_local_model_may_stay_silent_longer_than_a_hosted_one() {
        let configured = Duration::from_secs(120);
        assert_eq!(idle_timeout(ProviderId::LocalAi, configured), Duration::from_secs(600));
        assert_eq!(idle_timeout(ProviderId::LocalAi, Duration::from_secs(900)), Duration::from_secs(900));
        for hosted in [ProviderId::OpenAi, ProviderId::Anthropic, ProviderId::Accounts, ProviderId::OpenRouter] {
            assert_eq!(idle_timeout(hosted, configured), configured);
        }
    }

    #[test]
    fn provider_ids_roundtrip() {
        for p in ProviderId::ALL {
            assert_eq!(ProviderId::parse(p.as_str()), Some(p));
            assert_eq!(serde_json::to_string(&p).unwrap(), format!("\"{}\"", p.as_str()));
        }
        assert_eq!(ProviderId::parse("nope"), None);
    }

    #[test]
    fn status_mapping_and_redaction() {
        let e = ProviderError::from_status(
            Some(401),
            r#"{"error":{"message":"Incorrect API key provided: sk-abcdefghij1234567890."}}"#,
            None,
        );
        assert_eq!(e.kind, ProviderErrorKind::Auth);
        assert!(!e.message.contains("sk-abcdefghij1234567890"));
        assert!(!e.retryable());

        let e = ProviderError::from_status(Some(429), "{}", Some(7));
        assert!(e.retryable());
        assert_eq!(e.retry_after(), Some(Duration::from_secs(7)));

        assert!(ProviderError::from_status(Some(502), "", None).retryable());
        assert!(!ProviderError::from_status(Some(400), "", None).retryable());
        assert_eq!(ProviderError::from_status(Some(404), "", None).kind, ProviderErrorKind::ModelNotFound);
    }

    #[test]
    fn rig_errors_are_classified() {
        let auth = rig_core::ProviderError::InvalidAuthentication(rig_core::ProviderResponseError::new(
            StatusCode::UNAUTHORIZED,
            r#"{"error":{"message":"bad key"}}"#,
        ));
        assert_eq!(ProviderError::from_rig(&auth).kind, ProviderErrorKind::Auth);

        let limited = rig_core::ProviderError::from_http_response(StatusCode::TOO_MANY_REQUESTS, "{}");
        assert!(matches!(ProviderError::from_rig(&limited).kind, ProviderErrorKind::RateLimited { .. }));

        let server = rig_core::ProviderError::from_http_response(StatusCode::SERVICE_UNAVAILABLE, "overloaded");
        let mapped = ProviderError::from_rig(&server);
        assert_eq!(mapped.kind, ProviderErrorKind::Server);
        assert!(mapped.retryable());

        let cut = ProviderError::from_rig(&rig_core::ProviderError::Truncated);
        assert_eq!(cut.kind, ProviderErrorKind::Network);
        assert!(cut.retryable(), "a reply cut off before it started can be retried");
    }

    #[test]
    fn endpoints_are_validated_when_a_handle_is_built() {
        assert!(ProviderHandle::new(ProviderId::OpenAi, "k", None).is_ok());
        assert!(ProviderHandle::new(ProviderId::OpenAi, "k", Some("http://localhost:1234/v1")).is_ok());
        assert!(ProviderHandle::new(ProviderId::OpenAi, "k", Some("http://evil.example.com")).is_err());
        assert!(ProviderHandle::new(ProviderId::Anthropic, "k", Some("https://user:pw@example.com")).is_err());
    }

    #[test]
    fn openai_catalog_is_filtered_to_chat_models() {
        for ok in ["gpt-4o", "o3-mini", "chatgpt-4o-latest", "gpt-5"] {
            assert!(is_openai_chat_model(ok), "{ok}");
        }
        for no in [
            "text-embedding-3-small",
            "whisper-1",
            "dall-e-3",
            "tts-1",
            "omni-moderation-latest",
            "gpt-4o-realtime-preview",
        ] {
            assert!(!is_openai_chat_model(no), "{no}");
        }
    }

    #[test]
    fn only_openai_s_own_catalog_is_narrowed_to_chat_models() {
        assert!(narrows_to_chat_models(ProviderId::OpenAi, None));
        // A custom endpoint (LM Studio, Ollama, vLLM...) can name models anything.
        assert!(!narrows_to_chat_models(ProviderId::OpenAi, Some("http://localhost:1234/v1")));
        assert!(!narrows_to_chat_models(ProviderId::Anthropic, None));
        assert!(!narrows_to_chat_models(ProviderId::OpenRouter, None));
        assert!(!narrows_to_chat_models(ProviderId::Accounts, None), "account models keep the proxy's names");
        assert!(!is_openai_chat_model("llama-3.1-8b-instruct"), "the name filter alone would have hidden this");
    }

    #[test]
    fn provider_catalogs_parse_rows_and_hide_non_chat_command_code_models() {
        let body = r#"{"data":[
            {"id":"claude-sonnet-4-5","display_name":"Claude Sonnet 4.5","context_length":200000,
             "supported_endpoints":["Anthropic Messages"]},
            {"id":"system-one-only","supported_endpoints":["System One"]},
            {"id":"gpt-5","supported_endpoints":["chat/completions"],"context_window":131072},
            {"id":"no-endpoints"}
        ]}"#;

        let command_code = parse_provider_catalog(ProviderId::CommandCode, body).unwrap();
        assert_eq!(command_code.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["claude-sonnet-4-5", "gpt-5"]);
        assert_eq!(command_code[0].name.as_deref(), Some("Claude Sonnet 4.5"));
        assert_eq!(command_code[0].context_window, Some(200_000));
        assert_eq!(command_code[1].context_window, Some(131_072));

        // OpenCode Go does not use `supported_endpoints`, so every row survives.
        assert_eq!(parse_provider_catalog(ProviderId::OpenCodeGo, body).unwrap().len(), 4);
    }

    #[test]
    fn provider_catalog_endpoints_follow_the_provider_base() {
        let go = ProviderHandle::new(ProviderId::OpenCodeGo, "k", None).unwrap();
        assert_eq!(go.catalog_endpoint().as_deref(), Some("https://opencode.ai/zen/go/v1/models"));

        let custom = ProviderHandle::new(ProviderId::CommandCode, "k", Some("https://example.test/v1")).unwrap();
        assert_eq!(custom.catalog_endpoint().as_deref(), Some("https://example.test/v1/models"));

        assert_eq!(ProviderHandle::new(ProviderId::OpenAi, "k", None).unwrap().catalog_endpoint(), None);
    }

    #[test]
    fn command_code_routes_only_claude_models_through_messages() {
        assert!(is_claude_model("anthropic/claude-sonnet-4-5"));
        assert!(is_claude_model("claude-opus-4-1"));
        assert!(!is_claude_model("deepseek-v4"));
        assert!(!is_claude_model("gpt-5"));
    }

    #[tokio::test]
    async fn command_code_claude_requests_send_bearer_and_x_api_key() {
        use futures_util::StreamExt;
        use rig_core::completion::CompletionRequest;
        use wiremock::{
            matchers::{method, path},
            Mock, MockServer, ResponseTemplate,
        };
        let server = MockServer::start().await;
        let events: [(&str, Value); 7] = [
            (
                "message_start",
                serde_json::json!({"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","model":"claude-sonnet-4-5","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":1}}}),
            ),
            (
                "content_block_start",
                serde_json::json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            ),
            ("ping", serde_json::json!({"type":"ping"})),
            (
                "content_block_delta",
                serde_json::json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello"}}),
            ),
            ("content_block_stop", serde_json::json!({"type":"content_block_stop","index":0})),
            (
                "message_delta",
                serde_json::json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":6}}),
            ),
            ("message_stop", serde_json::json!({"type":"message_stop"})),
        ];
        let sse = events.iter().map(|(name, data)| format!("event: {name}\ndata: {data}\n\n")).collect::<String>();
        Mock::given(method("POST"))
            .and(path("/v1/messages"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(sse, "text/event-stream"))
            .mount(&server)
            .await;
        let handle =
            ProviderHandle::new(ProviderId::CommandCode, "cc-test-key", Some(&format!("{}/v1", server.uri()))).unwrap();
        let model = handle.completion_model("claude-sonnet-4-5");
        let mut stream = model.stream(CompletionRequest::new("hello")).unwrap();
        while stream.next().await.is_some() {}
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 1);
        let headers = &requests[0].headers;
        assert_eq!(headers.get("authorization").unwrap().to_str().unwrap(), "Bearer cc-test-key");
        assert_eq!(headers.get("x-api-key").unwrap().to_str().unwrap(), "cc-test-key");
    }

    #[tokio::test]
    async fn an_account_proxy_lists_every_vendor_s_models_and_checks_its_client_key() {
        use wiremock::{
            matchers::{method, path},
            Mock, MockServer, ResponseTemplate,
        };
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "object": "list",
                "data": [
                    {"id":"gpt-5-codex","object":"model","created":1,"owned_by":"openai"},
                    {"id":"claude-sonnet-4-5","object":"model","created":1,"owned_by":"anthropic"},
                    {"id":"grok-4","object":"model","created":1,"owned_by":"xai"},
                    {"id":"muse-spark","object":"model","created":1,"owned_by":"meta"}
                ]
            })))
            .mount(&server)
            .await;
        let handle =
            ProviderHandle::new(ProviderId::Accounts, "client-key", Some(&format!("{}/v1", server.uri()))).unwrap();
        let ids: Vec<String> = handle.list_models().await.unwrap().into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["claude-sonnet-4-5", "gpt-5-codex", "grok-4", "muse-spark"]);
        assert!(handle.verify().await.unwrap().contains("CLIProxyAPI"));
        let requests = server.received_requests().await.unwrap();
        assert!(requests.iter().all(|r| r.headers.get("authorization").unwrap() == "Bearer client-key"));

        // Nothing listening: the user is told the proxy is unreachable, not that a key is wrong.
        let stopped = ProviderHandle::new(ProviderId::Accounts, "client-key", Some("http://127.0.0.1:9/v1")).unwrap();
        assert_eq!(stopped.verify().await.unwrap_err().kind, ProviderErrorKind::Network);
    }

    #[test]
    fn models_build_for_every_provider() {
        for id in ProviderId::ALL {
            let handle = ProviderHandle::new(id, "test-key", None).unwrap();
            let model = handle.completion_model("some-model");
            assert_eq!(model.id(), Some("some-model"), "{id:?}");
        }
        assert!(crate::security::endpoint::validate_endpoint(ProviderId::Accounts.default_endpoint()).is_ok());
        assert_eq!(known_context(ProviderId::Accounts, "claude-sonnet-4-5"), Some(200_000));
        assert_eq!(known_context(ProviderId::Accounts, "gpt-5-codex"), Some(200_000));
        assert_eq!(known_context(ProviderId::Accounts, "grok-4"), None);
        // OpenCode Go / Command Code list only ids (no context_length), so built-ins must
        // cover them or every model falls back to 4096 and Prime reports a budget error.
        assert_eq!(ProviderId::CommandCode.default_endpoint(), "https://api.commandcode.ai/provider/v1");
        assert_eq!(known_context(ProviderId::OpenCodeGo, "beam-free"), Some(1_048_576));
        assert!(known_context(ProviderId::OpenCodeGo, "some-new-zen-model").unwrap_or(0) >= 128_000);
        assert!(known_context(ProviderId::CommandCode, "deepseek-v4").unwrap_or(0) >= 128_000);
        assert!(known_context(ProviderId::CommandCode, "some-new-model").unwrap_or(0) >= 128_000);
        // A custom OpenAI endpoint switches to the Chat Completions route.
        let handle = ProviderHandle::new(ProviderId::OpenAi, "k", Some("http://127.0.0.1:9/v1")).unwrap();
        assert_eq!(handle.completion_model("local").id(), Some("local"));
    }
}
