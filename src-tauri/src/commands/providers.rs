//! Provider credentials, connectivity tests and model discovery (all through Rig's clients).
//!
//! API keys go straight into the Windows Credential Manager. No command ever returns a key; the
//! frontend can only learn whether one exists.

use std::collections::HashMap;

use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, State};

use crate::{
    agent::providers::{endpoint_overrides, ModelInfo, ProviderError, ProviderHandle, ProviderId, ENDPOINTS_KEY},
    error::{AppError, AppResult, CmdResult},
    security::{endpoint::validate_endpoint, secrets::provider_account},
    state::Secrets,
    storage::{kv, now_ms, Db},
};

const MODEL_CACHE_TTL_MS: i64 = 6 * 60 * 60 * 1000;

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProviderStatus {
    pub id: ProviderId,
    pub label: String,
    pub has_key: bool,
    pub endpoint: String,
    pub default_endpoint: String,
    pub custom_endpoint: bool,
}

fn validate_key(key: &str) -> AppResult<&str> {
    let key = key.trim();
    if key.is_empty() {
        return Err(AppError::InvalidInput("the API key is empty".into()));
    }
    if key.len() > 512 {
        return Err(AppError::InvalidInput("the API key is too long".into()));
    }
    if key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(AppError::InvalidInput("the API key must not contain spaces or line breaks".into()));
    }
    Ok(key)
}

fn handle_for(db: &Db, id: ProviderId, key: &str) -> AppResult<ProviderHandle> {
    let overrides = db.with(|c| endpoint_overrides(c))?;
    ProviderHandle::new(id, key, overrides.get(id.as_str()).map(String::as_str))
}

#[tauri::command]
#[specta::specta]
pub async fn list_providers(db: State<'_, Db>, secrets: State<'_, Secrets>) -> CmdResult<Vec<ProviderStatus>> {
    let overrides = db.with(|c| endpoint_overrides(c))?;
    let mut out = Vec::new();
    for id in ProviderId::ALL {
        let custom = overrides.get(id.as_str()).cloned();
        out.push(ProviderStatus {
            id,
            label: id.label().to_string(),
            has_key: secrets.0.has(&provider_account(id.as_str()))?,
            endpoint: custom.clone().unwrap_or_else(|| id.default_endpoint().to_string()),
            default_endpoint: id.default_endpoint().to_string(),
            custom_endpoint: custom.is_some(),
        });
    }
    Ok(out)
}

#[tauri::command]
#[specta::specta]
pub async fn save_api_key(
    app: AppHandle,
    runtime: State<'_, crate::agent::runtime::AgentRuntime>,
    secrets: State<'_, Secrets>,
    provider: ProviderId,
    key: String,
) -> CmdResult<()> {
    let key = validate_key(&key)?.to_string();
    let secrets = secrets.0.clone();
    runtime.profile_operation(move |c| replace_key(c, secrets.as_ref(), provider, Some(&key))).await?;
    crate::shared_state::SharedStateChanged::Providers.broadcast(&app);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn remove_api_key(
    app: AppHandle,
    runtime: State<'_, crate::agent::runtime::AgentRuntime>,
    secrets: State<'_, Secrets>,
    provider: ProviderId,
) -> CmdResult<()> {
    let secrets = secrets.0.clone();
    runtime.profile_operation(move |c| replace_key(c, secrets.as_ref(), provider, None)).await?;
    crate::shared_state::SharedStateChanged::Providers.broadcast(&app);
    Ok(())
}

/// A random, non-secret generation separates opaque provider context across accounts. Commit it
/// before touching the credential store: a failed credential write must also invalidate old state.
pub(crate) fn replace_key(
    conn: &mut rusqlite::Connection,
    secrets: &dyn crate::security::secrets::SecretStore,
    provider: ProviderId,
    key: Option<&str>,
) -> AppResult<()> {
    let tx = conn.transaction()?;
    let mut epochs = kv::get::<HashMap<String, String>>(&tx, "providerCredentialEpochs")?.unwrap_or_default();
    epochs.insert(provider.as_str().into(), uuid::Uuid::new_v4().to_string());
    kv::set(&tx, "providerCredentialEpochs", &epochs)?;
    kv::clear_models(&tx, provider.as_str())?;
    tx.commit()?;
    match key {
        Some(key) => secrets.set(&provider_account(provider.as_str()), key),
        None => secrets.delete(&provider_account(provider.as_str())),
    }
}

/// Verify a key with the provider. A key typed in Settings can be tested before it is saved.
#[tauri::command]
#[specta::specta]
pub async fn test_provider(
    db: State<'_, Db>,
    secrets: State<'_, Secrets>,
    provider: ProviderId,
    key: Option<String>,
) -> CmdResult<String> {
    let key = match key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        Some(k) => validate_key(k)?.to_string(),
        None => secrets
            .0
            .get(&provider_account(provider.as_str()))?
            .ok_or_else(|| AppError::from(ProviderError::not_configured(provider)))?,
    };
    Ok(handle_for(&db, provider, &key)?.verify().await.map_err(AppError::from)?)
}

