//! Explicitly opt-in Windows Credential Manager qualification. Never the default service.
#![cfg(windows)]
use helios_ai_lib::security::secrets::{provider_account, KeyringStore, NamespacedKeyringStore, SecretStore};
struct Cleanup(NamespacedKeyringStore, String);
impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Err(error) = self.0.delete(&self.1) {
            eprintln!("isolated test credential cleanup failed: {error}");
        }
    }
}
#[test]
#[ignore = "explicit isolated OS credential-store mutation"]
fn isolated_windows_vault_roundtrip() {
    assert_eq!(helios_ai_lib::environment::read_string("TEST_ISOLATED_VAULT").unwrap().as_deref(), Some("1"));
    let namespace = format!("e2e-{}", uuid::Uuid::new_v4());
    let store = Cleanup(KeyringStore::from_namespace(Some(&namespace)).unwrap(), provider_account("openai"));
    eprintln!("isolated vault namespace: {namespace}");
    assert!(store.0.get(&store.1).unwrap().is_none());
    store.0.set(&store.1, "PUBLIC-ISOLATED-QUALIFICATION-VALUE").unwrap();
    assert!(store.0.get(&store.1).unwrap().as_deref() == Some("PUBLIC-ISOLATED-QUALIFICATION-VALUE"));
    store.0.delete(&store.1).unwrap();
    assert!(store.0.get(&store.1).unwrap().is_none());
    eprintln!("isolated provider entry deleted and absence verified: {namespace}");
}
