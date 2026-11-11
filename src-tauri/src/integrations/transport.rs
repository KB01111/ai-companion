//! Bounded wire readers; transport errors never carry peer content into application state.
use super::*;
use futures_util::{future, stream::BoxStream, StreamExt};
use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use rmcp::{
    model::{ClientJsonRpcMessage, ServerJsonRpcMessage},
    transport::streamable_http_client::{
        SseError, StreamableHttpClient, StreamableHttpClientTransportConfig, StreamableHttpError,
        StreamableHttpPostResponse,
    },
};
use rmcp::{service::RunningService, RoleClient, ServiceExt};
use sse_stream::{Sse, SseStream};
use std::{collections::HashMap, process::Stdio, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
const WIRE_LIMIT: usize = 1024 * 1024;
type WireError = StreamableHttpError<std::io::Error>;
fn bad() -> std::io::Error {
    std::io::Error::other("MCP transport failed or exceeded its wire budget")
}
fn failed() -> AppError {
    AppError::InvalidInput(
        "MCP transport failed. Check setup; inspect external state before repeating an action.".into(),
    )
}
pub(super) struct Connection {
    service: RunningService<RoleClient, ()>,
    child: Option<Box<dyn ChildWrapper>>,
}
impl std::ops::Deref for Connection {
    type Target = RunningService<RoleClient, ()>;
    fn deref(&self) -> &Self::Target {
        &self.service
    }
}
impl Connection {
    pub async fn close_with_timeout(&mut self, d: Duration) {
        let _ = self.service.close_with_timeout(d).await;
        if let Some(mut child) = self.child.take() {
            let _ = Box::into_pin(child.kill()).await;
            let _ = child.wait().await;
        }
    }
}
pub(super) async fn connect(c: &Connector, key: Option<&str>, token: &CancellationToken) -> AppResult<Connection> {
    let mut child: Option<Box<dyn ChildWrapper>> = None;
    let result = match &c.transport {
        Transport::Stdio { program, args, secret_env } => {
            let mut command = tokio::process::Command::new(std::fs::canonicalize(program).map_err(|_| failed())?);
            command.args(args).env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
            if let Some(root) = std::env::var_os("SystemRoot") {
                command.env("SystemRoot", root);
            }
            if let Some(env) = secret_env {
                command.env(
                    env,
                    key.ok_or_else(|| AppError::NotConfigured("Save this connector's credential first.".into()))?,
                );
            }
            let mut command = CommandWrap::from(command);
            command.wrap(KillOnDrop);
            #[cfg(windows)]
            {
                use process_wrap::tokio::{CreationFlags, JobObject};
                use windows::Win32::System::Threading::CREATE_NO_WINDOW;
                command.wrap(CreationFlags(CREATE_NO_WINDOW)).wrap(JobObject);
            }
            let mut process = command.spawn().map_err(|_| failed())?;
            let stdout = process.inner_mut().stdout().take().ok_or_else(failed)?;
            let stdin = process.inner_mut().stdin().take().ok_or_else(failed)?;
            child = Some(process);
            use rmcp::transport::async_rw::JsonRpcMessageCodec;
            use tokio_util::codec::{FramedRead, FramedWrite};
            let reader =
                FramedRead::new(stdout, JsonRpcMessageCodec::<ServerJsonRpcMessage>::new_with_max_length(WIRE_LIMIT))
                    .take_while(|r| future::ready(r.is_ok()))
                    .map(|r| r.expect("checked message"));
            let writer =
                FramedWrite::new(stdin, JsonRpcMessageCodec::<ClientJsonRpcMessage>::new_with_max_length(WIRE_LIMIT));
            tokio::select! {biased;_=token.cancelled()=>Err(failed()),r=tokio::time::timeout(Duration::from_secs(20),().serve((writer,reader)))=>r.map_err(|_|failed()).and_then(|r|r.map_err(|_|failed()))}
        }
        Transport::Https { endpoint, header } => {
            let mut headers = reqwest::header::HeaderMap::new();
            if let Some(h) = header.as_deref().or(c.oauth.as_ref().map(|_| "authorization")) {
                let k = key.ok_or_else(|| AppError::NotConfigured("Save this connector's credential first.".into()))?;
                let value = if h == "authorization" { format!("Bearer {k}") } else { k.into() };
                headers.insert(
                    reqwest::header::HeaderName::from_bytes(h.as_bytes()).map_err(|_| failed())?,
                    reqwest::header::HeaderValue::from_str(&value).map_err(|_| failed())?,
                );
            }
            let mut builder = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .default_headers(headers)
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(45));
            if c.public_network_only {
                // Checked on every new connection: the addresses connected to are exactly the ones validated here,
                // so DNS answers that change after install cannot reach a local or private address.
                if targets_private_literal(endpoint) {
                    return Err(failed());
                }
                builder = builder.dns_resolver(Arc::new(PublicOnly));
            }
            let client = builder.build().map_err(|_| failed())?;
            let transport = rmcp::transport::StreamableHttpClientTransport::with_client(
                BoundedHttp(client),
                StreamableHttpClientTransportConfig::with_uri(endpoint.clone()),
            );
            tokio::select! {biased;_=token.cancelled()=>Err(failed()),r=tokio::time::timeout(Duration::from_secs(20),().serve(transport))=>r.map_err(|_|failed()).and_then(|r|r.map_err(|_|failed()))}
        }
    };
    match result {
        Ok(service) => Ok(Connection { service, child }),
        Err(e) => {
            if let Some(mut child) = child {
                let _ = Box::into_pin(child.kill()).await;
                let _ = child.wait().await;
            }
            Err(e)
        }
    }
}
/// Whether the endpoint's host is an IP literal in a non-public range (names are checked by [`PublicOnly`]).
pub(super) fn targets_private_literal(endpoint: &str) -> bool {
    url::Url::parse(endpoint)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .and_then(|h| h.trim_matches(['[', ']']).parse::<std::net::IpAddr>().ok())
        .is_some_and(|ip| crate::security::endpoint::private_ip(&ip))
}
/// DNS resolver that drops loopback, private and link-local answers. If nothing public remains the connection fails.
pub(super) struct PublicOnly;
impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let found = tokio::task::spawn_blocking(move || {
                use std::net::ToSocketAddrs;
                (host.as_str(), 0).to_socket_addrs().map(|a| a.collect::<Vec<_>>())
            })
            .await
            .map_err(|_| "name lookup failed")?
            .map_err(|_| "name lookup failed")?;
            let public: Vec<_> =
                found.into_iter().filter(|a| !crate::security::endpoint::private_ip(&a.ip())).collect();
            if public.is_empty() {
                return Err("name resolves only to local or private addresses".into());
            }
            Ok(Box::new(public.into_iter()) as reqwest::dns::Addrs)
        })
    }
}
#[derive(Clone)]
struct BoundedHttp(reqwest::Client);
fn stream(response: reqwest::Response) -> BoxStream<'static, Result<Sse, SseError>> {
    let mut count = 0usize;
    let bytes = response.bytes_stream().map(move |chunk| {
        let chunk = chunk.map_err(|_| bad())?;
        count = count.saturating_add(chunk.len());
        if count > WIRE_LIMIT {
            Err(bad())
        } else {
            Ok(chunk)
        }
    });
    SseStream::from_bytes_stream(bytes).boxed()
}
impl BoundedHttp {
    fn request(
        &self,
        method: reqwest::Method,
        uri: &str,
        session: Option<&str>,
        headers: HashMap<reqwest::header::HeaderName, reqwest::header::HeaderValue>,
    ) -> reqwest::RequestBuilder {
        let mut r = self.0.request(method, uri).header("accept", "application/json, text/event-stream");
        if let Some(s) = session {
            r = r.header("mcp-session-id", s)
        }
        for (k, v) in headers {
            if k.as_str() == "mcp-protocol-version" {
                r = r.header(k, v)
            }
        }
        r
    }
}
impl StreamableHttpClient for BoundedHttp {
    type Error = std::io::Error;
    async fn post_message(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session: Option<Arc<str>>,
        _auth: Option<String>,
        headers: HashMap<reqwest::header::HeaderName, reqwest::header::HeaderValue>,
    ) -> Result<StreamableHttpPostResponse, WireError> {
        let mut response = self
            .request(reqwest::Method::POST, &uri, session.as_deref(), headers)
            .json(&message)
            .send()
            .await
            .map_err(|_| WireError::Client(bad()))?;
        let status = response.status();
        if status == reqwest::StatusCode::ACCEPTED || status == reqwest::StatusCode::NO_CONTENT {
            return Ok(StreamableHttpPostResponse::Accepted);
        }
        if !status.is_success() {
            return Err(WireError::Client(bad()));
        }
        let session = response.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()).map(str::to_string);
        let content = response.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("");
        if content.starts_with("text/event-stream") {
            return Ok(StreamableHttpPostResponse::Sse(stream(response), session));
        }
        if !content.starts_with("application/json") {
            return Err(WireError::Client(bad()));
        }
        let mut body = vec![];
        while let Some(chunk) = response.chunk().await.map_err(|_| WireError::Client(bad()))? {
            if body.len() + chunk.len() > WIRE_LIMIT {
                return Err(WireError::Client(bad()));
            }
            body.extend_from_slice(&chunk)
        }
        let message = serde_json::from_slice(&body).map_err(|_| WireError::Client(bad()))?;
        Ok(StreamableHttpPostResponse::Json(message, session))
    }
    async fn delete_session(
        &self,
        uri: Arc<str>,
        session: Arc<str>,
        _auth: Option<String>,
        headers: HashMap<reqwest::header::HeaderName, reqwest::header::HeaderValue>,
    ) -> Result<(), WireError> {
        let response = self
            .request(reqwest::Method::DELETE, &uri, Some(&session), headers)
            .send()
            .await
            .map_err(|_| WireError::Client(bad()))?;
        if response.status().is_success() || response.status() == reqwest::StatusCode::METHOD_NOT_ALLOWED {
            Ok(())
        } else {
            Err(WireError::Client(bad()))
        }
    }
    async fn get_stream(
        &self,
        uri: Arc<str>,
        session: Arc<str>,
        last: Option<String>,
        _auth: Option<String>,
        headers: HashMap<reqwest::header::HeaderName, reqwest::header::HeaderValue>,
    ) -> Result<BoxStream<'static, Result<Sse, SseError>>, WireError> {
        let mut r = self.request(reqwest::Method::GET, &uri, Some(&session), headers);
        if let Some(last) = last {
            r = r.header("last-event-id", last)
        }
        let response = r.send().await.map_err(|_| WireError::Client(bad()))?;
        if response.status() == reqwest::StatusCode::METHOD_NOT_ALLOWED {
            return Err(WireError::ServerDoesNotSupportSse);
        }
        if !response.status().is_success() {
            return Err(WireError::Client(bad()));
        }
        Ok(stream(response))
    }
}
