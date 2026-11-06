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
            if e.provider == ProviderId::Anthropic || e.model.trim().is_empty() || e.model.len() > 256 {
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
pub struct ConfigureRequest {
    pub config: VectorConfig,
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
}

pub fn canonical_id(id: &str) -> AppResult<String> {
    uuid::Uuid::parse_str(id)
        .map(|id| id.to_string())
        .map_err(|_| AppError::InvalidInput("vector id must be a UUID".into()))
}

impl Record {
    pub fn validate(&self, config: &VectorConfig) -> AppResult<()> {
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
    pub config: Option<VectorConfig>,
    pub configured: bool,
    pub remote_enabled: bool,
    pub pending: u32,
    pub attempts: u32,
    pub next_retry_ms: Option<i64>,
    pub last_scroll_ms: Option<i64>,
    pub last_error: Option<String>,
}
