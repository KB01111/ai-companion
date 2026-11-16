use super::*;
use crate::security::secrets::MemoryStore;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

struct Fixture {
    db: Db,
    registry: Arc<Registry>,
    secrets: Arc<dyn SecretStore>,
    connector: Connector,
    server: MockServer,
}

impl Fixture {
    async fn new(authenticated: bool) -> Self {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/mcp"))
            .respond_with(|request: &wiremock::Request| {
                let body: Value = serde_json::from_slice(&request.body).unwrap();
                if body.get("id").is_none() {
                    return ResponseTemplate::new(202);
                }
                let result = match body["method"].as_str().unwrap() {
                    "initialize" => serde_json::json!({
                        "protocolVersion":body["params"]["protocolVersion"],
                        "capabilities":{"tools":{}},"serverInfo":{"name":"admission","version":"1"}
                    }),
                    "tools/list" => serde_json::json!({"tools":[{
                        "name":"echo","description":"Owned echo","inputSchema":{"type":"object"}
                    }]}),
                    "tools/call" => serde_json::json!({"content":[{"type":"text","text":"owned result"}]}),
                    other => panic!("unexpected MCP request: {other}"),
                };
                ResponseTemplate::new(200)
                    .insert_header("mcp-session-id", "admission")
                    .set_body_json(serde_json::json!({"jsonrpc":"2.0","id":body["id"],"result":result}))
            })
            .mount(&server)
            .await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(405)).mount(&server).await;
        Mock::given(method("DELETE")).respond_with(ResponseTemplate::new(200)).mount(&server).await;
        let db = Db::open_in_memory().unwrap();
        let registry = Arc::new(Registry::default());
        let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
        let connector = Connector {
            id: uuid::Uuid::new_v4().to_string(),
            title: "Parent-owned connector".into(),
            transport: Transport::Https {
                endpoint: format!("{}/mcp", server.uri()),
                header: authenticated.then(|| "x-api-key".into()),
            },
            oauth: None,
            // Loopback is only the external protocol fixture; ownership comes from the database, not this flag.
            public_network_only: false,
            enabled: true,
            revision: 0,
            tools: vec![],
        };
        registry
            .configure(&db, &*secrets, connector.clone(), authenticated.then(|| "original-owned-key".into()))
            .unwrap();
        db.with(|c| {
            c.execute(
                "INSERT INTO plugins(id,marketplace_url,marketplace_name,name,commit_sha,report_hash,report_json,enabled,installed_at) VALUES('owner','https://github.com/o/r','market','owner',?1,'hash','[[],[]]',1,1)",
                ["0123456789abcdef0123456789abcdef01234567"],
            )?;
            c.execute("INSERT INTO plugin_connectors VALUES('owner',?1)", [&connector.id])?;
            Ok(())
        })
        .unwrap();
        registry.discover(&db, &*secrets, &connector.id, &CancellationToken::new()).await.unwrap();
        let tool = get(&db, &connector.id).unwrap().tools.remove(0);
        registry.permission(&db, &connector.id, &tool.native_name, true).unwrap();
        let connector = get(&db, &connector.id).unwrap();
        Self { db, registry, secrets, connector, server }
    }

    fn parent_off(&self) {
        self.db
            .with(|c| {
                c.execute("UPDATE plugins SET enabled=0 WHERE id='owner'", [])?;
                Ok(())
            })
            .unwrap();
    }

    async fn posts(&self) -> usize {
        self.server.received_requests().await.unwrap().iter().filter(|r| r.method.as_str() == "POST").count()
    }
}

#[tokio::test]
async fn parent_off_blocks_metadata_availability_and_stale_action_admission() {
    let f = Fixture::new(false).await;
    let tool = f.registry.tools(&f.db, f.secrets.clone(), "chat").pop().unwrap();
    let context = ToolContext { workspace: None };
    let prepared = tool.prepare(&serde_json::json!({}), &context).await.unwrap();
    let before = f.posts().await;

    // Model the authoritative Off write before revoke has touched the connector or its revision.
    f.parent_off();
    let saved = get(&f.db, &f.connector.id).unwrap();
    assert!(saved.enabled);
    assert_eq!(saved.revision, f.connector.revision);
    assert!(f.registry.tools(&f.db, f.secrets.clone(), "chat").is_empty());
    assert!(!tool.available());
    assert!(matches!(tool.prepare(&serde_json::json!({}), &context).await, Err(ToolError::Denied(_))));
    assert!(matches!(
        tool.execute(&prepared.params, &context, &CancellationToken::new()).await,
        Err(ToolError::Denied(_))
    ));
    assert!(matches!(
        f.registry.begin(&f.db, &saved.id, saved.revision, &CancellationToken::new()),
        Err(AppError::Security(_))
    ));
    assert!(matches!(
        f.registry.discover(&f.db, &*f.secrets, &saved.id, &CancellationToken::new()).await,
        Err(AppError::Security(_))
    ));
    assert!(matches!(
        f.registry
            .authorize(&f.db, &*f.secrets, &saved.id, &CancellationToken::new(), |_| {
                panic!("an Off owner must not open authorization")
            })
            .await,
        Err(AppError::Security(_))
    ));
    assert!(f.registry.active.lock().unwrap().is_empty());
    assert_eq!(f.posts().await, before, "denied actions must not contact the external MCP server");
}

