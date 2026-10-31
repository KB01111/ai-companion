//! Managed application state. Each piece is registered separately with Tauri so commands only
//! take what they need.

use std::sync::Arc;

use crate::security::secrets::SecretStore;

/// Credential storage (Windows Credential Manager in production).
pub struct Secrets(pub Arc<dyn SecretStore>);

/// Marker kept for command signatures; provider traffic goes through Rig's shared HTTP client.
#[derive(Default)]
pub struct Http;
