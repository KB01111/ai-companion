//! Explicit capability services. These credentials never enter custom chat endpoints.
use crate::{
    error::{AppError, AppResult},
    security::secrets::SecretStore,
    storage::{kv, Db},
};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CapabilityService {
    Openai,
    Tavily,
}
impl CapabilityService {
    pub fn account(self) -> &'static str {
        match self {
            Self::Openai => "capability:openai:api-key",
            Self::Tavily => "capability:tavily:api-key",
        }
    }
    pub fn endpoint(self) -> &'static str {
        match self {
            Self::Openai => "https://api.openai.com/v1/models",
            Self::Tavily => "https://api.tavily.com/usage",
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityProfile {
    pub openai_key_set: bool,
    pub tavily_key_set: bool,
    pub vision_model: Option<String>,
    pub transcription_model: String,
    pub realtime_model: String,
    pub image_model: String,
}
pub fn profile(db: &Db, secrets: &dyn SecretStore) -> AppResult<CapabilityProfile> {
    Ok(CapabilityProfile {
        openai_key_set: secrets.has(CapabilityService::Openai.account())?,
        tavily_key_set: secrets.has(CapabilityService::Tavily.account())?,
        vision_model: db.with(|c| kv::get(c, "capabilityVisionModel"))?,
        transcription_model: "gpt-transcribe".into(),
        realtime_model: "gpt-realtime-2.1-mini".into(),
        image_model: "gpt-image-2.5-sunburst".into(),
    })
}
pub fn validate_key(key: &str) -> AppResult<String> {
    let key = key.trim();
    if key.is_empty() || key.len() > 512 || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(AppError::InvalidInput("Enter an API key without spaces or line breaks.".into()));
    }
    Ok(key.into())
}
pub fn credential(secrets: &dyn SecretStore, service: CapabilityService) -> AppResult<String> {
    secrets.get(service.account())?.ok_or_else(|| {
        AppError::NotConfigured("Set up this capability service in Settings > Providers > Capability services.".into())
    })
}
pub async fn test_connection(service: CapabilityService, key: &str) -> AppResult<Vec<String>> {
    test_at(service, key, service.endpoint()).await
}
async fn test_at(service: CapabilityService, key: &str, endpoint: &str) -> AppResult<Vec<String>> {
    let key = validate_key(key)?;
    // No redirects: even an official server cannot redirect this service credential elsewhere.
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|_| AppError::Internal("Could not start the service connection.".into()))?;
    let mut response = client.get(endpoint).bearer_auth(key).send().await.map_err(|_| {
        AppError::InvalidInput(
            "Could not connect to the capability service. Check your connection and try again.".into(),
        )
    })?;
    if !response.status().is_success() {
        return Err(AppError::InvalidInput(format!(
            "Service connection failed (HTTP {}). Check this service's key and account access.",
            response.status().as_u16()
        )));
    }
    let mut body = Vec::new();
    while let Some(chunk) =
        response.chunk().await.map_err(|_| AppError::InvalidInput("Service response was interrupted.".into()))?
    {
        if body.len() + chunk.len() > 2 * 1024 * 1024 {
            return Err(AppError::InvalidInput("Service response exceeded the size limit.".into()));
        }
        body.extend_from_slice(&chunk);
    }
    let value: serde_json::Value = serde_json::from_slice(&body)
        .map_err(|_| AppError::InvalidInput("Service returned an invalid response.".into()))?;
    if service == CapabilityService::Tavily {
        if !value.get("key").is_some_and(|v| v.is_object()) {
            return Err(AppError::InvalidInput("Service returned an unexpected usage response.".into()));
        }
        return Ok(vec![]);
    }
    let rows = value
        .get("data")
        .and_then(|v| v.as_array())
        .ok_or_else(|| AppError::InvalidInput("Service returned an unexpected model catalogue.".into()))?;
    let mut models: Vec<String> = rows
        .iter()
        .filter_map(|v| v.get("id").and_then(|v| v.as_str()))
        .filter(|id| {
            id.len() <= 160
                && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                && ["gpt-4o", "gpt-4.1", "gpt-5"].iter().any(|p| id.starts_with(p))
                && !["audio", "transcribe", "realtime", "tts"].iter().any(|p| id.contains(p))
        })
        .take(1000)
        .map(str::to_owned)
        .collect();
    models.sort();
    models.dedup();
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::{
        matchers::{header, method, path},
        Mock, MockServer, ResponseTemplate,
    };
    #[tokio::test]
    async fn connection_uses_only_explicit_service_key_and_bounds_errors() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/models"))
            .and(header("authorization", "Bearer service-only-key"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"data":[{"id":"gpt-4.1"},{"id":"text-embedding-3-large"}]})),
            )
            .mount(&server)
            .await;
        assert_eq!(
            test_at(CapabilityService::Openai, "service-only-key", &format!("{}/models", server.uri())).await.unwrap(),
            vec!["gpt-4.1"]
        );
        Mock::given(path("/fail"))
            .respond_with(ResponseTemplate::new(401).set_body_string("secret request body service-only-key"))
            .mount(&server)
            .await;
        let error = test_at(CapabilityService::Tavily, "service-only-key", &format!("{}/fail", server.uri()))
            .await
            .unwrap_err()
            .to_string();
        assert!(!error.contains("service-only-key") && !error.contains("request body"));
    }
    #[test]
    fn chat_credentials_do_not_enable_capabilities_and_defaults_are_stable() {
        let db = Db::open_in_memory().unwrap();
        let store = crate::security::secrets::MemoryStore::default();
        store.set("provider:openai:api-key", "chat-only-key").unwrap();
        let p = profile(&db, &store).unwrap();
        assert!(!p.openai_key_set);
        assert!(p.vision_model.is_none());
        assert_eq!(p.transcription_model, "gpt-transcribe");
        assert_eq!(p.realtime_model, "gpt-realtime-2.1-mini");
        assert_eq!(p.image_model, "gpt-image-2.5-sunburst");
        assert!(credential(&store, CapabilityService::Openai).is_err());
    }
}
