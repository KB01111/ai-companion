use super::*;
use crate::{
    agent::tools::{Gate, ToolContext},
    security::secrets::{MemoryStore, SecretStore},
};
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
include!("../../tests/fixtures/python.rs");
fn stdio_fixture() -> Connector {
    // Resolve a known real interpreter, never the Microsoft Store application alias.
    let python = fixture_python();
    Connector {
        id: uuid::Uuid::new_v4().to_string(),
        title: "Owned fixture".into(),
        transport: Transport::Stdio {
            program: python,
            args: vec![format!("{}/tests/fixtures/mcp_server.py", env!("CARGO_MANIFEST_DIR"))],
            secret_env: Some("FIXTURE_TOKEN".into()),
        },
        oauth: None,
        public_network_only: false,
        enabled: true,
        revision: 1,
        tools: vec![],
    }
}
#[test]
fn changed_endpoint_does_not_reuse_the_previous_destination_credential() {
    let db = Db::open_in_memory().unwrap();
    let secrets = MemoryStore::default();
    let r = Arc::new(client::Registry::default());
    let mut c = stdio_fixture();
    c.transport = Transport::Https { endpoint: "https://one.example/mcp".into(), header: Some("authorization".into()) };
    r.configure(&db, &secrets, c.clone(), Some("first-destination-key".into())).unwrap();
    c.transport = Transport::Https { endpoint: "https://two.example/mcp".into(), header: Some("authorization".into()) };
    r.configure(&db, &secrets, c.clone(), None).unwrap();
    assert!(!secrets.has(&account(&c.id)).unwrap());
}
#[test]
fn opaque_credentials_are_masked_even_when_peer_json_escapes_them() {
    let r = client::Registry::default();
    let key = "opaque-\"quoted\\secret";
    r.remember(key);
    let nested = serde_json::json!({"content":[{"type":"text","text":serde_json::json!({"token":key}).to_string()}]});
    let scrubbed = r.scrub(&nested.to_string());
    let parsed: Value = serde_json::from_str(&scrubbed).unwrap();
    let inner: Value = serde_json::from_str(parsed["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(inner["token"], "[redacted]");
}
#[test]
fn failed_connector_persistence_does_not_leave_an_untracked_vault_key() {
    let db = Db::open_in_memory().unwrap();
    db.with(|c|{c.execute_batch("CREATE TRIGGER reject_connector BEFORE INSERT ON mcp_connectors BEGIN SELECT RAISE(FAIL,'owned disk failure'); END;")?;Ok(())}).unwrap();
    let s = MemoryStore::default();
    let c = stdio_fixture();
    assert!(client::Registry::default().configure(&db, &s, c.clone(), Some("owned-test-secret".into())).is_err());
    assert!(!s.has(&account(&c.id)).unwrap());
}
#[test]
fn connector_account_inventory_survives_data_reset_that_keeps_credentials() {
    let old_db = Db::open_in_memory().unwrap();
    let vault = MemoryStore::default();
    let c = stdio_fixture();
    client::Registry::default().configure(&old_db, &vault, c, Some("preserved-opaque-secret".into())).unwrap();
    let new_db = Db::open_in_memory().unwrap();
    let registry = client::Registry::default();
    registry.load_keys(&new_db, &vault).unwrap();
    assert_eq!(registry.scrub("preserved-opaque-secret"), "[redacted]");
    delete_credentials(&new_db, &vault).unwrap();
    assert!(!vault.has(&account(&get(&old_db, &list(&old_db).unwrap()[0].id).unwrap().id)).unwrap());
}
#[tokio::test]
async fn dokploy_discovery_keeps_only_the_supported_tools_from_a_large_catalog() {
    use wiremock::{
        matchers::{method, path},
        Mock, MockServer, ResponseTemplate,
    };

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/mcp"))
        .respond_with(|request: &wiremock::Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            if body.get("id").is_none() {
                return ResponseTemplate::new(202);
            }
            let tool = |name| serde_json::json!({"name": name, "inputSchema": {"type": "object"}});
            let result = match body["method"].as_str().unwrap() {
                "initialize" => serde_json::json!({
                    "protocolVersion": body["params"]["protocolVersion"],
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "owned-dokploy-catalog", "version": "1"}
                }),
                "tools/list" if body["params"]["cursor"] == "second" => serde_json::json!({
                    "tools": [tool("deployment-allCentralized".to_owned()), tool("application-deploy".to_owned())]
                }),
                "tools/list" => serde_json::json!({
                    "nextCursor": "second",
                    "tools": (0..100).map(|i| tool(format!("unused-{i}"))).collect::<Vec<_>>()
                }),
                other => panic!("unexpected MCP request: {other}"),
            };
            ResponseTemplate::new(200)
                .insert_header("mcp-session-id", "owned-dokploy-catalog")
                .set_body_json(serde_json::json!({"jsonrpc": "2.0", "id": body["id"], "result": result}))
        })
        .mount(&server)
        .await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(405)).mount(&server).await;
    Mock::given(method("DELETE")).respond_with(ResponseTemplate::new(200)).mount(&server).await;
    let db = Db::open_in_memory().unwrap();
    let vault = MemoryStore::default();
    let registry = Arc::new(client::Registry::default());
    let connector = Connector {
        id: uuid::Uuid::new_v4().to_string(),
        title: "Dokploy".into(),
        transport: Transport::Https { endpoint: format!("{}/mcp", server.uri()), header: None },
        oauth: None,
        public_network_only: false,
        enabled: true,
        revision: 0,
        tools: vec![],
    };
    registry.configure(&db, &vault, connector.clone(), None).unwrap();
    let cancel = CancellationToken::new();
    assert!(registry.discover(&db, &vault, &connector.id, &cancel).await.is_err());
    registry.discover_dokploy(&db, &vault, &connector.id, &cancel).await.unwrap();

    let saved = get(&db, &connector.id).unwrap();
    assert_eq!(
        saved.tools.iter().map(|tool| tool.name.as_str()).collect::<Vec<_>>(),
        ["deployment-allCentralized", "application-deploy"]
    );
    assert!(saved.tools.iter().all(|tool| !tool.enabled && tool.native_name == native_name(&saved.id, &tool.name)));
}

