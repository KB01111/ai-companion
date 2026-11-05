//! Typed CDP transport for an owned managed Chromium target.
use super::*;
use futures_util::{SinkExt, StreamExt};
use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio_tungstenite::{
    tungstenite::{protocol::WebSocketConfig, Message},
    MaybeTlsStream, WebSocketStream,
};
type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;
#[cfg(test)]
#[path = "browser_policy_tests.rs"]
mod policy_tests;
#[derive(Clone)]
struct BrowserSnapshot {
    frame: Value,
    dom: Value,
    accessibility: Value,
    epoch: u64,
    location: String,
    elements: Vec<Element>,
}
impl BrowserSnapshot {
    fn revision(&self) -> String {
        hash_params(&json!({"frame":self.frame,"dom":self.dom,"accessibility":self.accessibility,"epoch":self.epoch}))
    }
}
pub struct Browser {
    ws: Socket,
    next: u64,
    epoch: u64,
    session: String,
    target: String,
    origin: String,
    child: Option<Box<dyn ChildWrapper>>,
    directory: PathBuf,
    last_snapshot: Option<BrowserSnapshot>,
    creating_context: String,
    pending_attachment: Option<Value>,
    guarded: bool,
    startup: bool,
}
fn extract(raw: &Value) -> AppResult<Vec<Element>> {
    fn walk(v: &Value, out: &mut Vec<Element>) -> AppResult<()> {
        if out.len() > 1500 {
            return Err(failed());
        }
        let tag = v["nodeName"].as_str().unwrap_or_default().to_lowercase();
        let attrs = v["attributes"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let pairs =
            attrs.chunks_exact(2).filter_map(|p| Some((p[0].as_str()?, p[1].as_str()?))).collect::<HashMap<_, _>>();
        if pairs.get("type").is_some_and(|t| ["password", "email"].contains(t))
            || pairs.iter().any(|(k, v)| {
                ["aria-label", "title", "name", "id", "autocomplete", "href", "action"].contains(k) && protected(v)
            })
            || (tag == "#text" && protected(v["nodeValue"].as_str().unwrap_or_default()))
        {
            return Err(denied());
        }
        if tag == "iframe" || tag == "frame" || tag == "webview" {
            return Err(denied());
        }
        if ["a", "button", "input", "textarea", "select", "option"].contains(&tag.as_str())
            || pairs.contains_key("role")
        {
            let label = pairs.get("aria-label").or(pairs.get("title")).or(pairs.get("name")).copied().unwrap_or(&tag);
            if label.len() > 240 {
                return Err(denied());
            }
            out.push(Element {
                id: v["nodeId"].to_string(),
                role: tag.clone(),
                label: label.into(),
                editable: tag == "textarea"
                    || (tag == "input"
                        && pairs.get("type").is_none_or(|t| ["text", "search", "url", "number"].contains(t))),
            });
        }
        if let Some(children) = v["children"].as_array() {
            for c in children {
                walk(c, out)?
            }
        }
        if v.get("shadowRoots").is_some() {
            return Err(denied());
        }
        Ok(())
    }
    let mut out = vec![];
    walk(raw, &mut out)?;
    Ok(out)
}

impl Browser {
    pub async fn start(profile: &Path, url: &str, token: &CancellationToken) -> AppResult<Self> {
        let url = allowed_url(url)?;
        let origin = url::Url::parse(&url).map_err(|_| denied())?.origin().ascii_serialization();
        let executable = runtime::verify(profile, token)?;
        let directory = runtime::session_directory(profile)?;
        let mut command = tokio::process::Command::new(executable);
        command
            .env_clear()
            .args([
                "--headless=new",
                "--remote-debugging-address=127.0.0.1",
                "--remote-debugging-port=0",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-networking",
                "--disable-component-update",
                "--disable-sync",
                "--disable-extensions",
                "--disable-breakpad",
                "--metrics-recording-only",
                "about:blank",
            ])
            .arg(format!("--user-data-dir={}", directory.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for key in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
            if let Some(v) = std::env::var_os(key) {
                command.env(key, v);
            }
        }
        let mut command = CommandWrap::from(command);
        command.wrap(KillOnDrop);
        #[cfg(windows)]
        {
            use process_wrap::tokio::{CreationFlags, JobObject};
            use windows::Win32::System::Threading::CREATE_NO_WINDOW;
            command.wrap(CreationFlags(CREATE_NO_WINDOW)).wrap(JobObject);
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(_) => {
                let _ = std::fs::remove_dir_all(&directory);
                return Err(failed());
            }
        };
        let result = async {
            let data = loop {
                if token.is_cancelled() {
                    return Err(failed());
                }
                if let Ok(data) = tokio::fs::read_to_string(directory.join("DevToolsActivePort")).await {
                    break data;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            };
            let mut lines = data.lines();
            let port = lines.next().and_then(|v| v.parse::<u16>().ok()).ok_or_else(failed)?;
            let path = lines
                .next()
                .filter(|p| {
                    p.starts_with("/devtools/browser/")
                        && p.len() < 100
                        && p.chars().all(|c| c.is_ascii_alphanumeric() || "/-".contains(c))
                })
                .ok_or_else(failed)?;
            let (ws, _) = tokio_tungstenite::connect_async_with_config(
                format!("ws://127.0.0.1:{port}{path}"),
                Some(
                    WebSocketConfig::default()
                        .max_message_size(Some(4 * 1024 * 1024))
                        .max_frame_size(Some(4 * 1024 * 1024)),
                ),
                true,
            )
            .await
            .map_err(|_| failed())?;
            Ok(ws)
        };
        let ws = match tokio::time::timeout(Duration::from_secs(20), result).await {
            Ok(Ok(ws)) => ws,
            _ => {
                let _ = Box::into_pin(child.kill()).await;
                let _ = child.wait().await;
                let _ = std::fs::remove_dir_all(&directory);
                return Err(failed());
            }
        };
        let mut b = Self {
            ws,
            next: 0,
            epoch: 0,
            session: String::new(),
            target: String::new(),
            origin,
            child: Some(child),
            directory,
            last_snapshot: None,
            creating_context: String::new(),
            pending_attachment: None,
            guarded: false,
            startup: true,
        };
        let setup = async {
            let context = b
                .command("Target.createBrowserContext", json!({"disposeOnDetach":true}), false, token)
                .await?["browserContextId"]
                .as_str()
                .ok_or_else(failed)?
                .to_string();
            b.command(
                "Browser.setDownloadBehavior",
                json!({"behavior":"deny","browserContextId":context}),
                false,
                token,
            )
            .await?;
            b.create_guarded_target(&context, token).await?;
            b.command("Page.navigate", json!({"url":url}), true, token).await?;
            for _ in 0..100 {
                let frame = b.command("Page.getFrameTree", json!({}), true, token).await?;
                if frame["frameTree"]["frame"]["url"] == url {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(failed())
        }
        .await;
        if let Err(e) = setup {
            b.close().await;
            return Err(e);
        }
        Ok(b)
    }
    async fn send_event_reply(&mut self, method: &str, params: Value, session: Option<&str>) -> AppResult<()> {
        self.next += 1;
        let mut message = json!({"id":self.next,"method":method,"params":params});
        if let Some(session) = session {
            message["sessionId"] = json!(session)
        }
        self.ws.send(Message::Text(message.to_string().into())).await.map_err(|_| failed())
    }
    async fn attachment(&mut self, params: &Value) -> AppResult<()> {
        let info = &params["targetInfo"];
        let target = info["targetId"].as_str().filter(|s| !s.is_empty()).ok_or_else(denied)?;
        let session = params["sessionId"].as_str().filter(|s| !s.is_empty()).ok_or_else(denied)?;
        let expected = !self.guarded
            && info["type"] == "page"
            && info["url"] == "about:blank"
            && info["browserContextId"] == self.creating_context
            && params["waitingForDebugger"] == true;
        if expected && self.target.is_empty() && self.pending_attachment.is_none() {
            self.pending_attachment = Some(params.clone());
            return Ok(());
        }
        if expected && info["targetId"] == self.target && self.session.is_empty() {
            self.session = session.into();
            return Ok(());
        }
        // The fresh process may already own its inert startup page. Close it without adoption.
        let startup_blank = self.startup
            && self.target.is_empty()
            && info["type"] == "page"
            && info["url"] == "about:blank"
            && params["waitingForDebugger"] == false
            && info["openerId"].is_null()
            && info["browserContextId"] != self.creating_context;
        self.send_event_reply("Target.closeTarget", json!({"targetId":target}), None).await?;
        if startup_blank {
            Ok(())
        } else {
            Err(denied())
        }
    }
    async fn create_guarded_target(&mut self, context: &str, token: &CancellationToken) -> AppResult<()> {
        self.creating_context = context.into();
        let policy = json!({"autoAttach":true,"waitForDebuggerOnStart":true,"flatten":true,"filter":[{"type":"browser","exclude":true},{"type":"tab","exclude":true},{}]});
        // Root ACK precedes creation: pinned Chromium holds popup main requests at this boundary.
        self.command("Target.setAutoAttach", policy.clone(), false, token).await?;
        self.target = self
            .command("Target.createTarget", json!({"url":"about:blank","browserContextId":context}), false, token)
            .await?["targetId"]
            .as_str()
            .ok_or_else(denied)?
            .into();
        if let Some(attached) = self.pending_attachment.take() {
            if attached["targetInfo"]["targetId"] != self.target
                || attached["targetInfo"]["browserContextId"] != context
                || attached["waitingForDebugger"] != true
            {
                return Err(denied());
            }
            self.session = attached["sessionId"].as_str().ok_or_else(denied)?.into();
        }
        if self.session.is_empty() {
            self.command("Target.getTargets", json!({}), false, token).await?;
        }
        if self.session.is_empty() {
            return Err(denied());
        }
        self.command("Target.setAutoAttach", policy, true, token).await?;
        self.command("Page.enable", json!({}), true, token).await?;
        self.command("DOM.enable", json!({}), true, token).await?;
        self.command("Accessibility.enable", json!({}), true, token).await?;
        self.command(
            "Fetch.enable",
            json!({"handleAuthRequests":true,"patterns":[{"resourceType":"Document","requestStage":"Request"}]}),
            true,
            token,
        )
        .await?;
        self.guarded = true;
        self.startup = false;
        // Only this exact response-bound paused target is resumed, after every guard ACK.
        self.command("Runtime.runIfWaitingForDebugger", json!({}), true, token).await?;
        Ok(())
    }
    async fn command(
        &mut self,
        method: &str,
        params: Value,
        page: bool,
        token: &CancellationToken,
    ) -> AppResult<Value> {
        self.next += 1;
        let id = self.next;
        let mut m = json!({"id":id,"method":method,"params":params});
        if page {
            m["sessionId"] = json!(self.session);
        }
        let operation = async {
            self.ws.send(Message::Text(m.to_string().into())).await.map_err(|_| failed())?;
            loop {
                let msg = self.ws.next().await.ok_or_else(failed)?.map_err(|_| failed())?;
                let Message::Text(text) = msg else {
                    if matches!(msg, Message::Close(_)) {
                        return Err(failed());
                    }
                    continue;
                };
                let v: Value = serde_json::from_str(&text).map_err(|_| failed())?;
                if v["method"] == "Target.attachedToTarget" {
                    self.attachment(&v["params"]).await?;
                    continue;
                }
                if ["DOM.documentUpdated", "Page.frameNavigated", "Page.frameStartedLoading"]
                    .iter()
                    .any(|m| v["method"] == *m)
                {
                    self.epoch = self.epoch.wrapping_add(1);
                }
                if ["Page.javascriptDialogOpening", "Fetch.authRequired", "Inspector.detached"]
                    .iter()
                    .any(|m| v["method"] == *m)
                {
                    return Err(denied());
                }
                if v["method"] == "Target.detachedFromTarget" && v["params"]["sessionId"] == self.session {
                    return Err(denied());
                }
                if v["method"] == "Fetch.requestPaused" {
                    let raw = v["params"]["request"]["url"].as_str().unwrap_or_default();
                    let source = v["sessionId"].as_str().filter(|s| !s.is_empty()).ok_or_else(denied)?;
                    let allowed = source == self.session
                        && self.guarded
                        && allowed_url(raw)
                            .ok()
                            .and_then(|u| url::Url::parse(&u).ok())
                            .is_some_and(|u| u.origin().ascii_serialization() == self.origin);
                    let cmd = if allowed { "Fetch.continueRequest" } else { "Fetch.failRequest" };
                    let mut p = json!({"requestId":v["params"]["requestId"]});
                    if !allowed {
                        p["errorReason"] = json!("BlockedByClient");
                    }
                    self.send_event_reply(cmd, p, Some(source)).await?;
                    if !allowed {
                        return Err(denied());
                    }
                }
                if v["method"] == "Target.targetDestroyed" && v["params"]["targetId"] == self.target {
                    return Err(denied());
                }
                if v["id"] == id {
                    if v.get("error").is_some() {
                        return Err(failed());
                    }
                    return Ok(v["result"].clone());
                }
            }
        };
        tokio::select! {biased;_=token.cancelled()=>Err(failed()),r=tokio::time::timeout(Duration::from_secs(10),operation)=>r.map_err(|_|failed())?}
    }
    async fn snapshot(&mut self, token: &CancellationToken) -> AppResult<BrowserSnapshot> {
        if !self.guarded {
            return Err(denied());
        }
        let frame = self.command("Page.getFrameTree", json!({}), true, token).await?;
        let raw = frame["frameTree"]["frame"]["url"].as_str().ok_or_else(failed)?;
        let location = allowed_url(raw)?;
        if url::Url::parse(&location).map_err(|_| denied())?.origin().ascii_serialization() != self.origin {
            return Err(denied());
        }
        let dom = self.command("DOM.getDocument", json!({"depth":-1,"pierce":false}), true, token).await?;
        let epoch = self.epoch;
        let elements = extract(&dom["root"])?;
        let accessibility = self.command("Accessibility.getFullAXTree", json!({}), true, token).await?;
        if epoch != self.epoch {
            return Err(denied());
        }
        Ok(BrowserSnapshot { frame, dom, accessibility, epoch, location, elements })
    }
}
#[async_trait::async_trait]
impl Driver for Browser {
    fn browser(&self) -> bool {
        true
    }
    async fn observe(&mut self, token: &CancellationToken) -> AppResult<Observation> {
        let snapshot = self.snapshot(token).await?;
        let screenshot = self
            .command("Page.captureScreenshot", json!({"format":"png","captureBeyondViewport":false}), true, token)
            .await?["data"]
            .as_str()
            .filter(|s| s.len() <= 2 * 1024 * 1024)
            .map(str::to_string);
        if self.epoch != snapshot.epoch {
            return Err(denied());
        }
        let revision = snapshot.revision();
        let o = Observation {
            revision,
            location: snapshot.location.clone(),
            elements: snapshot.elements.clone(),
            screenshot,
        };
        self.last_snapshot = Some(snapshot);
        Ok(o)
    }
    async fn act(&mut self, action: &Action, observation: &Observation, token: &CancellationToken) -> AppResult<()> {
        if token.is_cancelled() || !self.guarded {
            return Err(failed());
        }
        match action {
            Action::Navigate { url } => {
                let url = allowed_url(url)?;
                if url::Url::parse(&url).map_err(|_| denied())?.origin().ascii_serialization() != self.origin {
                    return Err(denied());
                }
                self.command("Page.navigate", json!({"url":url}), true, token).await?;
            }
            Action::Click { element } => {
                let node = element.parse::<u64>().map_err(|_| denied())?;
                let b = self.command("DOM.getBoxModel", json!({"nodeId":node}), true, token).await?;
                let q = b["model"]["content"].as_array().filter(|a| a.len() == 8).ok_or_else(denied)?;
                let x = (q[0].as_f64().ok_or_else(denied)? + q[4].as_f64().ok_or_else(denied)?) / 2.0;
                let y = (q[1].as_f64().ok_or_else(denied)? + q[5].as_f64().ok_or_else(denied)?) / 2.0;
                let hit = self
                    .command(
                        "DOM.getNodeForLocation",
                        json!({"x":x as i32,"y":y as i32,"includeUserAgentShadowDOM":false}),
                        true,
                        token,
                    )
                    .await?;
                if hit["nodeId"] != node {
                    return Err(denied());
                }
                for event in ["mousePressed", "mouseReleased"] {
                    self.command(
                        "Input.dispatchMouseEvent",
                        json!({"type":event,"x":x,"y":y,"button":"left","clickCount":1}),
                        true,
                        token,
                    )
                    .await?;
                }
            }
            Action::Fill { element, text } => {
                let node = element.parse::<u64>().map_err(|_| denied())?;
                let before = self
                    .last_snapshot
                    .as_ref()
                    .filter(|s| s.revision() == observation.revision)
                    .cloned()
                    .ok_or_else(denied)?;
                if !before.elements.iter().any(|e| e.id == *element && e.editable) {
                    return Err(denied());
                }
                fn backend(v: &Value, node: u64) -> Option<u64> {
                    if v["nodeId"] == node {
                        return v["backendNodeId"].as_u64();
                    }
                    v["children"].as_array()?.iter().find_map(|v| backend(v, node))
                }
                let backend = backend(&before.dom["root"], node).ok_or_else(denied)?;
                self.command("DOM.focus", json!({"nodeId":node}), true, token).await?;
                let after = self.snapshot(token).await?;
                fn without_focus(ax: &Value) -> Value {
                    let mut copy = ax.clone();
                    if let Some(nodes) = copy["nodes"].as_array_mut() {
                        for node in nodes {
                            if let Some(p) = node["properties"].as_array_mut() {
                                p.retain(|p| p["name"] != "focused")
                            }
                        }
                    }
                    copy
                }
                if before.epoch != after.epoch
                    || before.frame != after.frame
                    || before.dom != after.dom
                    || without_focus(&before.accessibility) != without_focus(&after.accessibility)
                {
                    return Err(denied());
                }
                let nodes = after.accessibility["nodes"].as_array().ok_or_else(denied)?;
                let focused = nodes
                    .iter()
                    .filter(|n| {
                        n["properties"]
                            .as_array()
                            .is_some_and(|p| p.iter().any(|p| p["name"] == "focused" && p["value"]["value"] == true))
                    })
                    .collect::<Vec<_>>();
                if focused.len() != 1
                    || focused[0]["backendDOMNodeId"] != backend
                    || focused[0]["ignored"] == true
                    || focused[0]["properties"]
                        .as_array()
                        .is_some_and(|p| p.iter().any(|p| p["name"] == "readonly" && p["value"]["value"] == true))
                {
                    return Err(denied());
                }
                if token.is_cancelled() {
                    return Err(failed());
                }
                self.command("Input.insertText", json!({"text":text}), true, token).await?;
            }
            _ => return Err(denied()),
        }
        Ok(())
    }
    async fn close(&mut self) {
        self.last_snapshot = None;
        // Disconnecting first can release auto-attach pauses. Kill/drain the owned process first.
        if let Some(mut c) = self.child.take() {
            let _ = Box::into_pin(c.kill()).await;
            let _ = c.wait().await;
        }
        let _ = tokio::time::timeout(Duration::from_millis(100), self.ws.close(None)).await;
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn fixture(
        protected_page: bool,
        changed: bool,
    ) -> (Browser, tokio::task::JoinHandle<Vec<String>>, tempfile::TempDir) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(socket).await.unwrap();
            let mut methods = vec![];
            let mut field_value = "original";
            let mut focus_attack = "";
            let mut focused = 0u64;
            while let Some(Ok(Message::Text(raw))) = ws.next().await {
                let v: Value = serde_json::from_str(&raw).unwrap();
                let method = v["method"].as_str().unwrap().to_string();
                methods.push(method.clone());
                let result = match method.as_str() {
                    "Fixture.focusOther" => {
                        focus_attack = "other";
                        json!({})
                    }
                    "Fixture.focusPassword" => {
                        focus_attack = "password";
                        json!({})
                    }
                    "Fixture.retype" => {
                        focus_attack = "retype";
                        json!({})
                    }
                    "DOM.focus" => {
                        focused = if ["other", "password"].contains(&focus_attack) { 8 } else { 7 };
                        json!({})
                    }
                    "Fixture.popup" => {
                        let kind = v["params"]["kind"].as_str().unwrap_or("page");
                        let mut event = json!({"method":"Target.attachedToTarget","params":{"sessionId":"unselected","waitingForDebugger":true,"targetInfo":{"targetId":"popup","type":kind,"url":"https://other.example/login","browserContextId":"other-context"}}});
                        if kind != "page" {
                            event["sessionId"] = json!("session")
                        }
                        ws.send(Message::Text(event.to_string().into())).await.unwrap();
                        json!({})
                    }
                    "Fixture.changeValue" => {
                        field_value = "changed";
                        json!({})
                    }
                    "Accessibility.getFullAXTree" => {
                        json!({"nodes":[{"nodeId":"7","backendDOMNodeId":107,"role":{"value":"textbox"},"value":{"type":"string","value":field_value},"properties":[{"name":"focused","value":{"value":focused==7}}]},{"nodeId":"8","backendDOMNodeId":108,"role":{"value":"textbox"},"value":{"value":if focus_attack=="password"&&focused==8{"PRIVATE_PASSWORD"}else{"other original"}},"properties":[{"name":"focused","value":{"value":focused==8}}]}]})
                    }
                    "Page.getFrameTree" => {
                        json!({"frameTree":{"frame":{"url":"https://example.com/docs","loaderId":"loader-1"}}})
                    }
                    "DOM.getDocument" => {
                        json!({"root":{"nodeId":1,"nodeName":"HTML","children":[{"nodeId":7,"backendNodeId":107,"nodeName":"INPUT","attributes":["type",if protected_page ||(focused==7&&focus_attack=="retype"){"password"}else{"text"},"aria-label","Document title"]},{"nodeId":8,"backendNodeId":108,"nodeName":"INPUT","attributes":["type",if focus_attack=="password"&&focused==8{"password"}else{"text"},"aria-label","Other field"]}]}})
                    }
                    "Page.captureScreenshot" => {
                        if changed {
                            ws.send(Message::Text(
                                json!({"method":"DOM.documentUpdated","sessionId":"session"}).to_string().into(),
                            ))
                            .await
                            .unwrap();
                        }
                        use base64::Engine;
                        let png = crate::screenshot::encode_bgra(1, 1, vec![1, 2, 3, 255]).unwrap();
                        json!({"data":base64::engine::general_purpose::STANDARD.encode(png)})
                    }
                    _ => json!({}),
                };
                if method != "Target.closeTarget" {
                    assert_eq!(v["sessionId"], "session");
                }
                ws.send(Message::Text(json!({"id":v["id"],"result":result}).to_string().into())).await.unwrap();
            }
            methods
        });
        let (ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}")).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let b = Browser {
            ws,
            next: 0,
            epoch: 0,
            session: "session".into(),
            target: "target".into(),
            origin: "https://example.com".into(),
            child: None,
            directory: dir.path().join("owned"),
            last_snapshot: None,
            creating_context: String::new(),
            pending_attachment: None,
            guarded: true,
            startup: false,
        };
        (b, server, dir)
    }
    #[tokio::test]
    async fn owned_cdp_websocket_observes_only_selected_session_and_local_pixels() {
        let (mut b, server, _dir) = fixture(false, false).await;
        let o = b.observe(&CancellationToken::new()).await.unwrap();
        assert_eq!(o.elements[0].id, "7");
        assert!(o.elements[0].editable);
        use base64::Engine;
        let pixels = base64::engine::general_purpose::STANDARD.decode(o.screenshot.unwrap()).unwrap();
        assert_eq!(image::load_from_memory(&pixels).unwrap().width(), 1);
        b.close().await;
        let methods = server.await.unwrap();
        assert_eq!(
            methods,
            vec!["Page.getFrameTree", "DOM.getDocument", "Accessibility.getFullAXTree", "Page.captureScreenshot"]
        );
    }
    #[tokio::test]
    async fn editable_value_changes_invalidate_revision_without_poll_noise() {
        let (mut b, server, _dir) = fixture(false, false).await;
        let token = CancellationToken::new();
        let before = b.observe(&token).await.unwrap();
        assert_eq!(before.revision, b.observe(&token).await.unwrap().revision);
        b.command("Fixture.changeValue", json!({}), true, &token).await.unwrap();
        let after = b.observe(&token).await.unwrap();
        b.close().await;
        server.await.unwrap();
        assert_ne!(before.revision, after.revision, "DOM attributes alone miss current form values");
    }
    #[tokio::test]
    async fn focus_side_changes_never_receive_insert_text() {
        for attack in ["Fixture.focusOther", "Fixture.focusPassword", "Fixture.retype"] {
            let (mut b, server, _dir) = fixture(false, false).await;
            let token = CancellationToken::new();
            let before = b.observe(&token).await.unwrap();
            b.command(attack, json!({}), true, &token).await.unwrap();
            let result =
                b.act(&Action::Fill { element: "7".into(), text: "public title".into() }, &before, &token).await;
            b.close().await;
            let methods = server.await.unwrap();
            assert!(result.is_err(), "accepted {attack}");
            assert!(!methods.iter().any(|m| m == "Input.insertText"));
            assert!(!serde_json::to_string(&before).unwrap().contains("PRIVATE_PASSWORD"));
        }
    }
    #[tokio::test]
    async fn unchanged_focused_editable_control_accepts_typed_fill() {
        let (mut b, server, _dir) = fixture(false, false).await;
        let token = CancellationToken::new();
        let before = b.observe(&token).await.unwrap();
        b.act(&Action::Fill { element: "7".into(), text: "public title".into() }, &before, &token).await.unwrap();
        b.close().await;
        assert_eq!(server.await.unwrap().iter().filter(|m| m.as_str() == "Input.insertText").count(), 1);
    }
    #[tokio::test]
    async fn unexpected_attached_targets_fail_closed_without_resume() {
        for kind in ["page", "worker", "iframe"] {
            let (mut b, server, _dir) = fixture(false, false).await;
            let result = b.command("Fixture.popup", json!({"kind":kind}), true, &CancellationToken::new()).await;
            b.close().await;
            let methods = server.await.unwrap();
            assert!(result.is_err(), "accepted {kind} target");
            assert!(!methods.iter().any(|m| m == "Runtime.runIfWaitingForDebugger"
                || m == "Target.detachFromTarget"
                || m == "Fetch.continueRequest"));
        }
    }
    #[tokio::test]
    async fn protected_browser_page_never_captures_screenshot() {
        let (mut b, server, _dir) = fixture(true, false).await;
        assert!(b.observe(&CancellationToken::new()).await.is_err());
        b.close().await;
        assert!(!server.await.unwrap().iter().any(|m| m == "Page.captureScreenshot"));
    }
    #[tokio::test]
    async fn document_invalidation_during_screenshot_refuses_observation() {
        let (mut b, server, _dir) = fixture(false, true).await;
        assert!(b.observe(&CancellationToken::new()).await.is_err());
        b.close().await;
        server.await.unwrap();
    }
    #[test]
    fn browser_dom_refuses_auth_frames_shadow_roots_and_password_nodes() {
        for node in [
            json!({"nodeName":"IFRAME"}),
            json!({"nodeName":"INPUT","attributes":["type","password"]}),
            json!({"nodeName":"BUTTON","attributes":["aria-label","Sign in"]}),
            json!({"nodeName":"DIV","shadowRoots":[]}),
        ] {
            assert!(extract(&node).is_err());
        }
    }
}
