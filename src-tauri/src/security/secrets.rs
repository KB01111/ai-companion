//! Credential storage.
//!
//! API keys live exclusively in the Windows Credential Manager (via the `keyring` crate). They
//! never touch SQLite, the settings table, logs, or IPC responses: the frontend can only learn
//! *whether* a key exists.

use std::{collections::HashMap, sync::Mutex};

use crate::error::{AppError, AppResult};

const SERVICE: &str = "ai-companion";

pub trait SecretStore: Send + Sync {
    fn set(&self, account: &str, secret: &str) -> AppResult<()>;
    fn get(&self, account: &str) -> AppResult<Option<String>>;
    fn delete(&self, account: &str) -> AppResult<()>;

    fn has(&self, account: &str) -> AppResult<bool> {
        Ok(self.get(account)?.is_some())
    }
}

/// Windows Credential Manager backed store.
#[derive(Default)]
pub struct KeyringStore;

impl KeyringStore {
    pub fn from_namespace(namespace: Option<&str>) -> AppResult<NamespacedKeyringStore> {
        let service = match namespace {
            None => SERVICE.to_string(),
            Some(value)
                if !value.is_empty()
                    && value.len() <= 80
                    && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') =>
            {
                format!("{SERVICE}:profile:{value}")
            }
            _ => {
                return Err(AppError::InvalidInput(
                    "HELIOS_AI_CREDENTIAL_NAMESPACE must contain 1-80 letters, digits, hyphens or underscores.".into(),
                ))
            }
        };
        Ok(NamespacedKeyringStore { service })
    }
    fn entry(account: &str) -> AppResult<keyring::Entry> {
        keyring::Entry::new(SERVICE, account)
            .map_err(|e| AppError::Security(format!("credential store unavailable: {e}")))
    }
}

/// Explicit isolated profile; never falls back to the default service when a key is absent.
pub struct NamespacedKeyringStore {
    service: String,
}
impl SecretStore for NamespacedKeyringStore {
    fn set(&self, account: &str, secret: &str) -> AppResult<()> {
        keyring::Entry::new(&self.service, account)
            .and_then(|e| e.set_password(secret))
            .map_err(|e| AppError::Security(e.to_string()))
    }
    fn get(&self, account: &str) -> AppResult<Option<String>> {
        match keyring::Entry::new(&self.service, account).and_then(|e| e.get_password()) {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(AppError::Security(e.to_string())),
        }
    }
    fn delete(&self, account: &str) -> AppResult<()> {
        match keyring::Entry::new(&self.service, account).and_then(|e| e.delete_credential()) {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(AppError::Security(e.to_string())),
        }
    }
}

impl SecretStore for KeyringStore {
    fn set(&self, account: &str, secret: &str) -> AppResult<()> {
        Self::entry(account)?
            .set_password(secret)
            .map_err(|e| AppError::Security(format!("could not save credential: {e}")))
    }

    fn get(&self, account: &str) -> AppResult<Option<String>> {
        match Self::entry(account)?.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(AppError::Security(format!("could not read credential: {e}"))),
        }
    }

    fn delete(&self, account: &str) -> AppResult<()> {
        match Self::entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(AppError::Security(format!("could not delete credential: {e}"))),
        }
    }
}

/// In-memory store for tests and fixtures. Never used in the shipped application.
#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, String>>);

impl SecretStore for MemoryStore {
    fn set(&self, account: &str, secret: &str) -> AppResult<()> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(account.into(), secret.into());
        Ok(())
    }
    fn get(&self, account: &str) -> AppResult<Option<String>> {
        Ok(self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(account).cloned())
    }
    fn delete(&self, account: &str) -> AppResult<()> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(account);
        Ok(())
    }
}

pub fn provider_account(provider: &str) -> String {
    format!("provider:{provider}:api-key")
}

pub fn delete_provider_credentials(store: &dyn SecretStore) -> AppResult<()> {
    for account in ["capability:openai:api-key", "capability:tavily:api-key", crate::vector::remote::KEY_ACCOUNT] {
        store.delete(account)?;
    }
    for provider in crate::agent::providers::ProviderId::ALL {
        store.delete(&provider_account(provider.as_str()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_roundtrip() {
        let s = MemoryStore::default();
        assert!(!s.has("a").unwrap());
        s.set("a", "secret-value").unwrap();
        assert_eq!(s.get("a").unwrap().as_deref(), Some("secret-value"));
        s.delete("a").unwrap();
        s.delete("a").unwrap(); // deleting a missing credential is not an error
        assert!(s.get("a").unwrap().is_none());
    }

    #[test]
    fn account_names_are_namespaced() {
        assert_eq!(provider_account("openai"), "provider:openai:api-key");
    }

    #[test]
    fn explicit_reset_removes_capability_accounts_without_touching_other_secrets() {
        let s = MemoryStore::default();
        s.set("capability:openai:api-key", "capability-secret").unwrap();
        s.set("capability:tavily:api-key", "tavily-secret").unwrap();
        s.set(crate::vector::remote::KEY_ACCOUNT, "qdrant-secret").unwrap();
        s.set("unrelated", "keep").unwrap();
        delete_provider_credentials(&s).unwrap();
        assert!(!s.has("capability:openai:api-key").unwrap());
        assert!(!s.has("capability:tavily:api-key").unwrap());
        assert!(!s.has(crate::vector::remote::KEY_ACCOUNT).unwrap());
        assert!(s.has("unrelated").unwrap());
    }

    #[test]
    fn isolated_service_is_explicit_and_never_uses_default() {
        assert_eq!(KeyringStore::from_namespace(None).unwrap().service, SERVICE);
        assert_eq!(KeyringStore::from_namespace(Some("test-123")).unwrap().service, "ai-companion:profile:test-123");
        assert!(KeyringStore::from_namespace(Some("")).is_err());
        assert!(KeyringStore::from_namespace(Some("a/b")).is_err());
    }

    #[test]
    fn reset_deletes_only_provider_credentials_from_the_given_store() {
        let isolated = MemoryStore::default();
        let real = MemoryStore::default();
        real.set(&provider_account("openai"), "real-key").unwrap();
        for provider in crate::agent::providers::ProviderId::ALL {
            isolated.set(&provider_account(provider.as_str()), "test-key").unwrap();
        }
        isolated.set("unrelated", "leave alone").unwrap();
        delete_provider_credentials(&isolated).unwrap();
        for provider in crate::agent::providers::ProviderId::ALL {
            assert!(!isolated.has(&provider_account(provider.as_str())).unwrap());
        }
        assert!(isolated.has("unrelated").unwrap());
        assert!(real.has(&provider_account("openai")).unwrap());
    }

    /// Exercises the real Windows Credential Manager. Ignored by default so CI on locked-down
    /// runners does not depend on an interactive credential vault: run with `--ignored`.
    #[test]
    #[ignore]
    fn windows_credential_manager_roundtrip() {
        let s = KeyringStore;
        let account = format!("test:{}", uuid::Uuid::new_v4());
        s.set(&account, "test-secret").unwrap();
        assert_eq!(s.get(&account).unwrap().as_deref(), Some("test-secret"));
        s.delete(&account).unwrap();
        assert!(s.get(&account).unwrap().is_none());
    }
}
