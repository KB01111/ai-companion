//! Native Google identity for private updates. Tokens never cross IPC.

use crate::{
    error::{AppError, AppResult},
    security::secrets::SecretStore,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use specta::Type;
use std::{collections::HashMap, path::Path, sync::Mutex, time::Duration};
use tokio_util::sync::CancellationToken;
use url::Url;

const ALLOWED_EMAIL: &str = "kevinjbridgelal@gmail.com";
const GOOGLE_TOKEN: &str = "https://oauth2.googleapis.com/token";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServiceConfig {
    gateway_url: String,
    google_client_id: String,
    google_desktop_client_secret: Option<String>,
}
impl ServiceConfig {
    pub fn embedded() -> AppResult<Self> {
        serde_json::from_str(include_str!("../update-service.json"))
            .map_err(|_| AppError::NotConfigured("Private update service configuration is invalid.".into()))
    }
    fn gateway(&self) -> AppResult<Url> {
        let origin = gateway_origin(&self.gateway_url)?;
        if self.google_client_id.len() > 200
            || !self.google_client_id.ends_with(".apps.googleusercontent.com")
            || self.google_client_id.bytes().any(|b| !b.is_ascii_alphanumeric() && b != b'-' && b != b'.')
            || self
                .google_desktop_client_secret
                .as_ref()
                .is_some_and(|s| s.is_empty() || s.len() > 256 || s.contains(['\r', '\n']))
        {
            return Err(setup_required());
        }
        Ok(origin)
    }
    pub fn configured(&self) -> bool {
        self.gateway().is_ok()
    }
}
fn setup_required() -> AppError {
    AppError::NotConfigured("Private updates need a configured Google Desktop client and HTTPS update service.".into())
}
fn auth_failure() -> AppError {
    AppError::Security(
        "Google sign-in failed, expired or was cancelled. Sign in again with the approved account.".into(),
    )
}
fn service_failure() -> AppError {
    AppError::Internal("The private update service is unavailable. Try again later.".into())
}
pub fn gateway_origin(raw: &str) -> AppResult<Url> {
    let u = Url::parse(raw).map_err(|_| setup_required())?;
    if u.scheme() != "https"
        || u.host_str().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.path() != "/"
        || u.query().is_some()
        || u.fragment().is_some()
    {
        return Err(setup_required());
    }
    Ok(u)
}
pub fn validate_download(origin: &Url, download: &Url) -> AppResult<()> {
    let asset = download.path().strip_prefix("/downloads/").unwrap_or("");
    if origin.origin() != download.origin()
        || download.scheme() != "https"
        || !download.username().is_empty()
        || download.password().is_some()
        || download.query().is_some()
        || download.fragment().is_some()
        || asset.is_empty()
        || asset.len() > 20
        || !asset.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(AppError::Security("The update installer URL is outside the private update service.".into()));
    }
    Ok(())
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAuthStatus {
    pub configured: bool,
    pub signed_in: bool,
    pub email: Option<String>,
    pub message: String,
}
// Only refresh credentials and the previously verified identity enter the credential vault.
// ID/access tokens are deliberately neither serializable nor Debug.
#[derive(Serialize, Deserialize)]
struct Credential {
    refresh_token: String,
    email: String,
    sub: String,
}
struct Lifecycle {
    generation: u64,
    cancel: CancellationToken,
}
struct Attempt {
    generation: u64,
    cancel: CancellationToken,
}
pub struct UpdateAuth {
    account: String,
    lifecycle: Mutex<Lifecycle>,
    operation: tokio::sync::Mutex<()>,
}
pub struct AuthLease {
    pub token: String,
    pub gateway: Url,
    pub cancel: CancellationToken,
}
impl UpdateAuth {
    pub fn new(profile: &Path) -> Self {
        let profile = profile.to_string_lossy().replace('\\', "/").to_lowercase();
        Self {
            account: format!("updates:google:{}", hex::encode(Sha256::digest(profile.as_bytes()))),
            lifecycle: Mutex::new(Lifecycle { generation: 0, cancel: CancellationToken::new() }),
            operation: tokio::sync::Mutex::new(()),
        }
    }
    fn begin(&self) -> AppResult<Attempt> {
        let mut state = self.lifecycle.lock().map_err(|_| auth_failure())?;
        state.cancel.cancel();
        state.generation = state.generation.wrapping_add(1);
        state.cancel = CancellationToken::new();
        Ok(Attempt { generation: state.generation, cancel: state.cancel.clone() })
    }
    fn begin_refresh(&self, store: &dyn SecretStore) -> AppResult<(Attempt, Credential)> {
        // Read under the same lifecycle lock used by sign-out. Reading first would let a
        // refresh resurrect credentials when sign-out occurs between the read and begin.
        let mut state = self.lifecycle.lock().map_err(|_| auth_failure())?;
        let record = self
            .read(store)?
            .ok_or_else(|| AppError::Security("Sign in with Google before checking for private updates.".into()))?;
        state.cancel.cancel();
        state.generation = state.generation.wrapping_add(1);
        state.cancel = CancellationToken::new();
        Ok((Attempt { generation: state.generation, cancel: state.cancel.clone() }, record))
    }
    fn commit(&self, store: &dyn SecretStore, attempt: &Attempt, record: &Credential) -> AppResult<()> {
        let state = self.lifecycle.lock().map_err(|_| auth_failure())?;
        if state.generation != attempt.generation || attempt.cancel.is_cancelled() {
            return Err(auth_failure());
        }
        store.set(&self.account, &serde_json::to_string(record).map_err(|_| auth_failure())?)
    }
    fn read(&self, store: &dyn SecretStore) -> AppResult<Option<Credential>> {
        let Some(raw) = store.get(&self.account)? else { return Ok(None) };
        let record: Credential = serde_json::from_str(&raw).map_err(|_| auth_failure())?;
        if record.email != ALLOWED_EMAIL
            || !valid_secret(&record.refresh_token)
            || record.sub.is_empty()
            || record.sub.len() > 256
        {
            return Err(auth_failure());
        }
        Ok(Some(record))
    }
    fn clear_attempt(&self, store: &dyn SecretStore, attempt: &Attempt) -> AppResult<()> {
        let state = self.lifecycle.lock().map_err(|_| auth_failure())?;
        if state.generation == attempt.generation {
            store.delete(&self.account)?;
        }
        Ok(())
    }
    pub fn sign_out(&self, store: &dyn SecretStore) -> AppResult<()> {
        let mut state = self.lifecycle.lock().map_err(|_| auth_failure())?;
        state.cancel.cancel();
        state.generation = state.generation.wrapping_add(1);
        store.delete(&self.account)
    }
    pub fn status(&self, config: &ServiceConfig, store: &dyn SecretStore) -> AppResult<UpdateAuthStatus> {
        let configured = config.configured();
        if !configured {
            return Ok(UpdateAuthStatus {
                configured: false,
                signed_in: false,
                email: None,
                message: setup_required().to_string(),
            });
        }
        let _state = self.lifecycle.lock().map_err(|_| auth_failure())?;
        let record = self.read(store)?;
        let email = record.map(|r| r.email);
        Ok(UpdateAuthStatus {
            configured: true,
            signed_in: email.is_some(),
            message: if email.is_some() {
                "Signed in for private updates."
            } else {
                "Sign in with Google to check for private updates."
            }
            .into(),
            email,
        })
    }
    pub async fn sign_in(&self, config: &ServiceConfig, store: &dyn SecretStore) -> AppResult<UpdateAuthStatus> {
        self.sign_in_with(config, store, GOOGLE_TOKEN, crate::platform::windows::open_browser).await
    }
    async fn sign_in_with(
        &self,
        config: &ServiceConfig,
        store: &dyn SecretStore,
        token_endpoint: &str,
        open: impl FnOnce(&str) -> AppResult<()>,
    ) -> AppResult<UpdateAuthStatus> {
        let gateway = config.gateway()?;
        let _operation = self
            .operation
            .try_lock()
            .map_err(|_| AppError::Security("Google sign-in or credential refresh is already in progress.".into()))?;
        let attempt = self.begin()?;
        self.clear_attempt(store, &attempt)?;
        let flow = async {
            let client = http_client()?;
            let tokens = authorize(config, &client, token_endpoint, &attempt.cancel, open).await?;
            let session = verify_session(&client, &gateway, &tokens.id_token).await?;
            let refresh_token = tokens.refresh_token.filter(|s| valid_secret(s)).ok_or_else(auth_failure)?;
            self.commit(store, &attempt, &Credential { refresh_token, email: session.email, sub: session.sub })?;
            self.status(config, store)
        };
        let result = tokio::select! {biased;_=attempt.cancel.cancelled()=>Err(auth_failure()),r=tokio::time::timeout(Duration::from_secs(180),flow)=>r.unwrap_or_else(|_|Err(auth_failure()))};
        if result.is_err() {
            self.clear_attempt(store, &attempt)?;
        }
        result
    }
    pub async fn lease(&self, config: &ServiceConfig, store: &dyn SecretStore) -> AppResult<AuthLease> {
        self.lease_with(config, store, GOOGLE_TOKEN).await
    }
    async fn lease_with(
        &self,
        config: &ServiceConfig,
        store: &dyn SecretStore,
        token_endpoint: &str,
    ) -> AppResult<AuthLease> {
        let gateway = config.gateway()?;
        let _operation = self.operation.lock().await;
        let (attempt, record) = self.begin_refresh(store)?;
        let refresh = async {
            let client = http_client()?;
            let mut fields = vec![
                ("grant_type", "refresh_token"),
                ("client_id", config.google_client_id.as_str()),
                ("refresh_token", record.refresh_token.as_str()),
            ];
            if let Some(secret) = &config.google_desktop_client_secret {
                fields.push(("client_secret", secret));
            }
            let tokens = token_request(&client, token_endpoint, &fields).await?;
            let session = verify_session(&client, &gateway, &tokens.id_token).await?;
            if session.email != record.email || session.sub != record.sub {
                return Err(auth_failure());
            }
            let next = Credential {
                refresh_token: tokens.refresh_token.filter(|s| valid_secret(s)).unwrap_or(record.refresh_token),
                email: session.email,
                sub: session.sub,
            };
            self.commit(store, &attempt, &next)?;
            Ok(AuthLease { token: tokens.id_token, gateway, cancel: attempt.cancel.clone() })
        };
        let result = tokio::select! {biased;_=attempt.cancel.cancelled()=>Err(auth_failure()),r=refresh=>r};
        // A network/service outage preserves a valid refresh credential; rejected credentials do not.
        if matches!(&result, Err(AppError::Security(_))) {
            self.clear_attempt(store, &attempt)?;
        }
        result
    }
}
fn valid_secret(s: &str) -> bool {
    !s.is_empty() && s.len() <= 16384 && !s.contains(['\r', '\n'])
}
fn http_client() -> AppResult<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|_| service_failure())
}
async fn bounded_json(mut response: reqwest::Response) -> AppResult<serde_json::Value> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| service_failure())? {
        if bytes.len() + chunk.len() > 65536 {
            return Err(service_failure());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| service_failure())
}
struct Tokens {
    id_token: String,
    refresh_token: Option<String>,
}
async fn token_request(client: &reqwest::Client, endpoint: &str, fields: &[(&str, &str)]) -> AppResult<Tokens> {
    let response = client.post(endpoint).form(fields).send().await.map_err(|_| service_failure())?;
    if !response.status().is_success() {
        return Err(if response.status().is_client_error() { auth_failure() } else { service_failure() });
    }
    let body = bounded_json(response).await?;
    let id_token = body["id_token"].as_str().filter(|s| valid_secret(s)).ok_or_else(auth_failure)?.to_owned();
    Ok(Tokens { id_token, refresh_token: body["refresh_token"].as_str().map(str::to_owned) })
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    email: String,
    sub: String,
    expires_at: u64,
}
async fn verify_session(client: &reqwest::Client, gateway: &Url, token: &str) -> AppResult<Session> {
    let response = client
        .get(gateway.join("/session").map_err(|_| setup_required())?)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| service_failure())?;
    if response.status() == reqwest::StatusCode::FORBIDDEN {
        return Err(AppError::Security("This Google account is not allowed to access private updates.".into()));
    }
    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err(auth_failure());
    }
    if !response.status().is_success() {
        return Err(service_failure());
    }
    // The gateway validates Google's signature, issuer, audience, verified email and expiration.
    let session: Session = serde_json::from_value(bounded_json(response).await?).map_err(|_| service_failure())?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| auth_failure())?.as_secs();
    if session.email != ALLOWED_EMAIL
        || session.sub.is_empty()
        || session.sub.len() > 256
        || session.expires_at <= now + 30
    {
        return Err(auth_failure());
    }
    Ok(session)
}
/// Metadata is fetched here so private service errors and the 204 unpublished state remain
/// distinguishable. Tauri still parses targets/versions and verifies the downloaded signature.
pub async fn manifest(lease: &AuthLease) -> AppResult<Option<serde_json::Value>> {
    let response = http_client()?
        .get(lease.gateway.join("/updates/latest.json").map_err(|_| setup_required())?)
        .bearer_auth(&lease.token)
        .send()
        .await
        .map_err(|_| service_failure())?;
    match response.status() {
        reqwest::StatusCode::NO_CONTENT => Ok(None),
        reqwest::StatusCode::UNAUTHORIZED => Err(auth_failure()),
        reqwest::StatusCode::FORBIDDEN => {
            Err(AppError::Security("This Google account is not allowed to access private updates.".into()))
        }
        status if status.is_success() => bounded_json(response).await.map(Some),
        _ => Err(service_failure()),
    }
}
fn validate_nonce(token: &str, expected: &str) -> AppResult<()> {
    let parts: Vec<_> = token.split('.').collect();
    if parts.len() != 3 {
        return Err(auth_failure());
    }
    let bytes = URL_SAFE_NO_PAD.decode(parts[1]).map_err(|_| auth_failure())?;
    let claims: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| auth_failure())?;
    if claims["nonce"].as_str() != Some(expected) {
        return Err(auth_failure());
    }
    Ok(())
}
fn callback_code(request: &str, port: u16, state: &str) -> AppResult<String> {
    let mut lines = request.lines();
    let target = lines
        .next()
        .and_then(|l| l.strip_prefix("GET "))
        .and_then(|l| l.strip_suffix(" HTTP/1.1"))
        .ok_or_else(auth_failure)?;
    let hosts: Vec<_> = lines
        .filter_map(|l| l.split_once(':'))
        .filter(|(k, _)| k.eq_ignore_ascii_case("host"))
        .map(|(_, v)| v.trim())
        .collect();
    if hosts != [format!("127.0.0.1:{port}").as_str()] {
        return Err(auth_failure());
    }
    let query = target.strip_prefix("/callback?").ok_or_else(auth_failure)?;
    let mut fields = HashMap::new();
    for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
        if fields.insert(k.into_owned(), v.into_owned()).is_some() {
            return Err(auth_failure());
        }
    }
    if fields.get("state").map(String::as_str) != Some(state)
        || fields.contains_key("error")
        || fields.get("iss").is_some_and(|iss| iss != "https://accounts.google.com" && iss != "accounts.google.com")
    {
        return Err(auth_failure());
    }
    fields.remove("code").filter(|s| valid_secret(s)).ok_or_else(auth_failure)
}
async fn authorize(
    config: &ServiceConfig,
    client: &reqwest::Client,
    token_endpoint: &str,
    cancel: &CancellationToken,
    open: impl FnOnce(&str) -> AppResult<()>,
) -> AppResult<Tokens> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    if cancel.is_cancelled() {
        return Err(auth_failure());
    }
    let listener =
        tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.map_err(|_| auth_failure())?;
    let port = listener.local_addr().map_err(|_| auth_failure())?.port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let state = uuid::Uuid::new_v4().to_string();
    let nonce = uuid::Uuid::new_v4().to_string();
    let verifier = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut auth = Url::parse("https://accounts.google.com/o/oauth2/v2/auth").map_err(|_| auth_failure())?;
    auth.query_pairs_mut().extend_pairs([
        ("client_id", config.google_client_id.as_str()),
        ("redirect_uri", &redirect),
        ("response_type", "code"),
        ("scope", "openid email"),
        ("state", &state),
        ("nonce", &nonce),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("access_type", "offline"),
        ("prompt", "consent select_account"),
    ]);
    open(auth.as_str())?;
    let code = loop {
        let (mut socket, peer) = listener.accept().await.map_err(|_| auth_failure())?;
        if !peer.ip().is_loopback() {
            continue;
        }
        let read = async {
            let mut bytes = Vec::new();
            loop {
                let mut block = [0; 1024];
                let n = socket.read(&mut block).await.map_err(|_| auth_failure())?;
                if n == 0 || bytes.len() + n > 16384 {
                    return Err(auth_failure());
                }
                bytes.extend_from_slice(&block[..n]);
                if bytes.windows(4).any(|b| b == b"\r\n\r\n") {
                    break;
                }
            }
            String::from_utf8(bytes).map_err(|_| auth_failure())
        };
        let request = match tokio::time::timeout(Duration::from_secs(3), read).await {
            Ok(Ok(r)) => r,
            _ => continue,
        };
        let result = callback_code(&request, port, &state);
        let body = if result.is_ok() {
            "Authorization received. Return to Helios."
        } else {
            "Authorization rejected. Return to Helios."
        };
        let response=format!("HTTP/1.1 {}\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",if result.is_ok(){"200 OK"}else{"400 Bad Request"},body.len(),body);
        let _ = tokio::time::timeout(Duration::from_secs(2), socket.write_all(response.as_bytes())).await;
        if let Ok(code) = result {
            break code;
        }
        // Explicit denial carrying our state ends this authorization immediately.
        if request.contains("error=access_denied") && request.contains(&format!("state={state}")) {
            return Err(auth_failure());
        }
    };
    drop(listener); // A successful callback is single-use before the token exchange begins.
    let mut fields = vec![
        ("grant_type", "authorization_code"),
        ("client_id", config.google_client_id.as_str()),
        ("redirect_uri", &redirect),
        ("code", &code),
        ("code_verifier", &verifier),
    ];
    if let Some(secret) = &config.google_desktop_client_secret {
        fields.push(("client_secret", secret));
    }
    let tokens = token_request(client, token_endpoint, &fields).await?;
    // This local binding check does not replace the gateway's cryptographic verification.
    validate_nonce(&tokens.id_token, &nonce)?;
    Ok(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::secrets::{MemoryStore, SecretStore};
    #[test]
    fn unconfigured_and_signed_out_statuses_are_honest() {
        let auth = UpdateAuth::new(std::path::Path::new("C:/profile"));
        let store = MemoryStore::default();
        let empty = ServiceConfig {
            gateway_url: String::new(),
            google_client_id: String::new(),
            google_desktop_client_secret: None,
        };
        assert!(!auth.status(&empty, &store).unwrap().configured);
        let configured = test_config();
        let status = auth.status(&configured, &store).unwrap();
        assert!(status.configured && !status.signed_in && status.email.is_none());
    }
    fn test_config() -> ServiceConfig {
        ServiceConfig {
            gateway_url: "https://updates.example.com".into(),
            google_client_id: "client.apps.googleusercontent.com".into(),
            google_desktop_client_secret: None,
        }
    }
    #[test]
    fn signout_cancels_pending_work_and_cannot_be_undone_by_a_stale_refresh() {
        let auth = UpdateAuth::new(std::path::Path::new("C:/profile"));
        let store = MemoryStore::default();
        let attempt = auth.begin().unwrap();
        auth.sign_out(&store).unwrap();
        assert!(attempt.cancel.is_cancelled());
        let record = Credential { refresh_token: "refresh".into(), email: ALLOWED_EMAIL.into(), sub: "owner".into() };
        assert!(auth.commit(&store, &attempt, &record).is_err());
        assert!(store.get(&auth.account).unwrap().is_none());
    }
    #[test]
    fn credentials_are_isolated_by_data_profile() {
        let a = UpdateAuth::new(std::path::Path::new("C:/profile-a"));
        let b = UpdateAuth::new(std::path::Path::new("C:/profile-b"));
        assert_ne!(a.account, b.account);
        let store = MemoryStore::default();
        let attempt = a.begin().unwrap();
        a.commit(
            &store,
            &attempt,
            &Credential { refresh_token: "refresh".into(), email: ALLOWED_EMAIL.into(), sub: "owner".into() },
        )
        .unwrap();
        assert!(a.status(&test_config(), &store).unwrap().signed_in);
        assert!(!b.status(&test_config(), &store).unwrap().signed_in);
        assert!(!serde_json::to_string(&a.status(&test_config(), &store).unwrap()).unwrap().contains("refresh"));
    }
    #[test]
    fn refresh_after_signout_cannot_read_a_credential_before_starting_its_generation() {
        let auth = UpdateAuth::new(Path::new("C:/profile"));
        let store = MemoryStore::default();
        let attempt = auth.begin().unwrap();
        auth.commit(
            &store,
            &attempt,
            &Credential { refresh_token: "refresh".into(), email: ALLOWED_EMAIL.into(), sub: "owner".into() },
        )
        .unwrap();
        auth.sign_out(&store).unwrap();
        assert!(auth.begin_refresh(&store).is_err());
    }
    #[tokio::test]
    async fn google_loopback_uses_pkce_nonce_and_a_single_use_callback() {
        use std::sync::Arc;
        use wiremock::{
            matchers::{method, path},
            Mock, MockServer, ResponseTemplate,
        };
        let server = MockServer::start().await;
        let expected = Arc::new(Mutex::new((String::new(), String::new())));
        let captured = expected.clone();
        Mock::given(method("POST")).and(path("/token")).respond_with(move |r:&wiremock::Request| {
            let form:HashMap<_,_>=url::form_urlencoded::parse(&r.body).into_owned().collect();
            let (challenge,nonce)=captured.lock().unwrap().clone();
            assert_eq!(form["grant_type"],"authorization_code");
            assert_eq!(form["code"],"owned-code");
            assert_eq!(URL_SAFE_NO_PAD.encode(Sha256::digest(form["code_verifier"].as_bytes())),challenge);
            assert!(!form.contains_key("resource"));
            ResponseTemplate::new(200).set_body_json(serde_json::json!({"id_token":format!("e30.{}.sig",URL_SAFE_NO_PAD.encode(serde_json::json!({"nonce":nonce}).to_string())),"refresh_token":"owned-refresh"}))
        }).expect(1).mount(&server).await;
        let (tx, rx) = tokio::sync::oneshot::channel();
        let tokens = authorize(
            &test_config(),
            &http_client().unwrap(),
            &format!("{}/token", server.uri()),
            &CancellationToken::new(),
            move |url| {
                let url = Url::parse(url).unwrap();
                assert_eq!(url.origin().ascii_serialization(), "https://accounts.google.com");
                let fields: HashMap<_, _> = url.query_pairs().into_owned().collect();
                assert_eq!(fields["scope"], "openid email");
                assert_eq!(fields["code_challenge_method"], "S256");
                *expected.lock().unwrap() = (fields["code_challenge"].clone(), fields["nonce"].clone());
                let mut callback = Url::parse(&fields["redirect_uri"]).unwrap();
                callback.query_pairs_mut().extend_pairs([("code", "owned-code"), ("state", fields["state"].as_str())]);
                tokio::spawn(async move {
                    let client = http_client().unwrap();
                    let response = client.get(callback.clone()).send().await.unwrap();
                    assert!(response.status().is_success());
                    let body = response.text().await.unwrap();
                    assert!(!body.contains("owned-code") && !body.contains("owned-refresh"));
                    let _ = tx.send(client.get(callback).send().await.is_err());
                });
                Ok(())
            },
        )
        .await
        .unwrap();
        assert_eq!(tokens.refresh_token.as_deref(), Some("owned-refresh"));
        assert!(rx.await.unwrap());
    }
    #[tokio::test]
    async fn cancelled_google_authorization_never_opens_a_browser() {
        let cancel = CancellationToken::new();
        cancel.cancel();
        assert!(authorize(&test_config(), &http_client().unwrap(), GOOGLE_TOKEN, &cancel, |_| panic!(
            "cancelled flow opened browser"
        ))
        .await
        .is_err());
    }
    #[tokio::test]
    async fn service_verifies_identity_and_refuses_redirects_or_other_accounts() {
        use wiremock::{
            matchers::{header, method, path},
            Mock, MockServer, ResponseTemplate,
        };
        let server = MockServer::start().await;
        let other = MockServer::start().await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(200)).expect(0).mount(&other).await;
        let origin = Url::parse(&server.uri()).unwrap();
        let client = http_client().unwrap();
        Mock::given(method("GET"))
            .and(path("/session"))
            .and(header("authorization", "Bearer identity"))
            .respond_with(ResponseTemplate::new(302).insert_header("Location", other.uri()))
            .mount(&server)
            .await;
        assert!(verify_session(&client, &origin, "identity").await.is_err());
        server.reset().await;
        Mock::given(method("GET"))
            .and(path("/session"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"email":"other@gmail.com","sub":"other","expiresAt":u64::MAX})),
            )
            .mount(&server)
            .await;
        assert!(verify_session(&client, &origin, "identity").await.is_err());
        server.reset().await;
        Mock::given(method("GET"))
            .and(path("/session"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"email":ALLOWED_EMAIL,"sub":"owner","expiresAt":u64::MAX})),
            )
            .mount(&server)
            .await;
        assert_eq!(verify_session(&client, &origin, "identity").await.unwrap().email, ALLOWED_EMAIL);
    }
    #[tokio::test]
    async fn update_manifest_distinguishes_unpublished_and_service_errors() {
        use wiremock::{
            matchers::{header, method, path},
            Mock, MockServer, ResponseTemplate,
        };
        let server = MockServer::start().await;
        let lease = AuthLease {
            token: "identity".into(),
            gateway: Url::parse(&server.uri()).unwrap(),
            cancel: CancellationToken::new(),
        };
        Mock::given(method("GET"))
            .and(path("/updates/latest.json"))
            .and(header("authorization", "Bearer identity"))
            .respond_with(ResponseTemplate::new(204))
            .mount(&server)
            .await;
        assert!(manifest(&lease).await.unwrap().is_none());
        server.reset().await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(401)).mount(&server).await;
        assert!(matches!(manifest(&lease).await, Err(AppError::Security(_))));
        server.reset().await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(503)).mount(&server).await;
        assert!(matches!(manifest(&lease).await, Err(AppError::Internal(_))));
    }
    #[tokio::test]
    async fn refresh_rejection_clears_the_vault_but_service_outage_preserves_it() {
        use wiremock::{
            matchers::{method, path},
            Mock, MockServer, ResponseTemplate,
        };
        let server = MockServer::start().await;
        let auth = UpdateAuth::new(Path::new("C:/profile"));
        let store = MemoryStore::default();
        let record =
            Credential { refresh_token: "vault-refresh".into(), email: ALLOWED_EMAIL.into(), sub: "owner".into() };
        let token_endpoint = format!("{}/token", server.uri());
        for (status, preserved) in [(503, true), (400, false)] {
            let attempt = auth.begin().unwrap();
            auth.commit(&store, &attempt, &record).unwrap();
            Mock::given(method("POST"))
                .and(path("/token"))
                .respond_with(move |r: &wiremock::Request| {
                    let fields: HashMap<_, _> = url::form_urlencoded::parse(&r.body).into_owned().collect();
                    assert_eq!(fields["grant_type"], "refresh_token");
                    assert_eq!(fields["refresh_token"], "vault-refresh");
                    assert!(!r.headers.contains_key("authorization"));
                    ResponseTemplate::new(status).set_body_string("secret-provider-body must not reach IPC")
                })
                .expect(1)
                .mount(&server)
                .await;
            let error = match auth.lease_with(&test_config(), &store, &token_endpoint).await {
                Ok(_) => panic!("rejected refresh succeeded"),
                Err(e) => e,
            };
            assert!(!error.to_string().contains("secret-provider-body"));
            assert_eq!(store.get(&auth.account).unwrap().is_some(), preserved);
            server.reset().await;
        }
    }
    #[tokio::test]
    async fn signout_cancels_an_actual_pending_refresh_without_recreating_credentials() {
        use std::sync::Arc;
        use wiremock::{
            matchers::{method, path},
            Mock, MockServer, ResponseTemplate,
        };
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_delay(Duration::from_secs(10))
                    .set_body_json(serde_json::json!({"id_token":"identity","refresh_token":"rotated"})),
            )
            .mount(&server)
            .await;
        let auth = Arc::new(UpdateAuth::new(Path::new("C:/profile")));
        let store = Arc::new(MemoryStore::default());
        auth.commit(
            &*store,
            &auth.begin().unwrap(),
            &Credential { refresh_token: "vault-refresh".into(), email: ALLOWED_EMAIL.into(), sub: "owner".into() },
        )
        .unwrap();
        let pending = {
            let auth = auth.clone();
            let store = store.clone();
            let endpoint = format!("{}/token", server.uri());
            tokio::spawn(async move { auth.lease_with(&test_config(), &*store, &endpoint).await })
        };
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if !server.received_requests().await.unwrap().is_empty() {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        auth.sign_out(&*store).unwrap();
        assert!(tokio::time::timeout(Duration::from_secs(1), pending).await.unwrap().unwrap().is_err());
        assert!(store.get(&auth.account).unwrap().is_none());
    }
    #[tokio::test(start_paused = true)]
    async fn unfinished_browser_signin_expires_and_leaves_no_credentials() {
        use std::sync::Arc;
        let auth = Arc::new(UpdateAuth::new(Path::new("C:/profile")));
        let store = Arc::new(MemoryStore::default());
        let (opened, rx) = tokio::sync::oneshot::channel();
        let pending = {
            let auth = auth.clone();
            let store = store.clone();
            tokio::spawn(async move {
                auth.sign_in_with(&test_config(), &*store, GOOGLE_TOKEN, move |url| {
                    let fields: HashMap<_, _> = Url::parse(url).unwrap().query_pairs().into_owned().collect();
                    let _ = opened.send(fields["redirect_uri"].clone());
                    Ok(())
                })
                .await
            })
        };
        let callback = rx.await.unwrap();
        tokio::time::advance(Duration::from_secs(181)).await;
        assert!(pending.await.unwrap().is_err());
        assert!(store.get(&auth.account).unwrap().is_none());
        assert!(http_client().unwrap().get(callback).send().await.is_err());
    }
    #[test]
    fn gateway_requires_a_clean_https_origin() {
        for bad in [
            "",
            "http://example.com",
            "https://user@example.com",
            "https://example.com/path",
            "https://example.com?x=1",
            "https://example.com/#x",
        ] {
            assert!(gateway_origin(bad).is_err(), "{bad}");
        }
        assert!(gateway_origin("https://updates.example.com").is_ok());
    }
    #[test]
    fn callback_binds_host_path_state_and_rejects_duplicates() {
        assert_eq!(
            callback_code("GET /callback?code=ok&state=bound HTTP/1.1\r\nHost: 127.0.0.1:1234\r\n\r\n", 1234, "bound")
                .unwrap(),
            "ok"
        );
        for request in [
            "GET /callback?code=ok&state=wrong HTTP/1.1\r\nHost: 127.0.0.1:1234\r\n\r\n",
            "GET /callback?code=a&code=b&state=bound HTTP/1.1\r\nHost: 127.0.0.1:1234\r\n\r\n",
            "GET /other?code=a&state=bound HTTP/1.1\r\nHost: 127.0.0.1:1234\r\n\r\n",
            "GET /callback?code=a&state=bound HTTP/1.1\r\nHost: evil.example\r\n\r\n",
        ] {
            assert!(callback_code(request, 1234, "bound").is_err());
        }
    }
    #[test]
    fn nonce_must_match_the_original_request() {
        use base64::Engine;
        let token =
            format!("e30.{}.sig", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(br#"{"nonce":"expected"}"#));
        assert!(validate_nonce(&token, "expected").is_ok());
        assert!(validate_nonce(&token, "other").is_err());
        assert!(validate_nonce("invalid", "expected").is_err());
    }
    #[test]
    fn installer_must_be_a_gateway_numeric_asset() {
        let origin = gateway_origin("https://updates.example.com").unwrap();
        assert!(
            validate_download(&origin, &url::Url::parse("https://updates.example.com/downloads/123").unwrap()).is_ok()
        );
        for bad in [
            "https://evil.example/downloads/123",
            "http://updates.example.com/downloads/123",
            "https://updates.example.com/downloads/123?token=x",
            "https://updates.example.com/other/123",
            "https://user@updates.example.com/downloads/123",
        ] {
            assert!(validate_download(&origin, &url::Url::parse(bad).unwrap()).is_err(), "{bad}");
        }
    }
}
