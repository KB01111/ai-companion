use super::types::VectorConfig;
use crate::{
    agent::providers::{endpoint_overrides, ProviderHandle},
    error::{AppError, AppResult},
    security::{
        redact::redact_with,
        secrets::{provider_account, SecretStore},
    },
    storage::Db,
};
use async_trait::async_trait;
use std::sync::Arc;

#[async_trait]
pub trait EmbeddingProvider: Send + Sync {
    async fn embed(&self, text: &str, config: &VectorConfig) -> AppResult<Vec<f32>>;
}

/// An originating agent run may add its own family budget, provider guard and accounting.
#[async_trait]
pub(crate) trait MemoryEmbeddingHost: Send + Sync {
    async fn embed_memory(
        &self,
        provider: &dyn EmbeddingProvider,
        text: &str,
        config: &VectorConfig,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> AppResult<Vec<f32>>;
}

/// Uses the same endpoint overrides, provider clients and credentials as chat. A loopback
/// OpenAI-compatible server can serve a local model without a new inference dependency.
pub struct ProviderEmbeddings {
    pub db: Db,
    pub secrets: Arc<dyn SecretStore>,
}

#[async_trait]
impl EmbeddingProvider for ProviderEmbeddings {
    async fn embed(&self, text: &str, config: &VectorConfig) -> AppResult<Vec<f32>> {
        if text.trim().is_empty() || text.len() > 1_000_000 {
            return Err(AppError::InvalidInput("embedding text must be nonempty and at most 1 MB".into()));
        }
        let embedding = config
            .embedding
            .as_ref()
            .ok_or_else(|| AppError::NotConfigured("configure an embedding provider or supply a vector".into()))?;
        let overrides = self.db.call(|c| endpoint_overrides(c)).await?;
        let store = self.secrets.clone();
        let account = provider_account(embedding.provider.as_str());
        let key = tokio::task::spawn_blocking(move || store.get(&account))
            .await
            .map_err(|_| AppError::Internal("credential task failed".into()))??
            .ok_or_else(|| {
                AppError::NotConfigured(
                    "save the embedding provider API key first (a local server may use a placeholder key)".into(),
                )
            })?;
        let provider = ProviderHandle::new(
            embedding.provider,
            &key,
            overrides.get(embedding.provider.as_str()).map(String::as_str),
        )?;
        let result = provider
            .embedding_model(&embedding.model, config.dimension as usize)?
            .embed_text(text)
            .await
            .map_err(|e| AppError::Internal(redact_with(&format!("embedding provider failed: {e}"), &[&key])))?;
        let vector: Vec<f32> = result.vec.into_iter().map(|v| v as f32).collect();
        config.validate_vector(&vector)?;
        Ok(vector)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        agent::providers::ProviderId,
        security::secrets::MemoryStore,
        vector::types::{Distance, EmbeddingConfig},
    };
    use wiremock::{
        matchers::{body_partial_json, header, method, path},
        Mock, MockServer, ResponseTemplate,
    };

    #[tokio::test]
    async fn embedding_reuses_provider_endpoint_and_key_and_rejects_wrong_dimension() {
        let server = MockServer::start().await;
        let db = Db::open_in_memory().unwrap();
        let endpoint = format!("{}/v1", server.uri());
        db.call(move |c| {
            crate::storage::kv::set(c, crate::agent::providers::ENDPOINTS_KEY, &serde_json::json!({"openai":endpoint}))
        })
        .await
        .unwrap();
        let secrets = Arc::new(MemoryStore::default());
        secrets.set(&provider_account("openai"), "test-embedding-key").unwrap();
        let provider = ProviderEmbeddings { db, secrets };
        let config = VectorConfig {
            dimension: 2,
            distance: Distance::Cosine,
            embedding: Some(EmbeddingConfig { provider: ProviderId::OpenAi, model: "text-embedding-3-small".into() }),
            remote: None,
        };
        Mock::given(method("POST"))
            .and(path("/v1/embeddings"))
            .and(header("authorization", "Bearer test-embedding-key"))
            .and(body_partial_json(serde_json::json!({"model":"text-embedding-3-small","dimensions":2})))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "object":"list","data":[{"object":"embedding","index":0,"embedding":[1.,0.]}],
                "model":"text-embedding-3-small","usage":{"prompt_tokens":1,"total_tokens":1}
            })))
            .expect(1)
            .mount(&server)
            .await;
        assert_eq!(provider.embed("owned text", &config).await.unwrap(), vec![1., 0.]);
        server.verify().await;
        server.reset().await;
        Mock::given(path("/v1/embeddings")).respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "object":"list","data":[{"object":"embedding","index":0,"embedding":[1.]}],"model":"text-embedding-3-small","usage":{"prompt_tokens":1,"total_tokens":1}
        }))).mount(&server).await;
        assert!(provider.embed("owned text", &config).await.is_err());
    }
}