#[tokio::test]
async fn restored_api_or_oauth_destination_cannot_reuse_a_newer_vault_key() {
    for mode in ["apiEndpoint", "oauthIssuer", "oauthResource"] {
        let old_server = wiremock::MockServer::start().await;
        let new_server = wiremock::MockServer::start().await;
        let db = Db::open_in_memory().unwrap();
        let vault = MemoryStore::default();
        vault.set("provider:openai:api-key", "unrelated-provider-secret").unwrap();
        let registry = Arc::new(client::Registry::default());
        let mut old = stdio_fixture();
        old.transport =
            Transport::Https { endpoint: format!("{}/mcp", old_server.uri()), header: Some("authorization".into()) };
        if mode != "apiEndpoint" {
            old.oauth = Some(oauth::OAuthConfig {
                issuer: old_server.uri(),
                client_id: "public-fixture".into(),
                scope: "read".into(),
            });
        }
        registry.configure(&db, &vault, old.clone(), Some("old-owned-token".into())).unwrap();
        old = get(&db, &old.id).unwrap();
        let mut newer = old.clone();
        if mode == "oauthIssuer" {
            newer.oauth.as_mut().unwrap().issuer = new_server.uri();
        } else {
            newer.transport = Transport::Https {
                endpoint: format!("{}/mcp", new_server.uri()),
                header: Some("authorization".into()),
            };
        }
        registry.configure(&db, &vault, newer, Some("new-owned-token".into())).unwrap();
        store(&db, &old).unwrap();
        assert!(registry.discover(&db, &vault, &old.id, &CancellationToken::new()).await.is_err());
        assert!(
            old_server.received_requests().await.unwrap().is_empty(),
            "restored old destination must never receive newer credential"
        );
        assert_eq!(vault.get("provider:openai:api-key").unwrap().as_deref(), Some("unrelated-provider-secret"));
    }
}
#[tokio::test]
async fn stateful_stdio_discovery_scope_exact_approval_rotation_and_revocation() {
    let db = Db::open_in_memory().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    let registry = Arc::new(client::Registry::default());
    let c = stdio_fixture();
    let token = CancellationToken::new();
    secrets.set("provider:openai:api-key", "never-inject-chat-key").unwrap();
    registry.configure(&db, &*secrets, c.clone(), Some("first-opaque-secret".into())).unwrap();
    registry.discover(&db, &*secrets, &c.id, &token).await.unwrap();
    assert!(registry.tools(&db, secrets.clone(), "owned-chat").is_empty());
    let tool = get(&db, &c.id).unwrap().tools.remove(0);
    registry.permission(&db, &c.id, &tool.native_name, true).unwrap();
    let tools = registry.tools(&db, secrets.clone(), "owned-chat");
    let tool = &tools[0];
    let context = ToolContext { workspace: None };
    let p = tool.prepare(&serde_json::json!({}), &context).await.unwrap();
    assert!(matches!(p.gate, Gate::RequireApproval(_)));
    for n in [1, 2] {
        let result = tool.execute(&p.params, &context, &token).await.unwrap();
        let text = result["content"][0]["text"].as_str().unwrap();
        let state: Value = serde_json::from_str(text).unwrap();
        assert_eq!(state["counter"], n);
        assert_eq!(state["token"], "[redacted]");
        assert!(state["provider"].is_null());
        assert!(state["path"].is_null());
        assert!(!result.to_string().contains("first-opaque-secret"));
    }
    registry.configure(&db, &*secrets, get(&db, &c.id).unwrap(), Some("second-opaque-secret".into())).unwrap();
    assert!(tool.execute(&p.params, &context, &token).await.is_err());
    assert_eq!(registry.scrub("first-opaque-secret second-opaque-secret"), "[redacted] [redacted]");
    registry.revoke(&db, &*secrets, &c.id, false).await.unwrap();
    assert!(!secrets.has(&account(&c.id)).unwrap());
    assert!(registry.tools(&db, secrets, "owned-chat").is_empty());
}
#[tokio::test]
async fn stdio_cancellation_and_malformed_oversize_close_actual_process() {
    let db = Db::open_in_memory().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    let registry = Arc::new(client::Registry::default());
    let c = stdio_fixture();
    let token = CancellationToken::new();
    registry.configure(&db, &*secrets, c.clone(), Some("owned-secret".into())).unwrap();
    registry.discover(&db, &*secrets, &c.id, &token).await.unwrap();
    let t = get(&db, &c.id).unwrap().tools.remove(0);
    registry.permission(&db, &c.id, &t.native_name, true).unwrap();
    for mode in ["wait", "flood", "error"] {
        let tools = registry.tools(&db, secrets.clone(), "owned");
        let t = &tools[0];
        let context = ToolContext { workspace: None };
        let p = t.prepare(&serde_json::json!({"mode":mode}), &context).await.unwrap();
        let cancel = CancellationToken::new();
        if mode == "wait" {
            let stop = cancel.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(150)).await;
                stop.cancel();
            });
        }
        assert!(tokio::time::timeout(Duration::from_secs(8), t.execute(&p.params, &context, &cancel))
            .await
            .unwrap()
            .is_err());
        registry.drain(Some("owned"), None).await.unwrap();
    }
}
#[cfg(windows)]
#[tokio::test]
async fn cancellation_drains_owned_stdio_descendant_tree() {
    let db = Db::open_in_memory().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    let registry = Arc::new(client::Registry::default());
    let c = stdio_fixture();
    let token = CancellationToken::new();
    registry.configure(&db, &*secrets, c.clone(), Some("owned-tree-token".into())).unwrap();
    registry.discover(&db, &*secrets, &c.id, &token).await.unwrap();
    let t = get(&db, &c.id).unwrap().tools.remove(0);
    registry.permission(&db, &c.id, &t.native_name, true).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let pid_file = temp.path().join("owned-pid");
    let tools = registry.tools(&db, secrets, "owned-tree-chat");
    let context = ToolContext { workspace: None };
    let prepared = tools[0].prepare(&serde_json::json!({"mode":"tree","pidFile":pid_file}), &context).await.unwrap();
    let running = tools[0].execute(&prepared.params, &context, &token);
    tokio::pin!(running);
    let ready = async {
        while !pid_file.is_file() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        std::fs::read_to_string(&pid_file).unwrap().parse::<u32>().unwrap()
    };
    let pid = tokio::select! {
        result = tokio::time::timeout(Duration::from_secs(30), ready) => result,
        _ = &mut running => panic!("the fixture returned before creating its descendant"),
    };
    token.cancel();
    assert!(tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("the cancelled tool did not finish in time")
        .is_err());
    registry.drain(Some("owned-tree-chat"), None).await.unwrap();
    let pid = pid.expect("the fixture did not publish its descendant PID");
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    let alive = unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(handle) => {
                let mut status = 0;
                let running = GetExitCodeProcess(handle, &mut status).is_ok() && status == 259;
                let _ = CloseHandle(handle);
                running
            }
            Err(_) => false,
        }
    };
    assert!(!alive, "native cancellation must reap the configured server's descendant too");
}
#[tokio::test]
async fn http_protocol_auth_is_narrow_and_redirects_are_rejected() {
    use wiremock::{
        matchers::{method, path},
        Mock, MockServer, ResponseTemplate,
    };
    let server = MockServer::start().await;
    let trap = MockServer::start().await;
    Mock::given(method("POST")).and(path("/mcp")).respond_with(|r:&wiremock::Request|{let v:Value=serde_json::from_slice(&r.body).unwrap();if v.get("id").is_none(){return ResponseTemplate::new(202)}let result=match v["method"].as_str().unwrap(){"initialize"=>serde_json::json!({"protocolVersion":v["params"]["protocolVersion"],"capabilities":{"tools":{}},"serverInfo":{"name":"owned","version":"1"}}),"tools/list"=>serde_json::json!({"tools":[]}),_=>serde_json::json!({})};ResponseTemplate::new(200).insert_header("mcp-session-id","owned").set_body_json(serde_json::json!({"jsonrpc":"2.0","id":v["id"],"result":result}))}).mount(&server).await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(405)).mount(&server).await;
    Mock::given(method("DELETE")).respond_with(ResponseTemplate::new(200)).mount(&server).await;
    let db = Db::open_in_memory().unwrap();
    let secrets = MemoryStore::default();
    secrets.set("provider:openai:api-key", "chat-key").unwrap();
    let registry = Arc::new(client::Registry::default());
    let mut c = stdio_fixture();
    c.transport = Transport::Https { endpoint: format!("{}/mcp", server.uri()), header: Some("x-api-key".into()) };
    registry.configure(&db, &secrets, c.clone(), Some("connector-key".into())).unwrap();
    registry.discover(&db, &secrets, &c.id, &CancellationToken::new()).await.unwrap();
    for r in server.received_requests().await.unwrap() {
        assert_eq!(r.headers.get("x-api-key").unwrap(), "connector-key");
        assert!(r.headers.get("authorization").is_none());
        assert!(!String::from_utf8_lossy(&r.body).contains("chat-key"));
    }
    server.reset().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(307).insert_header("location", format!("{}/steal", trap.uri())))
        .mount(&server)
        .await;
    assert!(registry.discover(&db, &secrets, &c.id, &CancellationToken::new()).await.is_err());
    assert!(trap.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn public_only_resolver_refuses_local_names_at_connect_time() {
    use reqwest::dns::Resolve;
    use std::str::FromStr;
    let resolver = transport::PublicOnly;
    for name in ["localhost", "127.0.0.1"] {
        let result = resolver.resolve(reqwest::dns::Name::from_str(name).unwrap()).await;
        assert!(result.is_err(), "{name} must not resolve for a public-network-only connector");
    }
}
#[tokio::test]
async fn public_network_only_connectors_refuse_private_literals_and_keep_the_flag_on_edit() {
    let db = Db::open_in_memory().unwrap();
    let secrets = MemoryStore::default();
    let r = Arc::new(client::Registry::default());
    let mut c = Connector {
        id: uuid::Uuid::new_v4().to_string(),
        title: "Restricted".into(),
        transport: Transport::Https { endpoint: "https://10.1.2.3/mcp".into(), header: None },
        oauth: None,
        public_network_only: true,
        enabled: true,
        revision: 1,
        tools: vec![],
    };
    r.configure(&db, &secrets, c.clone(), None).unwrap();
    // The guard rejects immediately. Without it the attempt would sit in the 10 s connect timeout.
    assert!(transport::targets_private_literal("https://10.1.2.3/mcp"));
    assert!(transport::targets_private_literal("https://[fd00::1]/mcp"));
    assert!(transport::targets_private_literal("https://100.64.1.1/mcp"));
    assert!(!transport::targets_private_literal("https://example.com/mcp"));
    let attempt =
        tokio::time::timeout(Duration::from_secs(2), transport::connect(&c, None, &CancellationToken::new())).await;
    assert!(matches!(attempt, Ok(Err(_))), "rejected before any connection attempt");
    c.public_network_only = false;
    r.configure(&db, &secrets, c.clone(), None).unwrap();
    assert!(get(&db, &c.id).unwrap().public_network_only, "an edit cannot drop the restriction");
}

#[test]
fn restricted_connectors_cannot_use_oauth() {
    let mut c = Connector {
        id: uuid::Uuid::new_v4().to_string(),
        title: "Restricted".into(),
        transport: Transport::Https {
            endpoint: "https://mcp.example.com/mcp".into(),
            header: Some("authorization".into()),
        },
        oauth: Some(oauth::OAuthConfig {
            issuer: "https://issuer.example.com".into(),
            client_id: "client".into(),
            scope: String::new(),
        }),
        public_network_only: true,
        enabled: true,
        revision: 1,
        tools: vec![],
    };
    assert!(validate(&c).is_err(), "OAuth requests bypass the public-network resolver");
    c.public_network_only = false;
    assert!(validate(&c).is_ok());
}
