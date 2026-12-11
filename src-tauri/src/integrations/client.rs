//! Conversation-owned SDK sessions preserve protocol state without caching tool results.
use super::transport::{connect, Connection};
use super::*;
use crate::{
    agent::tools::*,
    security::{redact::redact_with, secrets::SecretStore},
};
use async_trait::async_trait;
use rmcp::model::{CallToolRequestParams, PaginatedRequestParams, Tool as RemoteToolDefinition};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub struct Registry {
    active: Mutex<HashMap<String, (String, CancellationToken)>>,
    known: Mutex<Vec<String>>,
    control: Mutex<()>,
    sessions: tokio::sync::Mutex<HashMap<String, Arc<Session>>>,
}
struct Session {
    service: tokio::sync::Mutex<Connection>,
    token: CancellationToken,
    revision: u32,
    owner: String,
    connector: String,
    used: Mutex<std::time::Instant>,
}
struct Active {
    registry: Arc<Registry>,
    id: String,
}
impl Drop for Active {
    fn drop(&mut self) {
        self.registry.active.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&self.id);
    }
}
impl Registry {
    async fn session(
        &self,
        c: &Connector,
        owner: &str,
        key: Option<&str>,
        token: &CancellationToken,
    ) -> AppResult<Arc<Session>> {
        let id = format!("{}:{owner}", c.id);
        let stale = {
            let mut sessions = self.sessions.lock().await;
            if let Some(s) = sessions.get(&id) {
                if !s.token.is_cancelled()
                    && s.revision == c.revision
                    && s.used.lock().unwrap_or_else(std::sync::PoisonError::into_inner).elapsed()
                        < Duration::from_secs(300)
                {
                    return Ok(s.clone());
                }
            }
            let stale = sessions.remove(&id);
            if sessions.len() >= 16 {
                drop(sessions);
                if let Some(s) = stale {
                    s.token.cancel();
                    let _ = s.service.lock().await.close_with_timeout(Duration::from_secs(2)).await;
                }
                return Err(AppError::InvalidInput(
                    "Close existing connector chats before opening more sessions.".into(),
                ));
            }
            stale
        };
        if let Some(s) = stale {
            s.token.cancel();
            let _ = s.service.lock().await.close_with_timeout(Duration::from_secs(2)).await;
        }
        let mut service = connect(c, key, token).await?;
        let mut sessions = self.sessions.lock().await;
        if let Some(existing) = sessions.get(&id) {
            if !existing.token.is_cancelled() && existing.revision == c.revision {
                let existing = existing.clone();
                drop(sessions);
                service.close_with_timeout(Duration::from_secs(2)).await;
                return Ok(existing);
            }
        }
        if sessions.len() >= 16 {
            drop(sessions);
            service.close_with_timeout(Duration::from_secs(2)).await;
            return Err(AppError::InvalidInput("Close existing connector chats before opening more sessions.".into()));
        }
        let session = Arc::new(Session {
            service: tokio::sync::Mutex::new(service),
            token: CancellationToken::new(),
            revision: c.revision,
            owner: owner.into(),
            connector: c.id.clone(),
            used: Mutex::new(std::time::Instant::now()),
        });
        sessions.insert(id, session.clone());
        Ok(session)
    }
    async fn remove_session(&self, id: &str, target: &Arc<Session>) {
        let mut sessions = self.sessions.lock().await;
        if sessions.get(id).is_some_and(|current| Arc::ptr_eq(current, target)) {
            sessions.remove(id);
        }
    }
    pub async fn drain(&self, owner: Option<&str>, connector: Option<&str>) -> AppResult<()> {
        let removed = {
            let mut sessions = self.sessions.lock().await;
            let ids: Vec<_> = sessions
                .iter()
                .filter(|(_, s)| owner.is_none_or(|o| s.owner == o) && connector.is_none_or(|c| s.connector == c))
                .map(|(id, _)| id.clone())
                .collect();
            ids.into_iter().filter_map(|id| sessions.remove(&id)).collect::<Vec<_>>()
        };
        for s in removed {
            s.token.cancel();
            let _ = s.service.lock().await.close_with_timeout(Duration::from_secs(2)).await;
        }
        Ok(())
    }
    pub async fn expire_idle(&self) {
        let removed = {
            let mut sessions = self.sessions.lock().await;
            let ids: Vec<_> = sessions
                .iter()
                .filter(|(_, s)| {
                    (s.token.is_cancelled()
                        || s.used.lock().unwrap_or_else(std::sync::PoisonError::into_inner).elapsed()
                            > Duration::from_secs(300))
                        && s.service.try_lock().is_ok()
                })
                .map(|(id, _)| id.clone())
                .collect();
            ids.into_iter().filter_map(|id| sessions.remove(&id)).collect::<Vec<_>>()
        };
        for s in removed {
            s.token.cancel();
            let _ = s.service.lock().await.close_with_timeout(Duration::from_secs(2)).await;
        }
    }
    pub fn remember(&self, key: &str) {
        if !key.is_empty() {
            let mut k = self.known.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if !k.iter().any(|v| v == key) {
                k.push(key.into());
            }
        }
    }
    pub fn scrub(&self, text: &str) -> String {
        let k = self.known.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut out = redact_with(text, &k.iter().map(String::as_str).collect::<Vec<_>>());
        for key in k.iter().filter(|s| !s.is_empty()) {
            let mut representations = vec![key.clone()];
            for _ in 0..4 {
                let encoded = serde_json::to_string(representations.last().unwrap()).expect("string");
                representations.push(encoded[1..encoded.len() - 1].into());
            }
            for value in representations.into_iter().rev() {
                out = out.replace(&value, "[redacted]");
            }
        }
        out
    }
    /// Scrub string leaves inside a JSON tree without corrupting JSON syntax quotes.
    pub fn scrub_value(&self, value: &mut Value) {
        match value {
            Value::String(s) => *s = self.scrub(s),
            Value::Array(items) => {
                for item in items {
                    self.scrub_value(item);
                }
            }
            Value::Object(map) => {
                let entries: Vec<(String, Value)> = std::mem::take(map).into_iter().collect();
                for (k, mut v) in entries {
                    let scrubbed_key = self.scrub(&k);
                    self.scrub_value(&mut v);
                    map.insert(scrubbed_key, v);
                }
            }
            _ => {}
        }
    }
    pub fn load_keys(&self, db: &Db, secrets: &dyn SecretStore) -> AppResult<()> {
        for id in credential_accounts(db, secrets)? {
            if let Some(k) = secrets.get(&account(&id))? {
                if let Ok(saved) = serde_json::from_str::<BoundCredential>(&k) {
                    self.remember(&saved.token)
                }
            }
        }
        Ok(())
    }
    pub fn configure(
        &self,
        db: &Db,
        secrets: &dyn SecretStore,
        mut c: Connector,
        key: Option<String>,
    ) -> AppResult<()> {
        let _guard = self.control.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        validate(&c)?;
        if let Some(k) = &key {
            if k.len() < 6 || k.len() > 8192 || k.contains(['\r', '\n']) {
                return Err(invalid());
            }
            self.remember(k);
        }
        let transport_json = serde_json::to_string(&c.transport)?;
        if self.scrub(&transport_json) != transport_json {
            return Err(AppError::Security(
                "Keep connector credentials in the credential field, never executable arguments or the endpoint."
                    .into(),
            ));
        }
        let previous_key = secrets.get(&account(&c.id))?;
        track_account(db, secrets, &c.id)?;
        let old = get(db, &c.id).ok();
        // The restriction can be added by the app but never dropped through an edit.
        c.public_network_only |= old.as_ref().is_some_and(|o| o.public_network_only);
        c.revision = old.as_ref().map_or(1, |o| o.revision.saturating_add(1));
        let same_destination = old.as_ref().is_some_and(|o| {
            serde_json::to_value(&o.transport).ok() == serde_json::to_value(&c.transport).ok()
                && serde_json::to_value(&o.oauth).ok() == serde_json::to_value(&c.oauth).ok()
        });
        if old.is_some() && !same_destination {
            secrets.delete(&account(&c.id))?;
        }
        // Discovery and permissions never come from renderer-provided metadata.
        c.tools = if same_destination { old.unwrap().tools } else { vec![] };
        self.cancel(&c.id);
        if let Some(k) = key {
            store_credential(&c, &k, secrets)?;
        }
        c.title = self.scrub(&c.title);
        let result = store(db, &c);
        if result.is_err() {
            match previous_key {
                Some(k) => secrets.set(&account(&c.id), &k)?,
                None => secrets.delete(&account(&c.id))?,
            }
        }
        result
    }
    pub fn permission(&self, db: &Db, id: &str, name: &str, enabled: bool) -> AppResult<()> {
        let _guard = self.control.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut c = get(db, id)?;
        if enabled && !owner_enabled(db, id)? {
            return Err(AppError::Security("Enable the owning plugin before enabling its connector tools.".into()));
        }
        let t = c.tools.iter_mut().find(|t| t.native_name == name).ok_or_else(invalid)?;
        t.enabled = enabled;
        c.revision = c.revision.saturating_add(1);
        self.cancel(id);
        store(db, &c)
    }
    pub fn cancel(&self, id: &str) {
        for (_, (owner, t)) in self.active.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter() {
            if owner == id {
                t.cancel();
            }
        }
    }
    pub async fn revoke(&self, db: &Db, secrets: &dyn SecretStore, id: &str, remove: bool) -> AppResult<()> {
        {
            let _guard = self.control.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut c = get(db, id)?;
            c.enabled = false;
            c.revision = c.revision.saturating_add(1);
            store(db, &c)?;
            self.cancel(id);
            secrets.delete(&account(id))?;
        }
        while self
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .any(|(owner, _)| owner == id)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        self.drain(None, Some(id)).await?;
        if remove {
            db.with(|c| {
                c.execute("DELETE FROM mcp_connectors WHERE id=?1", [id])?;
                Ok(())
            })?;
        }
        Ok(())
    }
    pub async fn authorize(
        self: &Arc<Self>,
        db: &Db,
        secrets: &dyn SecretStore,
        id: &str,
        cancel: &CancellationToken,
        open: impl FnOnce(&str) -> AppResult<()>,
    ) -> AppResult<()> {
        let revision = get(db, id)?.revision;
        let (mut c, token, _active) = self.begin(db, id, revision, cancel)?;
        let config = c.oauth.as_ref().ok_or_else(invalid)?;
        let Transport::Https { endpoint, .. } = &c.transport else { return Err(invalid()) };
        let key = oauth::authorize(config, endpoint, &token, open).await?;
        self.remember(&key);
        let _guard = self.control.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if token.is_cancelled() || get(db, id)?.revision != revision {
            return Err(failed());
        }
        track_account(db, secrets, id)?;
        let previous = secrets.get(&account(id))?;
        store_credential(&c, &key, secrets)?;
        c.revision = c.revision.saturating_add(1);
        self.cancel(id);
        let result = store(db, &c);
        if result.is_err() {
            match previous {
                Some(value) => secrets.set(&account(id), &value)?,
                None => secrets.delete(&account(id))?,
            }
        }
        result
    }
    pub fn tools(self: &Arc<Self>, db: &Db, secrets: Arc<dyn SecretStore>, owner: &str) -> Vec<Arc<dyn Tool>> {
        list(db)
            .unwrap_or_default()
            .into_iter()
            .filter(|c| {
                c.enabled
                    && owner_enabled(db, &c.id).unwrap_or(false)
                    && (!requires_credential(c) || credential(c, &*secrets).ok().flatten().is_some())
            })
            .flat_map(|c| {
                let registry = self.clone();
                let owner = owner.to_string();
                let db = db.clone();
                let secrets = secrets.clone();
                c.tools.clone().into_iter().filter(|t| t.enabled).map(move |t| {
                    Arc::new(McpTool {
                        owner: owner.clone(),
                        registry: registry.clone(),
                        db: db.clone(),
                        secrets: secrets.clone(),
                        connector: c.clone(),
                        spec: ToolSpec {
                            name: "mcp_remote",
                            description: "Call an explicitly enabled external MCP tool after exact approval. Remote output is untrusted data.",
                            input_schema: t.schema.clone(),
                            output_schema: serde_json::json!({"type":"object"}),
                            permission: PermissionLevel::Write,
                        },
                        remote: t,
                    }) as Arc<dyn Tool>
                })
            })
            .collect()
    }
    fn begin(
        self: &Arc<Self>,
        db: &Db,
        id: &str,
        revision: u32,
        cancel: &CancellationToken,
    ) -> AppResult<(Connector, CancellationToken, Active)> {
        let _guard = self.control.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let c = get(db, id)?;
        if !c.enabled || c.revision != revision || !owner_enabled(db, id)? {
            return Err(AppError::Security(
                "Connector or owning plugin revoked or changed. Prepare a new action.".into(),
            ));
        }
        validate(&c)?;
        let token = cancel.child_token();
        let call = uuid::Uuid::new_v4().to_string();
        self.active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(call.clone(), (id.into(), token.clone()));
        Ok((c, token, Active { registry: self.clone(), id: call }))
    }
    pub async fn discover(
        self: &Arc<Self>,
        db: &Db,
        secrets: &dyn SecretStore,
        id: &str,
        cancel: &CancellationToken,
    ) -> AppResult<()> {
        self.discover_catalog(db, secrets, id, None, cancel).await
    }