#[tauri::command]
#[specta::specta]
pub async fn list_models(
    db: State<'_, Db>,
    secrets: State<'_, Secrets>,
    provider: ProviderId,
    refresh: bool,
) -> CmdResult<Vec<ModelInfo>> {
    let name = provider.as_str().to_string();
    let cached = db
        .call({
            let name = name.clone();
            move |c| kv::cached_models(c, &name)
        })
        .await?
        .and_then(|(at, json)| serde_json::from_str::<Vec<ModelInfo>>(&json).ok().map(|m| (at, m)));

    if let Some((at, models)) = &cached {
        if !refresh && now_ms() - at < MODEL_CACHE_TTL_MS {
            return Ok(models.clone());
        }
    }

    let Some(key) = secrets.0.get(&provider_account(provider.as_str()))? else {
        return match cached {
            Some((_, models)) => Ok(models),
            None => Err(AppError::from(ProviderError::not_configured(provider)).into()),
        };
    };

    match handle_for(&db, provider, &key)?.list_models().await {
        Ok(models) => {
            let json = serde_json::to_string(&models).map_err(AppError::from)?;
            db.call(move |c| kv::store_models(c, &name, &json)).await?;
            Ok(models)
        }
        // A stale list beats no list when the network is down.
        Err(e) if cached.is_some() && e.retryable() => Ok(cached.map(|(_, m)| m).unwrap_or_default()),
        Err(e) => Err(AppError::from(e).into()),
    }
}

/// Save (or with `None`, clear) a provider's base URL and drop its cached model list.
pub(crate) fn store_endpoint(
    conn: &mut rusqlite::Connection,
    provider: ProviderId,
    endpoint: Option<String>,
) -> AppResult<()> {
    let tx = conn.transaction()?;
    let mut map = kv::get::<HashMap<String, String>>(&tx, ENDPOINTS_KEY)?.unwrap_or_default();
    match endpoint {
        Some(e) => map.insert(provider.as_str().to_string(), e),
        None => map.remove(provider.as_str()),
    };
    kv::set(&tx, ENDPOINTS_KEY, &map)?;
    kv::clear_models(&tx, provider.as_str())?;
    tx.commit()?;
    Ok(())
}

/// Point a provider at a different base URL (for example an OpenAI-compatible local server).
/// `None` restores the default.
#[tauri::command]
#[specta::specta]
pub async fn set_provider_endpoint(
    app: AppHandle,
    runtime: State<'_, crate::agent::runtime::AgentRuntime>,
    provider: ProviderId,
    endpoint: Option<String>,
) -> CmdResult<()> {
    let cleaned = endpoint.as_deref().map(str::trim).filter(|e| !e.is_empty()).map(str::to_string);
    if let Some(e) = &cleaned {
        validate_endpoint(e)?;
    }
    runtime.profile_operation(move |c| store_endpoint(c, provider, cleaned)).await?;
    crate::shared_state::SharedStateChanged::Providers.broadcast(&app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_changes_rotate_a_nonsecret_epoch_before_the_vault_mutation() {
        use crate::security::secrets::{MemoryStore, SecretStore};
        let db = Db::open_in_memory().unwrap();
        let vault = MemoryStore::default();
        db.with(|conn| {
            kv::set(conn, "providerCredentialEpochs", &serde_json::json!({"anthropic":"other-account"}))?;
            kv::store_models(conn, "openai", "[]")?;
            replace_key(conn, &vault, ProviderId::OpenAi, Some("private-fixture-key"))?;
            let first = kv::get::<HashMap<String, String>>(conn, "providerCredentialEpochs")?.unwrap();
            assert!(uuid::Uuid::parse_str(&first["openai"]).is_ok());
            assert_eq!(first["anthropic"], "other-account");
            assert!(kv::cached_models(conn, "openai")?.is_none());
            assert_eq!(vault.get(&provider_account("openai"))?.as_deref(), Some("private-fixture-key"));
            replace_key(conn, &vault, ProviderId::OpenAi, None)?;
            let second = kv::get::<HashMap<String, String>>(conn, "providerCredentialEpochs")?.unwrap();
            assert_ne!(first["openai"], second["openai"]);
            assert!(!serde_json::to_string(&second)?.contains("private-fixture-key"));
            assert!(!vault.has(&provider_account("openai"))?);

            struct FailedVault;
            impl SecretStore for FailedVault {
                fn set(&self, _: &str, _: &str) -> AppResult<()> {
                    Err(AppError::Security("fixture unavailable vault".into()))
                }
                fn get(&self, _: &str) -> AppResult<Option<String>> {
                    Ok(None)
                }
                fn delete(&self, _: &str) -> AppResult<()> {
                    Err(AppError::Security("fixture unavailable vault".into()))
                }
            }
            assert!(replace_key(conn, &FailedVault, ProviderId::OpenAi, Some("never-stored")).is_err());
            let failed = kv::get::<HashMap<String, String>>(conn, "providerCredentialEpochs")?.unwrap();
            assert_ne!(second["openai"], failed["openai"], "a failed vault write cannot leave old state eligible");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn key_validation() {
        assert_eq!(validate_key("  sk-abc123  ").unwrap(), "sk-abc123");
        assert!(validate_key("").is_err());
        assert!(validate_key("   ").is_err());
        assert!(validate_key("has space").is_err());
        assert!(validate_key("line\nbreak").is_err());
        assert!(validate_key(&"x".repeat(513)).is_err());
    }
}
