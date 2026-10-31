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
    fn entry(account: &str) -> AppResult<keyring::Entry> {
        keyring::Entry::new(SERVICE, account)
            .map_err(|e| AppError::Security(format!("credential store unavailable: {e}")))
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
        self.0.lock().unwrap().insert(account.into(), secret.into());
        Ok(())
    }
    fn get(&self, account: &str) -> AppResult<Option<String>> {
        Ok(self.0.lock().unwrap().get(account).cloned())
    }
    fn delete(&self, account: &str) -> AppResult<()> {
        self.0.lock().unwrap().remove(account);
        Ok(())
    }
}

pub fn provider_account(provider: &str) -> String {
    format!("provider:{provider}:api-key")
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
