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
pub struct Browser {
    ws: Socket,
    next: u64,
    epoch: u64,
    session: String,
    target: String,
    origin: String,
    child: Option<Box<dyn ChildWrapper>>,
    directory: PathBuf,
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
            b.target = b
                .command("Target.createTarget", json!({"url":"about:blank","browserContextId":context}), false, token)
                .await?["targetId"]
                .as_str()
                .ok_or_else(failed)?
                .to_string();
            b.session = b
                .command("Target.attachToTarget", json!({"targetId":b.target,"flatten":true}), false, token)
                .await?["sessionId"]
                .as_str()
                .ok_or_else(failed)?
                .to_string();
            b.command("Page.enable", json!({}), true, token).await?;
            b.command("DOM.enable", json!({}), true, token).await?;
            b.command("Accessibility.enable", json!({}), true, token).await?;
            b.command(
                "Fetch.enable",
                json!({"handleAuthRequests":true,"patterns":[{"resourceType":"Document","requestStage":"Request"}]}),
                true,
                token,
            )
            .await?;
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
                if ["DOM.documentUpdated", "Page.frameNavigated", "Page.frameStartedLoading"]
                    .iter()
                    .any(|m| v["method"] == *m)
                {
                    self.epoch = self.epoch.wrapping_add(1);
                }
                if [
                    "Page.javascriptDialogOpening",
                    "Fetch.authRequired",
                    "Inspector.detached",
                    "Target.detachedFromTarget",
                ]
                .iter()
                .any(|m| v["method"] == *m)
                {
                    return Err(denied());
                }
                if v["method"] == "Fetch.requestPaused" {
                    let raw = v["params"]["request"]["url"].as_str().unwrap_or_default();
                    let allowed = allowed_url(raw)
                        .ok()
                        .and_then(|u| url::Url::parse(&u).ok())
                        .is_some_and(|u| u.origin().ascii_serialization() == self.origin);
                    self.next += 1;
                    let cmd = if allowed { "Fetch.continueRequest" } else { "Fetch.failRequest" };
                    let mut p = json!({"requestId":v["params"]["requestId"]});
                    if !allowed {
                        p["errorReason"] = json!("BlockedByClient");
                    }
                    self.ws
                        .send(Message::Text(
                            json!({"id":self.next,"sessionId":self.session,"method":cmd,"params":p}).to_string().into(),
                        ))
                        .await
                        .map_err(|_| failed())?;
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
}
#[async_trait::async_trait]
impl Driver for Browser {
    fn browser(&self) -> bool {
        true
    }
    async fn observe(&mut self, token: &CancellationToken) -> AppResult<Observation> {
        let frame = self.command("Page.getFrameTree", json!({}), true, token).await?;
        let raw = frame["frameTree"]["frame"]["url"].as_str().ok_or_else(failed)?;
        let location = allowed_url(raw)?;
        if url::Url::parse(&location).map_err(|_| denied())?.origin().ascii_serialization() != self.origin {
            return Err(denied());
        }
        let dom = self.command("DOM.getDocument", json!({"depth":-1,"pierce":false}), true, token).await?;
        let epoch = self.epoch;
        let elements = extract(&dom["root"])?;
        // Current input values are properties, not necessarily reflected in DOM attributes.
        // This snapshot is hashed locally; values are never returned to the model or audit.
        let accessibility = self.command("Accessibility.getFullAXTree", json!({}), true, token).await?;
        let screenshot = self
            .command("Page.captureScreenshot", json!({"format":"png","captureBeyondViewport":false}), true, token)
            .await?["data"]
            .as_str()
            .filter(|s| s.len() <= 2 * 1024 * 1024)
            .map(str::to_string);
        if self.epoch != epoch {
            return Err(denied());
        }
        let revision = hash_params(&json!({"frame":frame,"dom":dom,"accessibility":accessibility,"epoch":epoch}));
        Ok(Observation { revision, location, elements, screenshot })
    }
    async fn act(&mut self, action: &Action, _observation: &Observation, token: &CancellationToken) -> AppResult<()> {
        if token.is_cancelled() {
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
                self.command("DOM.focus", json!({"nodeId":node}), true, token).await?;
                self.command("Input.insertText", json!({"text":text}), true, token).await?;
            }
            _ => return Err(denied()),
        }
        Ok(())
    }
    async fn close(&mut self) {
        let _ = tokio::time::timeout(Duration::from_millis(100), self.ws.close(None)).await;
        if let Some(mut c) = self.child.take() {
            let _ = Box::into_pin(c.kill()).await;
            let _ = c.wait().await;
        }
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
            while let Some(Ok(Message::Text(raw))) = ws.next().await {
                let v: Value = serde_json::from_str(&raw).unwrap();
                let method = v["method"].as_str().unwrap().to_string();
                methods.push(method.clone());
                let result = match method.as_str() {
                    "Fixture.changeValue" => {
                        field_value = "changed";
                        json!({})
                    }
                    "Accessibility.getFullAXTree" => {
                        json!({"nodes":[{"nodeId":"7","value":{"type":"string","value":field_value}}]})
                    }
                    "Page.getFrameTree" => {
                        json!({"frameTree":{"frame":{"url":"https://example.com/docs","loaderId":"loader-1"}}})
                    }
                    "DOM.getDocument" => {
                        json!({"root":{"nodeId":1,"nodeName":"HTML","children":[{"nodeId":7,"nodeName":"INPUT","attributes":["type",if protected_page{"password"}else{"text"},"aria-label","Document title"]}]}})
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
                assert_eq!(v["sessionId"], "session");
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
