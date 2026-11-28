use serde::{Deserialize, Serialize};
use specta::Type;
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OAuthConfig {
    pub issuer: String,
    pub client_id: String,
    pub scope: String,
}
impl OAuthConfig {
    pub fn validate(&self) -> crate::error::AppResult<()> {
        let u = crate::security::endpoint::validate_endpoint(&self.issuer)?;
        if u.query().is_some()
            || u.fragment().is_some()
            || self.client_id.is_empty()
            || self.client_id.len() > 200
            || self.scope.len() > 1000
        {
            return Err(crate::error::AppError::InvalidInput("Invalid OAuth issuer, client ID or scopes.".into()));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidCallback;
pub fn callback_code(query: &str, state: &str, issuer: &str) -> Result<String, InvalidCallback> {
    let mut fields = std::collections::HashMap::new();
    for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
        if fields.insert(k.into_owned(), v.into_owned()).is_some() {
            return Err(InvalidCallback);
        }
    }
    if fields.get("state").map(String::as_str) != Some(state)
        || fields.get("iss").map(String::as_str) != Some(issuer)
        || fields.contains_key("error")
    {
        return Err(InvalidCallback);
    }
    fields.remove("code").filter(|s| !s.is_empty() && s.len() <= 8192).ok_or(InvalidCallback)
}
use crate::error::{AppError, AppResult};
use base64::Engine;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
fn failure() -> AppError {
    AppError::Security("OAuth authorization failed or was cancelled. Check the issuer, client registration and connector setup, then reconnect.".into())
}
fn metadata_url(base: &url::Url, kind: &str) -> url::Url {
    let mut u = base.clone();
    u.set_path(&format!("/.well-known/{kind}{}", base.path().trim_end_matches('/')));
    u
}
fn endpoint(raw: &str, issuer: &url::Url) -> AppResult<url::Url> {
    let u = crate::security::endpoint::validate_endpoint(raw)?;
    if u.origin() != issuer.origin() || u.query().is_some() || u.fragment().is_some() {
        return Err(failure());
    }
    Ok(u)
}
async fn bounded_json(response: reqwest::Response) -> AppResult<Value> {
    if !response.status().is_success() {
        return Err(failure());
    }
    let mut r = response;
    let mut body = vec![];
    while let Some(b) = r.chunk().await.map_err(|_| failure())? {
        if body.len() + b.len() > 64 * 1024 {
            return Err(failure());
        }
        body.extend_from_slice(&b);
    }
    serde_json::from_slice(&body).map_err(|_| failure())
}
/// The callback listener, code, verifier and tokens never leave this backend task.
pub async fn authorize(
    config: &OAuthConfig,
    resource: &str,
    cancel: &CancellationToken,
    open: impl FnOnce(&str) -> AppResult<()>,
) -> AppResult<String> {
    config.validate()?;
    let issuer = url::Url::parse(&config.issuer).map_err(|_| failure())?;
    let resource_url = crate::security::endpoint::validate_endpoint(resource)?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| failure())?;
    let exchange = async {
        let protected = bounded_json(
            client.get(metadata_url(&resource_url, "oauth-protected-resource")).send().await.map_err(|_| failure())?,
        )
        .await?;
        if protected["resource"].as_str() != Some(resource)
            || !protected["authorization_servers"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(config.issuer.as_str())))
        {
            return Err(failure());
        }
        let metadata = bounded_json(
            client.get(metadata_url(&issuer, "oauth-authorization-server")).send().await.map_err(|_| failure())?,
        )
        .await?;
        if metadata["issuer"].as_str() != Some(config.issuer.as_str())
            || metadata["authorization_response_iss_parameter_supported"] != true
            || !metadata["code_challenge_methods_supported"].as_array().is_some_and(|v| v.iter().any(|v| v == "S256"))
        {
            return Err(failure());
        }
        let auth = endpoint(metadata["authorization_endpoint"].as_str().ok_or_else(failure)?, &issuer)?;
        let token = endpoint(metadata["token_endpoint"].as_str().ok_or_else(failure)?, &issuer)?;
        let listener =
            tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.map_err(|_| failure())?;
        let port = listener.local_addr().map_err(|_| failure())?.port();
        let state = uuid::Uuid::new_v4().to_string();
        let verifier = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let redirect = format!("http://127.0.0.1:{port}/callback");
        let mut url = auth;
        url.query_pairs_mut().extend_pairs([
            ("response_type", "code"),
            ("client_id", &config.client_id),
            ("redirect_uri", &redirect),
            ("scope", &config.scope),
            ("state", &state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("resource", resource),
        ]);
        open(url.as_str())?;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let code = loop {
            let (mut socket, peer) = listener.accept().await.map_err(|_| failure())?;
            if !peer.ip().is_loopback() {
                continue;
            }
            let mut bytes = vec![];
            let read = async {
                loop {
                    let mut block = [0; 1024];
                    let n = socket.read(&mut block).await.map_err(|_| failure())?;
                    if n == 0 {
                        return Err(failure());
                    }
                    bytes.extend_from_slice(&block[..n]);
                    if bytes.len() > 16 * 1024 {
                        return Err(failure());
                    }
                    if bytes.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                Ok(())
            };
            if !matches!(tokio::time::timeout(Duration::from_secs(3), read).await, Ok(Ok(()))) {
                continue;
            }
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            let target =
                text.lines().next().and_then(|l| l.strip_prefix("GET ")).and_then(|l| l.strip_suffix(" HTTP/1.1"));
            let expected_host = format!("127.0.0.1:{port}");
            let host = text
                .lines()
                .filter_map(|l| l.split_once(':'))
                .find(|(k, _)| k.eq_ignore_ascii_case("host"))
                .map(|(_, v)| v.trim());
            let valid = host == Some(expected_host.as_str());
            let result = target
                .filter(|_| valid)
                .and_then(|t| t.strip_prefix("/callback?"))
                .ok_or(InvalidCallback)
                .and_then(|q| callback_code(q, &state, &config.issuer));
            let body = if result.is_ok() {
                "Authorization received. You can close this window."
            } else {
                "Authorization rejected. Return to Helios AI."
            };
            let response=format!("HTTP/1.1 {}\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",if result.is_ok(){"200 OK"}else{"400 Bad Request"},body.len(),body);
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
            if let Ok(code) = result {
                break code;
            }
        };
        // Listener is single-use and is closed before any code is exchanged.
        drop(listener);
        let response = client
            .post(token)
            .form(&[
                ("grant_type", "authorization_code"),
                ("client_id", &config.client_id),
                ("redirect_uri", &redirect),
                ("code", &code),
                ("code_verifier", &verifier),
                ("resource", resource),
            ])
            .send()
            .await
            .map_err(|_| failure())?;
        let result = bounded_json(response).await?;
        if !result["token_type"].as_str().is_some_and(|s| s.eq_ignore_ascii_case("bearer")) {
            return Err(failure());
        }
        result["access_token"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 8192 && !s.contains(['\r', '\n']))
            .map(str::to_string)
            .ok_or_else(failure)
    };
    tokio::select! {biased;_=cancel.cancelled()=>Err(failure()),r=tokio::time::timeout(Duration::from_secs(180),exchange)=>r.map_err(|_|failure())?}
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callback_binds_state_issuer_and_rejects_duplicates() {
        assert!(callback_code(
            "code=owned&state=wrong&iss=https%3A%2F%2Fissuer.example",
            "expected",
            "https://issuer.example"
        )
        .is_err());
        assert!(callback_code(
            "code=owned&state=expected&iss=https%3A%2F%2Fevil.example",
            "expected",
            "https://issuer.example"
        )
        .is_err());
        assert!(callback_code(
            "code=a&code=b&state=expected&iss=https%3A%2F%2Fissuer.example",
            "expected",
            "https://issuer.example"
        )
        .is_err());
        assert_eq!(
            callback_code(
                "code=owned&state=expected&iss=https%3A%2F%2Fissuer.example",
                "expected",
                "https://issuer.example"
            ),
            Ok("owned".into())
        );
    }
    #[tokio::test]
    async fn owned_oauth_loopback_exchanges_bound_pkce_code_and_never_replays() {
        use std::sync::{Arc, Mutex};
        use wiremock::{
            matchers::{method, path},
            Mock, MockServer, ResponseTemplate,
        };
        let server = MockServer::start().await;
        let issuer = server.uri();
        let resource = format!("{issuer}/mcp");
        Mock::given(method("GET"))
            .and(path("/.well-known/oauth-protected-resource/mcp"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"resource":resource,"authorization_servers":[issuer]})),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET")).and(path("/.well-known/oauth-authorization-server")).respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"issuer":issuer,"authorization_endpoint":format!("{issuer}/authorize"),"token_endpoint":format!("{issuer}/token"),"authorization_response_iss_parameter_supported":true,"code_challenge_methods_supported":["S256"]}))).mount(&server).await;
        let challenge = Arc::new(Mutex::new(String::new()));
        let expected = challenge.clone();
        let expected_resource = resource.clone();
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(move |r: &wiremock::Request| {
                assert!(r.headers.get("authorization").is_none());
                let fields: std::collections::HashMap<_, _> =
                    url::form_urlencoded::parse(&r.body).into_owned().collect();
                assert_eq!(fields["code"], "owned-code");
                assert_eq!(fields["resource"], expected_resource);
                assert_eq!(
                    base64::engine::general_purpose::URL_SAFE_NO_PAD
                        .encode(Sha256::digest(fields["code_verifier"].as_bytes())),
                    *expected.lock().unwrap()
                );
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"access_token":"owned-opaque-token","token_type":"Bearer"}))
            })
            .mount(&server)
            .await;
        let (tx, rx) = tokio::sync::oneshot::channel();
        let callback_issuer = issuer.clone();
        let config = OAuthConfig { issuer, client_id: "owned-public-client".into(), scope: "read".into() };
        let token = authorize(&config, &resource, &CancellationToken::new(), move |url| {
            let url = url::Url::parse(url).unwrap();
            let fields: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
            assert_eq!(fields["code_challenge_method"], "S256");
            *challenge.lock().unwrap() = fields["code_challenge"].clone();
            let mut callback = url::Url::parse(&fields["redirect_uri"]).unwrap();
            callback.query_pairs_mut().extend_pairs([
                ("code", "owned-code"),
                ("state", &fields["state"]),
                ("iss", &callback_issuer),
            ]);
            tokio::spawn(async move {
                let client = reqwest::Client::new();
                let body = client.get(callback.clone()).send().await.unwrap().text().await.unwrap();
                assert!(!body.contains("owned-code") && !body.contains("owned-opaque-token"));
                let replay = client.get(callback).send().await;
                let _ = tx.send(replay.is_err());
            });
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(token, "owned-opaque-token");
        assert!(rx.await.unwrap());
        assert!(authorize(
            &config,
            &resource,
            &{
                let t = CancellationToken::new();
                t.cancel();
                t
            },
            |_| panic!("cancelled OAuth must not open browser")
        )
        .await
        .is_err());
    }
}
