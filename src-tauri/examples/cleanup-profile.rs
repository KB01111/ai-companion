//! Test launcher cleanup only. Never accepts a default credential service.
use ai_companion_lib::security::secrets::{delete_provider_credentials, KeyringStore};
fn main() {
    let namespace = std::env::args().nth(1).expect("isolated namespace required");
    assert!(namespace.starts_with("e2e-"), "only E2E-owned services may be cleaned");
    let store = KeyringStore::from_namespace(Some(&namespace)).expect("valid isolated namespace");
    delete_provider_credentials(&store).expect("isolated provider credential cleanup failed");
}
