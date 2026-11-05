//! Owned CDP protocol peer only; never starts Chromium, a helper, or desktop automation.
use super::*;
#[derive(Default)]
struct Trace {
    commands: Vec<Value>,
    resumed: Vec<String>,
    navigations: u32,
    unauthorized: u32,
}
async fn bootstrap(mismatch: u8) -> (Browser, tokio::task::JoinHandle<Trace>, tempfile::TempDir) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(socket).await.unwrap();
        let mut trace = Trace::default();
        let mut root = false;
        let mut children = false;
        let mut fetch = false;
        let mut page = false;
        let mut dom = false;
        let mut ax = false;
        while let Some(Ok(Message::Text(raw))) = ws.next().await {
            let v: Value = serde_json::from_str(&raw).unwrap();
            trace.commands.push(v.clone());
            let method = v["method"].as_str().unwrap();
            let selected = v["sessionId"] == "selected-session";
            if mismatch == 4 && method == "Target.setAutoAttach" && !selected {
                let _ = ws
                    .send(Message::Text(
                        json!({"id":v["id"],"error":{"message":"unsupported guard"}}).to_string().into(),
                    ))
                    .await;
                continue;
            }
            let result = match method {
                "Target.setAutoAttach" => {
                    assert_eq!(v["params"]["autoAttach"], true);
                    assert_eq!(v["params"]["waitForDebuggerOnStart"], true);
                    assert_eq!(v["params"]["flatten"], true);
                    assert_eq!(
                        v["params"]["filter"],
                        json!([{"type":"browser","exclude":true},{"type":"tab","exclude":true},{}])
                    );
                    if selected {
                        children = true
                    } else {
                        assert!(v["sessionId"].is_null());
                        root = true;
                        ws.send(Message::Text(json!({"method":"Target.attachedToTarget","params":{"sessionId":"startup-session","waitingForDebugger":false,"targetInfo":{"targetId":"startup","type":"page","url":"about:blank"}}}).to_string().into())).await.unwrap();
                    }
                    json!({})
                }
                "Target.createTarget" => {
                    assert!(root, "Root guard must be acknowledged before creation");
                    assert_eq!(v["params"]["url"], "about:blank");
                    let info = json!({"targetId":if mismatch==1{"wrong-target"}else{"selected"},"type":"page","url":"about:blank","browserContextId":if mismatch==2{"foreign-context"}else{"owned-context"}});
                    let attached = json!({"method":"Target.attachedToTarget","params":{"sessionId":"selected-session","waitingForDebugger":mismatch!=3,"targetInfo":info}});
                    ws.send(Message::Text(attached.to_string().into())).await.unwrap();
                    json!({"targetId":"selected"})
                }
                "Page.enable" => {
                    assert!(selected);
                    page = true;
                    json!({})
                }
                "DOM.enable" => {
                    assert!(selected);
                    dom = true;
                    json!({})
                }
                "Accessibility.enable" => {
                    assert!(selected);
                    ax = true;
                    json!({})
                }
                "Fetch.enable" => {
                    assert!(selected);
                    fetch = true;
                    json!({})
                }
                "Runtime.runIfWaitingForDebugger" => {
                    let session = v["sessionId"].as_str().unwrap().to_string();
                    if !selected {
                        trace.unauthorized += 1;
                    }
                    assert!(root && children && fetch && page && dom && ax);
                    trace.resumed.push(session);
                    json!({})
                }
                "Page.navigate" => {
                    if !selected || !root || !fetch {
                        trace.unauthorized += 1;
                    }
                    trace.navigations += 1;
                    json!({"frameId":"selected"})
                }
                "Fixture.unexpected" => {
                    let kind = v["params"]["kind"].as_str().unwrap();
                    let mut e = json!({"method":"Target.attachedToTarget","params":{"sessionId":"unexpected-session","waitingForDebugger":true,"targetInfo":{"targetId":"unexpected","type":kind,"url":"https://ungranted.example/login","browserContextId":"owned-context"}}});
                    if kind != "page" {
                        e["sessionId"] = json!("selected-session")
                    }
                    ws.send(Message::Text(e.to_string().into())).await.unwrap();
                    json!({})
                }
                "Fixture.unknownFetch" => {
                    ws.send(Message::Text(json!({"method":"Fetch.requestPaused","sessionId":"unexpected-session","params":{"requestId":"unknown-request","request":{"url":"https://example.com/docs"}}}).to_string().into())).await.unwrap();
                    json!({})
                }
                "Fetch.continueRequest" => {
                    if !selected {
                        trace.unauthorized += 1;
                    }
                    json!({})
                }
                "Fetch.failRequest" => {
                    assert_eq!(v["sessionId"], "unexpected-session");
                    json!({})
                }
                "Target.detachFromTarget" => {
                    trace.unauthorized += 1;
                    json!({})
                }
                "Target.closeTarget" => {
                    assert!(v["sessionId"].is_null());
                    json!({"success":true})
                }
                _ => panic!("unexpected fixture method {method}"),
            };
            if ws.send(Message::Text(json!({"id":v["id"],"result":result}).to_string().into())).await.is_err() {
                break;
            }
        }
        trace
    });
    let (ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}")).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    (
        Browser {
            ws,
            next: 0,
            epoch: 0,
            session: String::new(),
            target: String::new(),
            origin: "https://example.com".into(),
            child: None,
            directory: dir.path().join("owned"),
            last_snapshot: None,
            creating_context: String::new(),
            pending_attachment: None,
            guarded: false,
            startup: true,
        },
        server,
        dir,
    )
}
#[tokio::test]
async fn root_guard_precedes_creation_and_only_guarded_response_bound_target_resumes() {
    for kind in ["page", "worker", "iframe"] {
        let (mut b, server, _dir) = bootstrap(0).await;
        let token = CancellationToken::new();
        b.create_guarded_target("owned-context", &token).await.unwrap();
        b.command("Page.navigate", json!({"url":"https://example.com/docs"}), true, &token).await.unwrap();
        assert!(b.command("Fixture.unexpected", json!({"kind":kind}), true, &token).await.is_err());
        b.close().await;
        let trace = server.await.unwrap();
        assert_eq!(trace.resumed, vec!["selected-session"]);
        assert_eq!(trace.navigations, 1);
        assert_eq!(trace.unauthorized, 0);
        assert!(trace
            .commands
            .iter()
            .any(|v| v["method"] == "Target.closeTarget" && v["params"]["targetId"] == "unexpected"));
    }
}
#[tokio::test]
async fn wrong_bootstrap_target_is_never_resumed_or_navigated() {
    let (mut b, server, _dir) = bootstrap(1).await;
    assert!(b.create_guarded_target("owned-context", &CancellationToken::new()).await.is_err());
    b.close().await;
    let trace = server.await.unwrap();
    assert!(trace.resumed.is_empty());
    assert_eq!(trace.navigations, 0);
    assert_eq!(trace.unauthorized, 0);
}
#[tokio::test]
async fn unknown_session_fetch_is_failed_in_its_own_session() {
    let (mut b, server, _dir) = bootstrap(0).await;
    let token = CancellationToken::new();
    b.create_guarded_target("owned-context", &token).await.unwrap();
    assert!(b.command("Fixture.unknownFetch", json!({}), true, &token).await.is_err());
    b.close().await;
    let trace = server.await.unwrap();
    assert_eq!(trace.unauthorized, 0);
    assert!(trace
        .commands
        .iter()
        .any(|v| v["method"] == "Fetch.failRequest" && v["sessionId"] == "unexpected-session"));
}
#[tokio::test]
async fn foreign_context_unpaused_target_or_unsupported_guard_never_start() {
    for mismatch in 2..=4 {
        let (mut b, server, _dir) = bootstrap(mismatch).await;
        assert!(b.create_guarded_target("owned-context", &CancellationToken::new()).await.is_err());
        b.close().await;
        let trace = server.await.unwrap();
        assert!(trace.resumed.is_empty());
        assert_eq!(trace.navigations, 0);
        assert_eq!(trace.unauthorized, 0);
        if mismatch == 4 {
            assert!(!trace.commands.iter().any(|v| v["method"] == "Target.createTarget"));
        }
    }
}
