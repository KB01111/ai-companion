use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{
    agent::providers::ProviderId,
    error::{AppError, AppResult},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Distance {
    Cosine,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EmbeddingConfig {
    pub provider: ProviderId,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteConfig {
    /// Qdrant Cloud gRPC endpoint, typically https://cluster.cloud.qdrant.io:6334.
    pub endpoint: String,
    pub collection: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VectorConfig {
    pub dimension: u32,
    pub distance: Distance,
    pub embedding: Option<EmbeddingConfig>,
    pub remote: Option<RemoteConfig>,
}

impl VectorConfig {
    pub fn validate_change(&self, next: &Self) -> AppResult<()> {
        if self.dimension != next.dimension
            || self.distance != next.distance
            || self.embedding != next.embedding
            || self.remote.as_ref().is_some_and(|remote| Some(remote) != next.remote.as_ref())
        {
            return Err(AppError::InvalidInput(
                "vector dimension, metric and model are immutable; an attached Qdrant collection cannot be replaced"
                    .into(),
            ));
        }
        Ok(())
    }
    pub fn validate(&self) -> AppResult<()> {
        if !(1..=65536).contains(&self.dimension) {
            return Err(AppError::InvalidInput("vector dimension must be between 1 and 65536".into()));
        }
        if let Some(e) = &self.embedding {
            if matches!(
                e.provider,
                ProviderId::Anthropic
                    | ProviderId::Accounts
                    | ProviderId::OpenCodeGo
                    | ProviderId::CommandCode
                    | ProviderId::LocalAi
            ) || e.model.trim().is_empty()
                || e.model.len() > 256
            {
                return Err(AppError::InvalidInput(
                    "embeddings require an OpenAI-compatible provider and model".into(),
                ));
            }
        }
        if let Some(remote) = &self.remote {
            super::remote::validate_config(remote)?;
        }
        Ok(())
    }

    pub fn validate_vector(&self, vector: &[f32]) -> AppResult<()> {
        let norm: f32 = vector.iter().map(|v| v * v).sum();
        if vector.len() != self.dimension as usize
            || vector.iter().any(|v| !v.is_finite())
            || !norm.is_finite()
            || norm == 0.0
        {
            return Err(AppError::InvalidInput(
                "vector must have the configured dimension, finite values and a finite, nonzero cosine norm".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpsertRequest {
    pub id: String,
    pub text: String,
    pub source: String,
    pub vector: Option<Vec<f32>>,
    pub updated_at_ms: Option<i64>,
    /// Required on first use. Dimension/model are immutable; a remote can be attached later.
    pub config: Option<VectorConfig>,
    /// Written only to SecretStore; never persisted or included in responses.
    pub remote_api_key: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SearchRequest {
    pub text: Option<String>,
    pub vector: Option<Vec<f32>>,
    pub limit: u32,
}

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeleteRequest {
    pub id: String,
    pub updated_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Record {
    pub id: String,
    pub vector: Vec<f32>,
    pub text: String,
    pub source: String,
    pub updated_at_ms: i64,
    pub deleted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<MemoryVectorMetadata>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MemoryVectorMetadata {
    pub version: u32,
    pub memory_id: String,
    pub revision: i64,
    pub profile_id: Option<String>,
    pub export_profile_id: String,
    pub scope: String,
    pub scope_id: Option<String>,
    pub project_id: Option<String>,
    pub workspace_id: Option<String>,
    pub kind: crate::storage::context::MemoryKind,
    pub source_ids: Vec<String>,
    pub source_conversation_id: Option<String>,
    pub source_message_id: Option<String>,
    pub record_hash: String,
    pub destination_hash: String,
}
impl MemoryVectorMetadata {
    pub(crate) fn content_hash(&self, text: &str) -> String {
        crate::agent::tools::hash_params(&serde_json::json!({"id":self.memory_id,"revision":self.revision,
            "body":text,"profile":self.profile_id,"scope":self.scope,"scopeId":self.scope_id,
            "project":self.project_id,"workspace":self.workspace_id,"kind":self.kind,
            "sourceIds":self.source_ids,"sourceConversation":self.source_conversation_id,"sourceMessage":self.source_message_id}))
    }
    pub fn validate(&self) -> AppResult<()> {
        fn id(value: &str, max: usize) -> bool {
            !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
        }
        fn hash(value: &str) -> bool {
            value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        }
        if self.version != 1
            || self.revision < 1
            || !id(&self.memory_id, 200)
            || !id(&self.export_profile_id, 64)
            || !["chat", "project", "profile", "global", "shared"].contains(&self.scope.as_str())
            || self.profile_id.as_ref().is_some_and(|value| !id(value, 64))
            || [&self.scope_id, &self.project_id, &self.source_conversation_id, &self.source_message_id]
                .into_iter()
                .flatten()
                .any(|value| !id(value, 200))
            || self.workspace_id.as_ref().is_some_and(|value| !id(value, 4096))
            || self.source_ids.len() > 32
            || self.source_ids.iter().any(|value| !id(value, 512))
            || !hash(&self.record_hash)
            || !hash(&self.destination_hash)
        {
            return Err(AppError::InvalidInput("Invalid memory vector metadata.".into()));
        }
        Ok(())
    }
}

pub fn canonical_id(id: &str) -> AppResult<String> {
    uuid::Uuid::parse_str(id)
        .map(|id| id.to_string())
        .map_err(|_| AppError::InvalidInput("vector id must be a UUID".into()))
}

impl Record {
    pub fn validate(&self, config: &VectorConfig) -> AppResult<()> {
        if let Some(memory) = &self.memory {
            memory.validate()?;
            if self.text.len() > 2000 || (!self.deleted && self.text.trim().is_empty()) {
                return Err(AppError::InvalidInput("Memory vector text exceeds the approved memory limit.".into()));
            }
            if !self.deleted && memory.content_hash(&self.text) != memory.record_hash {
                return Err(AppError::InvalidInput("Memory vector content does not match its metadata.".into()));
            }
        }
        if canonical_id(&self.id)? != self.id
            || !(0..=9_007_199_254_740_990).contains(&self.updated_at_ms)
            || self.text.len() > 1_000_000
            || self.source.len() > 4096
        {
            return Err(AppError::InvalidInput("invalid vector record id, timestamp or text size".into()));
        }
        config.validate_vector(&self.vector)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WriteResult {
    pub id: String,
    pub updated_at_ms: i64,
    pub applied: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub id: String,
    pub text: String,
    pub source: String,
    pub updated_at_ms: i64,
    pub distance: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub configured: bool,
    pub remote_enabled: bool,
    pub pending: u32,
    pub attempts: u32,
    pub next_retry_ms: Option<i64>,
    pub last_scroll_ms: Option<i64>,
    pub last_error: Option<String>,
}