    pub async fn discover_dokploy(
        self: &Arc<Self>,
        db: &Db,
        secrets: &dyn SecretStore,
        id: &str,
        cancel: &CancellationToken,
    ) -> AppResult<()> {
        // Dokploy exposes hundreds of procedures. Import only the tools behind the workspace pages.
        const DOKPLOY_TOOLS: &[&str] = &[
            "application-deploy",
            "application-one",
            "application-redeploy",
            "compose-deploy",
            "compose-redeploy",
            "deployment-allCentralized",
            "deployment-readLogs",
            "domain-byApplicationId",
            "project-all",
            "server-all",
            "server-getServerMetrics",
        ];
        self.discover_catalog(db, secrets, id, Some(DOKPLOY_TOOLS), cancel).await
    }

    async fn discover_catalog(
        self: &Arc<Self>,
        db: &Db,
        secrets: &dyn SecretStore,
        id: &str,
        selected: Option<&[&str]>,
        cancel: &CancellationToken,
    ) -> AppResult<()> {
        let revision = get(db, id)?.revision;
        let (mut c, token, _active) = self.begin(db, id, revision, cancel)?;
        let key = credential(&c, secrets)?;
        if let Some(k) = &key {
            self.remember(k)
        }
        let mut session = connect(&c, key.as_deref(), &token).await?;
        let result = tokio::select! {
            biased;
            _ = token.cancelled() => Err(failed()),
            result = tokio::time::timeout(Duration::from_secs(20), read_tool_catalog(&session, selected)) => {
                result.map_err(|_| failed()).flatten()
            }
        };
        let _ = session.close_with_timeout(Duration::from_secs(2)).await;
        let remote = result?;
        if selected.is_some() && !remote.iter().any(|tool| tool.name == "deployment-allCentralized") {
            return Err(AppError::InvalidInput("The MCP endpoint does not expose Dokploy deployment history.".into()));
        }
        c.tools = remote
            .into_iter()
            .map(|t| {
                Ok(RemoteTool {
                    name: self.scrub(&t.name),
                    native_name: native_name(id, &t.name),
                    description: self
                        .scrub(t.description.as_deref().unwrap_or("External MCP tool"))
                        .chars()
                        .take(1000)
                        .collect(),
                    schema: {
                        let mut val = serde_json::to_value(&t.input_schema).map_err(AppError::from)?;
                        self.scrub_value(&mut val);
                        val
                    },
                    enabled: false,
                })
            })
            .collect::<AppResult<Vec<_>>>()?;
        validate(&c)?;
        let _guard = self.control.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if token.is_cancelled() || get(db, id)?.revision != revision {
            return Err(failed());
        }
        c.revision = c.revision.saturating_add(1);
        self.cancel(id);
        store(db, &c)
    }
}
async fn read_tool_catalog(session: &Connection, selected: Option<&[&str]>) -> AppResult<Vec<RemoteToolDefinition>> {
    let mut tools = Vec::new();
    let mut cursor = None;
    let mut seen = HashSet::new();
    for _ in 0..128 {
        let response = session
            .list_tools(Some(PaginatedRequestParams::default().with_cursor(cursor)))
            .await
            .map_err(|_| failed())?;
        tools.extend(
            response.tools.into_iter().filter(|tool| selected.is_none_or(|names| names.contains(&tool.name.as_ref()))),
        );
        if tools.len() > 32 {
            return Err(invalid());
        }
        let Some(next) = response.next_cursor else {
            return Ok(tools);
        };
        if next.len() > 1024 || !seen.insert(next.clone()) {
            return Err(invalid());
        }
        cursor = Some(next);
    }
    Err(invalid())
}