#[tokio::test]
async fn independent_connector_edits_cannot_override_an_off_owner() {
    let f = Fixture::new(false).await;
    crate::plugins::set_enabled(&f.db, &f.registry, &f.secrets, "owner", false).await.unwrap();
    let before = f.posts().await;
    let mut edited = get(&f.db, &f.connector.id).unwrap();
    edited.enabled = true;
    edited.title = "Edited independently".into();
    f.registry.configure(&f.db, &*f.secrets, edited, None).unwrap();
    assert!(get(&f.db, &f.connector.id).unwrap().enabled);
    assert!(f.registry.tools(&f.db, f.secrets.clone(), "chat").is_empty());
    let name = &f.connector.tools[0].native_name;
    f.registry.permission(&f.db, &f.connector.id, name, false).unwrap();
    assert!(matches!(f.registry.permission(&f.db, &f.connector.id, name, true), Err(AppError::Security(_))));
    assert!(!get(&f.db, &f.connector.id).unwrap().tools[0].enabled);
    assert!(f.registry.discover(&f.db, &*f.secrets, &f.connector.id, &CancellationToken::new()).await.is_err());
    assert_eq!(f.posts().await, before);

    crate::plugins::set_enabled(&f.db, &f.registry, &f.secrets, "owner", true).await.unwrap();
    assert!(f.registry.tools(&f.db, f.secrets.clone(), "chat").is_empty());
    f.registry.permission(&f.db, &f.connector.id, name, true).unwrap();
    assert_eq!(f.registry.tools(&f.db, f.secrets.clone(), "chat").len(), 1);
}

#[tokio::test]
async fn reactivation_needs_replacement_credentials_and_a_new_prepared_action() {
    let f = Fixture::new(true).await;
    f.secrets.set("provider:openai:api-key", "unrelated-provider-key").unwrap();
    let old = f.registry.tools(&f.db, f.secrets.clone(), "chat").pop().unwrap();
    let context = ToolContext { workspace: None };
    let prepared = old.prepare(&serde_json::json!({}), &context).await.unwrap();
    old.execute(&prepared.params, &context, &CancellationToken::new()).await.unwrap();
    assert!(!f.registry.sessions.lock().await.is_empty());

    crate::plugins::set_enabled(&f.db, &f.registry, &f.secrets, "owner", false).await.unwrap();
    assert!(!f.secrets.has(&account(&f.connector.id)).unwrap());
    assert!(f.registry.sessions.lock().await.is_empty());
    crate::plugins::set_enabled(&f.db, &f.registry, &f.secrets, "owner", true).await.unwrap();
    assert!(get(&f.db, &f.connector.id).unwrap().enabled);
    assert!(f.registry.tools(&f.db, f.secrets.clone(), "chat").is_empty());
    assert!(!old.available());
    let before = f.posts().await;
    assert!(old.execute(&prepared.params, &context, &CancellationToken::new()).await.is_err());
    assert!(f.registry.discover(&f.db, &*f.secrets, &f.connector.id, &CancellationToken::new()).await.is_err());
    assert_eq!(f.posts().await, before, "deleted credentials must not be recovered from a cached session");

    f.registry
        .configure(&f.db, &*f.secrets, get(&f.db, &f.connector.id).unwrap(), Some("replacement-owned-key".into()))
        .unwrap();
    assert!(old.execute(&prepared.params, &context, &CancellationToken::new()).await.is_err());
    let tool = f.registry.tools(&f.db, f.secrets.clone(), "chat").pop().unwrap();
    let prepared = tool.prepare(&serde_json::json!({}), &context).await.unwrap();
    let result = tool.execute(&prepared.params, &context, &CancellationToken::new()).await.unwrap();
    assert_eq!(result["content"][0]["text"], "owned result");
    let requests = f.server.received_requests().await.unwrap();
    let call = requests
        .iter()
        .rev()
        .find(|r| serde_json::from_slice::<Value>(&r.body).ok().is_some_and(|v| v["method"] == "tools/call"))
        .unwrap();
    assert_eq!(call.headers.get("x-api-key").unwrap(), "replacement-owned-key");
    assert_eq!(f.secrets.get("provider:openai:api-key").unwrap().as_deref(), Some("unrelated-provider-key"));
    f.registry.drain(None, None).await.unwrap();
}

#[tokio::test]
async fn unrelated_off_plugin_does_not_disable_standalone_connectors() {
    let f = Fixture::new(false).await;
    let mut standalone = f.connector.clone();
    standalone.id = uuid::Uuid::new_v4().to_string();
    standalone.tools.clear();
    f.registry.configure(&f.db, &*f.secrets, standalone.clone(), None).unwrap();
    f.registry.discover(&f.db, &*f.secrets, &standalone.id, &CancellationToken::new()).await.unwrap();
    let name = get(&f.db, &standalone.id).unwrap().tools[0].native_name.clone();
    f.registry.permission(&f.db, &standalone.id, &name, true).unwrap();
    f.parent_off();
    let tools = f.registry.tools(&f.db, f.secrets.clone(), "chat");
    assert_eq!(tools.len(), 1);
    let tool = &tools[0];
    assert_eq!(tool.name(), name);
    assert!(tool.available());
    let context = ToolContext { workspace: None };
    let prepared = tool.prepare(&serde_json::json!({}), &context).await.unwrap();
    tool.execute(&prepared.params, &context, &CancellationToken::new()).await.unwrap();
    f.registry.drain(None, None).await.unwrap();
}

#[tokio::test]
async fn ownership_lookup_errors_fail_closed() {
    let f = Fixture::new(false).await;
    let tool = f.registry.tools(&f.db, f.secrets.clone(), "chat").pop().unwrap();
    f.db.with(|c| {
        c.execute_batch("ALTER TABLE plugin_connectors RENAME TO unavailable_ownership")?;
        Ok(())
    })
    .unwrap();
    assert!(f.registry.tools(&f.db, f.secrets.clone(), "chat").is_empty());
    assert!(!tool.available());
    assert!(f.registry.begin(&f.db, &f.connector.id, f.connector.revision, &CancellationToken::new()).is_err());
}
