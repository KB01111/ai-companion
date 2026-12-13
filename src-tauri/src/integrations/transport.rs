//! Bounded wire readers; transport errors never carry peer content into application state.
use super::*;
use futures_util::{future, stream::BoxStream, StreamExt};
use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use rmcp::{
    model::{ClientJsonRpcMessage, ServerJsonRpcMessage},
    transport::streamable_http_client::{
        SseError, StreamableHttpClient, StreamableHttpClientTransportConfig, StreamableHttpError,
        StreamableHttpPostResponse, StreamableHttpResponseLimits,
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
pub(crate) struct Connection {
    service: RunningService<RoleClient, ()>,
    child: Option<Box<dyn ChildWrapper>>,
    _ends_with_app: Option<crate::platform::job::EndsWithApp>,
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
        self._ends_with_app = None;
    }
}
/// Starts a local MCP server with exactly the given environment (nothing inherited), no console
/// window, inside a Job Object that is killed when the connection is dropped.
pub(crate) async fn spawn_stdio(
    program: &std::path::Path,
    args: &[String],
    env: &[(std::ffi::OsString, std::ffi::OsString)],
    wire_limit: usize,
    token: &CancellationToken,
) -> AppResult<Connection> {
    let mut command = tokio::process::Command::new(std::fs::canonicalize(program).map_err(|_| failed())?);
    command.args(args).env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    command.envs(env.iter().map(|(k, v)| (k, v)));
    let mut command = CommandWrap::from(command);
    command.wrap(KillOnDrop);
    #[cfg(windows)]
    {
        use process_wrap::tokio::{CreationFlags, JobObject};
        use windows::Win32::System::Threading::CREATE_NO_WINDOW;
        command.wrap(CreationFlags(CREATE_NO_WINDOW)).wrap(JobObject);
    }
    let mut process = command.spawn().map_err(|_| failed())?;
    let ends_with_app = crate::platform::job::end_with_app(&*process, "MCP server");
    let (Some(stdout), Some(stdin)) = (process.inner_mut().stdout().take(), process.inner_mut().stdin().take()) else {
        let _ = Box::into_pin(process.kill()).await;
        return Err(failed());
    };
    use rmcp::transport::async_rw::JsonRpcMessageCodec;
    use tokio_util::codec::{FramedRead, FramedWrite};
    let reader = FramedRead::new(stdout, JsonRpcMessageCodec::<ServerJsonRpcMessage>::new_with_max_length(wire_limit))
        .take_while(|r| future::ready(r.is_ok()))
        .map(|r| r.expect("checked message"));
    let writer = FramedWrite::new(stdin, JsonRpcMessageCodec::<ClientJsonRpcMessage>::new_with_max_length(wire_limit));
    let served = tokio::select! {biased;_=token.cancelled()=>Err(failed()),r=tokio::time::timeout(Duration::from_secs(20),().serve((writer,reader)))=>r.map_err(|_|failed()).and_then(|r|r.map_err(|_|failed()))};
    match served {
        Ok(service) => Ok(Connection { service, child: Some(process), _ends_with_app: ends_with_app }),
        Err(e) => {
            let _ = Box::into_pin(process.kill()).await;
            let _ = process.wait().await;
            Err(e)
        }
    }
}

pub(super) async fn connect(c: &Connector, key: Option<&str>, token: &CancellationToken) -> AppResult<Connection> {
    let result = match &c.transport {
        Transport::Stdio { program, args, secret_env } => {
            let mut env = Vec::new();
            if let Some(root) = std::env::var_os("SystemRoot") {
                env.push(("SystemRoot".into(), root));
            }
            if let Some(name) = secret_env {
                let k = key.ok_or_else(|| AppError::NotConfigured("Save this connector's credential first.".into()))?;
                env.push((name.into(), k.into()));
            }
            return spawn_stdio(std::path::Path::new(program), args, &env, WIRE_LIMIT, token).await;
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
                StreamableHttpClientTransportConfig::with_uri(endpoint.clone())
                    .max_sse_event_size(WIRE_LIMIT)
                    .max_json_response_size(WIRE_LIMIT)
                    .max_error_response_size(WIRE_LIMIT),
            );
            tokio::select! {biased;_=token.cancelled()=>Err(failed()),r=tokio::time::timeout(Duration::from_secs(20),().serve(transport))=>r.map_err(|_|failed()).and_then(|r|r.map_err(|_|failed()))}
        }
    };
    result.map(|service| Connection { service, child: None, _ends_with_app: None })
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
fn stream(response: reqwest::Response, limit: usize) -> BoxStream<'static, Result<Sse, SseError>> {
    let mut count = 0usize;
    let bytes = response.bytes_stream().map(move |chunk| {
        let chunk = chunk.map_err(|_| bad())?;
        count = count.saturating_add(chunk.len());
        if count > limit {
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
impl BoundedHttp {
    async fn post_bounded(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session: Option<Arc<str>>,
        headers: HashMap<reqwest::header::HeaderName, reqwest::header::HeaderValue>,
        sse_limit: usize,
        json_limit: usize,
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
            return Ok(StreamableHttpPostResponse::Sse(stream(response, sse_limit), session));
        }
        if !content.starts_with("application/json") {
            return Err(WireError::Client(bad()));
        }
        let mut body = vec![];
        while let Some(chunk) = response.chunk().await.map_err(|_| WireError::Client(bad()))? {
            if body.len() + chunk.len() > json_limit {
                return Err(WireError::Client(bad()));
            }
            body.extend_from_slice(&chunk)
        }
        let message = serde_json::from_slice(&body).map_err(|_| WireError::Client(bad()))?;
        Ok(StreamableHttpPostResponse::Json(message, session))
    }
    async fn get_bounded(
        &self,
        uri: Arc<str>,
        session: Option<Arc<str>>,
        last: Option<String>,
        headers: HashMap<reqwest::header::HeaderName, reqwest::header::HeaderValue>,
        sse_limit: usize,
    ) -> Result<BoxStream<'static, Result<Sse, SseError>>, WireError> {
        let mut r = self.request(reqwest::Method::GET, &uri, session.as_deref(), headers);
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
        Ok(stream(response, sse_limit))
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
        self.post_bounded(uri, message, session, headers, WIRE_LIMIT, WIRE_LIMIT).await
    }
    async fn post_message_with_max_sse_event_size(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session: Option<Arc<str>>,
        _auth: Option<String>,
        headers: HashMap<reqwest::header::HeaderName, reqwest::header::HeaderValue>,
        max_sse_event_size: usize,
    ) -> Result<StreamableHttpPostResponse, WireError> {
        self.post_bounded(uri, message, session, headers, max_sse_event_size.min(WIRE_LIMIT), WIRE_LIMIT).await
    }
    async fn post_message_with_response_limits(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session: Option<Arc<str>>,
        _auth: Option<String>,
        headers: HashMap<reqwest::header::HeaderName, reqwest::header::HeaderValue>,
        limits: StreamableHttpResponseLimits,
    ) -> Result<StreamableHttpPostResponse, WireError> {
        self.post_bounded(
            uri,
            message,
            session,
            headers,
            limits.max_sse_event_size.min(WIRE_LIMIT),
            limits.max_json_response_size.min(WIRE_LIMIT),
        )
        .await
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
        session: Option<Arc<str>>,
        last: Option<String>,
        _auth: Option<String>,
        headers: HashMap<reqwest::header::HeaderName, reqwest::header::HeaderValue>,
    ) -> Result<BoxStream<'static, Result<Sse, SseError>>, WireError> {
        self.get_bounded(uri, session, last, headers, WIRE_LIMIT).await
    }
    async fn get_stream_with_max_sse_event_size(
        &self,
        uri: Arc<str>,
        session: Option<Arc<str>>,
        last: Option<String>,
        _auth: Option<String>,
        headers: HashMap<reqwest::header::HeaderName, reqwest::header::HeaderValue>,
        max_sse_event_size: usize,
    ) -> Result<BoxStream<'static, Result<Sse, SseError>>, WireError> {
        self.get_bounded(uri, session, last, headers, max_sse_event_size.min(WIRE_LIMIT)).await
    }
}