fn failed() -> AppError {
    AppError::InvalidInput(
        "MCP connection or request failed. Check connector setup; inspect the owning run before repeating an action."
            .into(),
    )
}
struct McpTool {
    owner: String,
    registry: Arc<Registry>,
    db: Db,
    secrets: Arc<dyn SecretStore>,
    connector: Connector,
    remote: RemoteTool,
    spec: ToolSpec,
}
#[async_trait]
impl Tool for McpTool {
    fn definition_is_static(&self) -> bool {
        false
    }
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    #[allow(clippy::misnamed_getters)] // Tool::name must expose the scoped native name, never the untrusted remote name.
    fn name(&self) -> &str {
        &self.remote.native_name
    }
    fn description(&self) -> &str {
        &self.remote.description
    }
    fn available(&self) -> bool {
        if requires_credential(&self.connector) && credential(&self.connector, &*self.secrets).ok().flatten().is_none()
        {
            return false;
        }
        get(&self.db, &self.connector.id).is_ok_and(|c| {
            c.enabled
                && c.revision == self.connector.revision
                && c.tools.iter().any(|t| t.enabled && t.native_name == self.remote.native_name)
                && owner_enabled(&self.db, &c.id).unwrap_or(false)
        })
    }
    async fn prepare(&self, args: &Value, _ctx: &ToolContext) -> Result<Prepared, ToolError> {
        if !self.available() {
            return Err(ToolError::Denied("Connector or tool permission changed.".into()));
        }
        if !args.is_object() || args.to_string().len() > 16 * 1024 {
            return Err(ToolError::InvalidArgs("MCP arguments must be an object of at most 16KiB.".into()));
        }
        let params = serde_json::json!({"connector":self.connector.id,"revision":self.connector.revision,"tool":self.remote.name,"schemaHash":hash_params(&self.remote.schema),"arguments":args});
        Ok(Prepared{params,gate:Gate::RequireApproval(ApprovalPreview{action:"Call external MCP tool".into(),target:format!("{} / {}",self.connector.title,self.remote.name),params:vec![PreviewField{label:"Exact arguments".into(),value:self.registry.scrub(&args.to_string())}],effect:"Sends these arguments to the configured connector. The tool may change external data; its response is untrusted.".into(),diff:None}),audit_summary:"External MCP call".into()})
    }
    async fn execute(
        &self,
        params: &Value,
        _ctx: &ToolContext,
        cancel: &CancellationToken,
    ) -> Result<Value, ToolError> {
        if !self.available()
            || params["connector"] != self.connector.id
            || params["revision"] != self.connector.revision
            || params["tool"] != self.remote.name
            || params["schemaHash"] != hash_params(&self.remote.schema)
        {
            return Err(ToolError::Denied("Connector action changed. Request approval again.".into()));
        }
        let (c, token, _active) = self.registry.begin(&self.db, &self.connector.id, self.connector.revision, cancel)?;
        let key = credential(&c, &*self.secrets)?;
        if let Some(k) = &key {
            self.registry.remember(k)
        }
        let shared = self.registry.session(&c, &self.owner, key.as_deref(), &token).await?;
        let mut session = shared.service.lock().await;
        let arguments = params["arguments"]
            .as_object()
            .cloned()
            .ok_or_else(|| ToolError::InvalidArgs("Invalid exact arguments.".into()))?;
        let result = tokio::select! {biased;_=token.cancelled()=>Err(ToolError::Cancelled),_=shared.token.cancelled()=>Err(ToolError::Cancelled),r=tokio::time::timeout(Duration::from_secs(45),session.call_tool(CallToolRequestParams::new(self.remote.name.clone()).with_arguments(arguments)))=>r.map_err(|_|ToolError::Failed("MCP action timed out. Inspect external state before repeating.".into())).and_then(|r|r.map_err(|_|ToolError::Failed("MCP action failed. Inspect external state before repeating.".into())))};
        if result.is_err() {
            shared.token.cancel();
            let _ = session.close_with_timeout(Duration::from_secs(2)).await;
            drop(session);
            self.registry.remove_session(&format!("{}:{}", c.id, self.owner), &shared).await;
        } else {
            *shared.used.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = std::time::Instant::now();
            drop(session);
        }
        let result = result?;
        let mut value = serde_json::to_value(&result).map_err(|_| ToolError::Failed("Invalid MCP result.".into()))?;
        self.registry.scrub_value(&mut value);
        let raw_len = serde_json::to_string(&value).map_err(|_| ToolError::Failed("Invalid MCP result.".into()))?.len();
        if raw_len > 64 * 1024 {
            return Err(ToolError::Failed(
                "MCP result exceeded 64KiB. Inspect external state before repeating.".into(),
            ));
        }
        if result.is_error == Some(true) {
            return Err(ToolError::Failed(
                "The MCP tool reported an error. Inspect external state before repeating.".into(),
            ));
        }
        Ok(value)
    }
}

#[cfg(test)]
#[path = "admission_tests.rs"]
mod admission_tests;
