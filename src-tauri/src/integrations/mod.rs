//! Configured MCP connectors. Remote metadata is never connection-health evidence.
pub mod client;
pub mod oauth;
pub(crate) mod transport;
use crate::{
    error::{AppError, AppResult},
    storage::Db,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use specta::Type;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Transport {
    Stdio { program: String, args: Vec<String>, secret_env: Option<String> },
    Https { endpoint: String, header: Option<String> },
}
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Connector {
    pub id: String,
    pub title: String,
    pub transport: Transport,
    pub oauth: Option<oauth::OAuthConfig>,
    /// Plugin-created connectors may only reach public network addresses; this is enforced on every connection.
    #[serde(default)]
    pub public_network_only: bool,
    pub enabled: bool,
    pub revision: u32,
    pub tools: Vec<RemoteTool>,
}
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteTool {
    pub name: String,
    pub native_name: String,
    pub description: String,
    pub schema: Value,
    pub enabled: bool,
}
pub fn validate(c: &Connector) -> AppResult<()> {
    if !uuid::Uuid::parse_str(&c.id).is_ok_and(|id| id.to_string() == c.id)
        || c.title.trim().is_empty()
        || c.title.len() > 100
        || c.tools.len() > 32
    {
        return Err(invalid());
    }
    match &c.transport {
        Transport::Stdio { program, args, secret_env } => {
            if !std::path::Path::new(program).is_absolute()
                || !std::path::Path::new(program).is_file()
                || args.len() > 32
                || args.iter().any(|a| a.len() > 2000)
                || c.oauth.is_some()
            {
                return Err(invalid());
            }
            if let Some(env) = secret_env {
                if env.is_empty()
                    || env.len() > 80
                    || !env.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                    || ["PATH", "SYSTEMROOT", "COMSPEC", "WINDIR"].contains(&env.as_str())
                {
                    return Err(invalid());
                }
            }
        }
        Transport::Https { endpoint, header } => {
            let u = crate::security::endpoint::validate_endpoint(endpoint)?;
            if u.fragment().is_some() || u.query().is_some() {
                return Err(invalid());
            }
            if let Some(h) = header {
                if !["authorization", "x-api-key", "api-key"].contains(&h.as_str()) {
                    return Err(invalid());
                }
            }
        }
    }
    if let Some(o) = &c.oauth {
        // OAuth discovery and token requests use their own HTTP client, which does not apply the
        // public-network-only resolver, so restricted (plugin) connectors cannot use it.
        if c.public_network_only {
            return Err(invalid());
        }
        o.validate()?;
    }
    let mut budget = 0;
    let mut names = std::collections::HashSet::new();
    for t in &c.tools {
        validate_schema(&t.schema)?;
        budget += t.schema.to_string().len() + t.description.len();
        if t.name.is_empty()
            || t.name.len() > 128
            || t.native_name != native_name(&c.id, &t.name)
            || !names.insert(&t.name)
            || t.description.len() > 1000
        {
            return Err(invalid());
        }
    }
    if budget > 64 * 1024 {
        return Err(invalid());
    }
    Ok(())
}
fn invalid() -> AppError {
    AppError::InvalidInput("Invalid connector configuration or bounded tool schema. Use an absolute executable or HTTPS endpoint and narrow tool permissions.".into())
}
pub fn native_name(id: &str, name: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("mcp_{}_{}", id.replace('-', ""), &hex::encode(Sha256::digest(name.as_bytes()))[..20])
}
pub fn validate_schema(s: &Value) -> AppResult<()> {
    fn safe(v: &Value, depth: usize) -> bool {
        if depth > 24 {
            return false;
        }
        match v {
            Value::Object(m) => m.iter().all(|(k, v)| {
                !["$ref", "$dynamicRef", "$defs", "definitions"].contains(&k.as_str()) && safe(v, depth + 1)
            }),
            Value::Array(a) => a.len() <= 128 && a.iter().all(|v| safe(v, depth + 1)),
            _ => true,
        }
    }
    if s.get("type").and_then(Value::as_str) != Some("object") || s.to_string().len() > 16 * 1024 || !safe(s, 0) {
        return Err(invalid());
    }
    Ok(())
}
pub fn list(db: &Db) -> AppResult<Vec<Connector>> {
    db.with(|c| {
        let mut q = c.prepare("SELECT config_json FROM mcp_connectors ORDER BY id")?;
        let raw = q.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        raw.into_iter().map(|r| serde_json::from_str(&r).map_err(AppError::from)).collect()
    })
}
pub fn get(db: &Db, id: &str) -> AppResult<Connector> {
    list(db)?.into_iter().find(|c| c.id == id).ok_or_else(|| AppError::NotFound("Connector no longer exists.".into()))
}
fn owner_enabled(db: &Db, id: &str) -> AppResult<bool> {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM plugin_connectors pc LEFT JOIN plugins p ON p.id=pc.plugin_id WHERE pc.connector_id=?1 AND (p.enabled IS NULL OR p.enabled<>1))",
            [id],
            |r| r.get(0),
        )?)
    })
}
pub fn store(db: &Db, c: &Connector) -> AppResult<()> {
    validate(c)?;
    db.with(|db| {
        db.execute(
            "INSERT INTO mcp_connectors VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET config_json=excluded.config_json",
            rusqlite::params![c.id, serde_json::to_string(c)?],
        )?;
        Ok(())
    })
}
pub fn account(id: &str) -> String {
    format!("connector:{id}:token")
}
#[derive(Serialize, Deserialize)]
struct BoundCredential {
    version: u32,
    binding: String,
    token: String,
}
fn destination_binding(c: &Connector) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(
        serde_json::json!({"connector":c.id,"transport":c.transport,"oauth":c.oauth}).to_string().as_bytes(),
    ))
}
pub(crate) fn requires_credential(c: &Connector) -> bool {
    match &c.transport {
        Transport::Stdio { secret_env, .. } => secret_env.is_some(),
        Transport::Https { header, .. } => header.is_some() || c.oauth.is_some(),
    }
}
pub(crate) fn credential(
    c: &Connector,
    secrets: &dyn crate::security::secrets::SecretStore,
) -> AppResult<Option<String>> {
    let Some(raw) = secrets.get(&account(&c.id))? else { return Ok(None) };
    let saved = serde_json::from_str::<BoundCredential>(&raw).ok();
    Ok(saved.filter(|s| s.version == 1 && s.binding == destination_binding(c)).map(|s| s.token))
}
fn store_credential(c: &Connector, token: &str, secrets: &dyn crate::security::secrets::SecretStore) -> AppResult<()> {
    secrets.set(
        &account(&c.id),
        &serde_json::to_string(&BoundCredential { version: 1, binding: destination_binding(c), token: token.into() })?,
    )
}
const ACCOUNT_INDEX: &str = "connector:account-index";
pub fn credential_accounts(db: &Db, secrets: &dyn crate::security::secrets::SecretStore) -> AppResult<Vec<String>> {
    let mut ids: Vec<String> = db.with(|c| Ok(crate::storage::kv::get(c, "connectorAccounts")?.unwrap_or_default()))?;
    if let Some(raw) = secrets.get(ACCOUNT_INDEX)? {
        let saved: Vec<String> = serde_json::from_str(&raw).map_err(|_| {
            AppError::Security(
                "The connector credential index is damaged. Preserve credentials before recovery.".into(),
            )
        })?;
        for id in saved {
            if uuid::Uuid::parse_str(&id).is_err() {
                return Err(invalid());
            }
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    Ok(ids)
}
fn track_account(db: &Db, secrets: &dyn crate::security::secrets::SecretStore, id: &str) -> AppResult<()> {
    let configured: std::collections::HashSet<_> = list(db)?.into_iter().map(|c| c.id).collect();
    let mut ids = vec![];
    for old in credential_accounts(db, secrets)? {
        if configured.contains(&old) || secrets.has(&account(&old))? {
            ids.push(old)
        }
    }
    if !ids.iter().any(|v| v == id) {
        if ids.len() >= 32 {
            return Err(AppError::InvalidInput("This profile retains at most 32 connector credential records. Remove unused connectors or reset retained credentials.".into()));
        }
        ids.push(id.into());
    }
    // This index survives a data-only reset/restore and contains identifiers, never tokens.
    secrets.set(ACCOUNT_INDEX, &serde_json::to_string(&ids)?)?;
    db.with(|c| crate::storage::kv::set(c, "connectorAccounts", &ids))
}
pub fn delete_credentials(db: &Db, secrets: &dyn crate::security::secrets::SecretStore) -> AppResult<()> {
    for id in credential_accounts(db, secrets)? {
        secrets.delete(&account(&id))?;
    }
    secrets.delete(ACCOUNT_INDEX)
}
#[cfg(test)]
mod validation_tests {
    use super::*;
    #[test]
    fn stable_names_are_bounded_and_do_not_trust_remote_names() {
        let id = uuid::Uuid::new_v4().to_string();
        let a = native_name(&id, "a/b!日本");
        assert!(a.len() <= 64 && a.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
        assert_eq!(a, native_name(&id, "a/b!日本"));
        assert_ne!(a, native_name(&id, "other"));
    }
    #[test]
    fn rejects_oversized_and_indirect_schemas() {
        assert!(validate_schema(&serde_json::json!({"type":"object","description":"x".repeat(17000)})).is_err());
        assert!(validate_schema(
            &serde_json::json!({"type":"object","properties":{"x":{"$ref":"https://evil/schema"}}})
        )
        .is_err());
    }
    #[test]
    fn rejects_http_and_relative_stdio_and_credential_urls() {
        let mut c = Connector {
            id: uuid::Uuid::new_v4().to_string(),
            title: "Fixture".into(),
            transport: Transport::Https { endpoint: "http://example.com/mcp".into(), header: None },
            oauth: None,
            public_network_only: false,
            enabled: true,
            revision: 1,
            tools: vec![],
        };
        assert!(validate(&c).is_err());
        c.transport = Transport::Stdio { program: "cmd".into(), args: vec![], secret_env: None };
        assert!(validate(&c).is_err());
    }
}
#[cfg(test)]
mod tests;
