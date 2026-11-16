//! Public-web research only. Chat endpoint policies deliberately remain separate.
use crate::error::{AppError, AppResult};
use futures_util::{stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    future::Future,
    net::{IpAddr, SocketAddr},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

const MAX_SOURCES: usize = 5;
const TARGET_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub url: String,
    pub title: String,
    pub excerpt: String,
    pub retrieved_at: i64,
}
impl Source {
    pub fn part(self) -> crate::storage::models::MessagePart {
        crate::storage::models::MessagePart::Citation {
            citation: crate::storage::models::Citation {
                id: uuid::Uuid::new_v4().to_string(),
                url: self.url,
                title: self.title,
                excerpt: self.excerpt,
                retrieved_at: Some(self.retrieved_at),
            },
        }
    }
}

pub fn public_url(value: &str) -> AppResult<url::Url> {
    let invalid = || {
        AppError::Security(
            "Research supports public HTTP/HTTPS URLs only; local, private and credential-bearing targets are blocked."
                .into(),
        )
    };
    if value.len() > 2048 {
        return Err(invalid());
    }
    let url = url::Url::parse(value).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "https" | "http")
        || !url.username().is_empty()
        || url.password().is_some()
        || !matches!(url.port_or_known_default(), Some(80 | 443))
    {
        return Err(invalid());
    }
    match url.host().ok_or_else(invalid)? {
        url::Host::Ipv4(ip) if !public_ip(ip.into()) => return Err(invalid()),
        url::Host::Ipv6(ip) if !public_ip(ip.into()) => return Err(invalid()),
        url::Host::Domain(host) => {
            let host = host.trim_end_matches('.').to_ascii_lowercase();
            if !host.contains('.')
                || ["localhost", "local", "internal", "lan", "home", "test", "invalid"]
                    .iter()
                    .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")))
            {
                return Err(invalid());
            }
        }
        _ => {}
    }
    Ok(url)
}
pub fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(a == 0
                || a == 10
                || a == 127
                || a >= 224
                || (a == 100 && (64..=127).contains(&b))
                || (a == 169 && b == 254)
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && (b == 168 || b == 0 || (b == 88 && c == 99)))
                || (a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100)))
                || (a == 203 && b == 0 && c == 113))
        }
        IpAddr::V6(ip) => {
            if let Some(ip) = ip.to_ipv4_mapped() {
                return public_ip(ip.into());
            }
            let s = ip.segments();
            // Only global unicast. Excludes loopback, multicast, link/site local, ULA,
            // NAT64/translation and documentation/protocol-assignment ranges.
            (s[0] & 0xe000) == 0x2000 && !(s[0] == 0x2001 && (s[1] <= 0x01ff || s[1] == 0x0db8)) && s[0] != 0x2002
        }
    }
}

fn client() -> AppResult<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|_| AppError::Internal("Could not start research connection.".into()))
}

/// Resolve and pin every hop to the checked public address. Never carry credentials or load
/// response bodies. This is a purpose-specific preflight; local chat endpoints stay supported.
pub async fn check_target(value: &str) -> AppResult<String> {
    tokio::time::timeout(TARGET_TIMEOUT, check_target_hops(value))
        .await
        .map_err(|_| AppError::InvalidInput("Research source validation timed out. Try another source.".into()))?
}

async fn check_target_hops(value: &str) -> AppResult<String> {
    let mut url = public_url(value)?;
    for _ in 0..=3 {
        // Owned host: a borrowed &str here makes the future's Send bound higher-ranked, which breaks callers.
        let host: String = url
            .host_str()
            .ok_or_else(|| AppError::Security("Missing research host.".into()))?
            .trim_matches(['[', ']'])
            .to_owned();
        let port = url.port_or_known_default().unwrap_or(443);
        let addresses: Vec<SocketAddr> = tokio::net::lookup_host((host.clone(), port))
            .await
            .map_err(|_| AppError::InvalidInput("Could not resolve research source.".into()))?
            .collect();
        check_addresses(&addresses)?;
        let pinned = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(5))
            .resolve_to_addrs(&host, &addresses)
            .build()
            .map_err(|_| AppError::Internal("Could not validate research source.".into()))?;
        let response = pinned.head(url.clone()).send().await.map_err(|_| {
            AppError::InvalidInput("Could not validate research source redirects. Try another source.".into())
        })?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| AppError::Security("Research source returned an invalid redirect.".into()))?;
            url = redirect_url(&url, location)?;
        } else {
            return Ok(url.to_string());
        }
    }
    Err(AppError::Security("Research source exceeded the redirect limit.".into()))
}

fn check_addresses(addresses: &[SocketAddr]) -> AppResult<()> {
    if addresses.is_empty() || addresses.len() > 32 || addresses.iter().any(|a| !public_ip(a.ip())) {
        return Err(AppError::Security("Research source resolves to a private or unavailable address.".into()));
    }
    Ok(())
}
fn redirect_url(current: &url::Url, location: &str) -> AppResult<url::Url> {
    public_url(current.join(location).map_err(|_| AppError::Security("Invalid research redirect.".into()))?.as_str())
}

pub async fn post_json(endpoint: &str, key: &str, body: &Value) -> AppResult<Value> {
    let request =
        serde_json::to_vec(body).map_err(|_| AppError::Internal("Could not encode capability request.".into()))?;
    if request.len() > 48 * 1024 * 1024 {
        return Err(AppError::InvalidInput("Capability request exceeded 48 MiB. Use a smaller attachment.".into()));
    }
    let mut response = client()?
        .post(endpoint)
        .bearer_auth(key)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(request)
        .send()
        .await
        .map_err(|_| {
            AppError::InvalidInput("Capability service request failed. Check your connection and retry.".into())
        })?;
    if !response.status().is_success() {
        return Err(AppError::InvalidInput(format!(
            "Capability service returned HTTP {}. Check its key and account access in Settings > Providers.",
            response.status().as_u16()
        )));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) =
        response.chunk().await.map_err(|_| AppError::InvalidInput("Capability response was interrupted.".into()))?
    {
        if bytes.len() + chunk.len() > 2 * 1024 * 1024 {
            return Err(AppError::InvalidInput("Capability response exceeded 2 MiB.".into()));
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| AppError::InvalidInput("Capability service returned an invalid response.".into()))
}

pub async fn research(key: &str, input: &str, extract: bool, cancel: &CancellationToken) -> AppResult<Vec<Source>> {
    research_at(
        key,
        input,
        extract,
        cancel,
        if extract { "https://api.tavily.com/extract" } else { "https://api.tavily.com/search" },
        true,
    )
    .await
}
async fn research_at(
    key: &str,
    input: &str,
    extract: bool,
    cancel: &CancellationToken,
    endpoint: &str,
    validate_dns: bool,
) -> AppResult<Vec<Source>> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(AppError::InvalidInput("Research cancelled.".into())),
        result = tokio::time::timeout(
            std::time::Duration::from_secs(45),
            research_within_budget(key, input, extract, endpoint, validate_dns),
        ) => {
            result.map_err(|_| AppError::InvalidInput("Research timed out. Retry with fewer sources.".into()))?
        }
    }
}

// Kept as a named async fn (not an inline block in the select arm) so its Send bound is
// checked on a concrete signature instead of a higher-ranked closure.
async fn research_within_budget(
    key: &str,
    input: &str,
    extract: bool,
    endpoint: &str,
    validate_dns: bool,
) -> AppResult<Vec<Source>> {
    let input = input.trim();
    if input.is_empty() || input.len() > 2000 {
        return Err(AppError::InvalidInput("Enter a research query or public URL up to 2000 bytes.".into()));
    }
    let body = if extract {
        json!({"urls":[if validate_dns {check_target(input).await?} else {public_url(input)?.to_string()}],"extract_depth":"basic","include_images":false,"format":"text","timeout":15})
    } else {
        json!({"query":input,"search_depth":"basic","max_results":5,"include_answer":false,"include_images":false,"include_raw_content":false})
    };
    let response = post_json(endpoint, key, &body).await?;
    sources(response, extract, validate_dns).await
}

async fn sources(response: Value, extract: bool, validate_dns: bool) -> AppResult<Vec<Source>> {
    validated_sources(response, extract, |url| async move {
        if validate_dns {
            check_target(&url).await
        } else {
            Ok(url)
        }
    })
    .await
}

async fn validated_sources<F, Fut>(response: Value, extract: bool, validate: F) -> AppResult<Vec<Source>>
where
    // The validator is shared by reference across concurrent candidates, so its future must be Send.
    F: Fn(String) -> Fut + Sync,
    Fut: Future<Output = AppResult<String>> + Send,
{
    let rows = response["results"]
        .as_array()
        .ok_or_else(|| AppError::InvalidInput("Research service returned unexpected results.".into()))?;
    // At most five preflights run concurrently; one slow source cannot exhaust the whole research budget.
    // Owned rows: each candidate future holds its own Value instead of borrowing a closure argument,
    // which made the closure's future higher-ranked and not provably Send for callers.
    let rows: Vec<Value> = rows.iter().take(MAX_SOURCES).cloned().collect();
    let candidates = stream::iter(rows.into_iter().map(|row| {
        let validate = &validate;
        async move {
            let url = row["url"].as_str()?;
            public_url(url).ok()?;
            let excerpt: String =
                row[if extract { "raw_content" } else { "content" }].as_str()?.chars().take(12_000).collect();
            if excerpt.trim().is_empty() {
                return None;
            }
            let url = tokio::time::timeout(TARGET_TIMEOUT, validate(url.to_string())).await.ok()?.ok()?;
            Some(Source {
                title: row["title"].as_str().unwrap_or(&url).chars().take(300).collect(),
                url,
                excerpt,
                retrieved_at: crate::storage::now_ms(),
            })
        }
    }))
    .buffered(MAX_SOURCES);
    let out: Vec<Source> = candidates.filter_map(|source| async move { source }).collect().await;
    if out.is_empty() {
        return Err(AppError::InvalidInput(
            "No readable public sources passed validation. Try a different query or URL.".into(),
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(start_paused = true)]
    async fn slow_source_validation_preserves_other_results_in_service_order() {
        // Replace only the public-network boundary to exercise timeout isolation without live DNS.
        let response = json!({"results":[
            {"url":"https://example.com/slow", "content":"Unavailable"},
            {"url":"https://example.com/first", "content":"First"},
            {"url":"https://example.com/second", "content":"Second"}
        ]});
        let started = tokio::time::Instant::now();
        let result = validated_sources(response, false, |url| async move {
            if url.ends_with("/slow") {
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
            Ok(url)
        })
        .await
        .unwrap();
        assert_eq!(result.iter().map(|s| s.excerpt.as_str()).collect::<Vec<_>>(), ["First", "Second"]);
        assert!(tokio::time::Instant::now() - started <= TARGET_TIMEOUT);
    }

    #[tokio::test(start_paused = true)]
    async fn source_validation_is_concurrent_bounded_and_filters_before_network() {
        let called = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls = called.clone();
        let response = json!({"results":[
            {"url":"http://127.0.0.1/private", "content":"Private"},
            {"url":"https://example.com/empty", "content":""},
            {"url":"https://example.com/first", "content":"x".repeat(12_001), "title":"t".repeat(301)},
            {"url":"https://example.com/second", "content":"Second"},
            {"url":"https://example.com/third", "content":"Third"},
            {"url":"https://example.com/ignored", "content":"Outside limit"}
        ]});
        let started = tokio::time::Instant::now();
        let result = validated_sources(response, false, move |url| {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async move {
                tokio::time::sleep(Duration::from_secs(2)).await;
                Ok(url)
            }
        })
        .await
        .unwrap();
        assert_eq!(called.load(std::sync::atomic::Ordering::SeqCst), 3);
        assert_eq!(result.len(), 3);
        assert_eq!(result[0].excerpt.len(), 12_000);
        assert_eq!(result[0].title.len(), 300);
        assert!(tokio::time::Instant::now() - started < Duration::from_secs(3));
    }

    #[tokio::test(start_paused = true)]
    async fn all_timed_out_or_rejected_sources_fail_without_unvalidated_citations() {
        let response = json!({"results":[
            {"url":"https://example.com/slow", "raw_content":"Not validated"},
            {"url":"https://example.com/rejected", "raw_content":"Rejected"}
        ]});
        let error = validated_sources(response, true, |url| async move {
            if url.ends_with("/slow") {
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
            Err(AppError::Security("Rejected test network boundary".into()))
        })
        .await
        .unwrap_err();
        assert!(error.to_string().contains("No readable public sources"));
    }

    #[test]
    fn source_dns_and_redirect_policy_refuses_mixed_answers_and_private_hops() {
        let public = "93.184.216.34:443".parse::<SocketAddr>().unwrap();
        assert!(check_addresses(&[public]).is_ok());
        for private in ["127.0.0.1:443", "10.0.0.1:443", "[::ffff:192.168.1.1]:443", "[fc00::1]:443"] {
            assert!(check_addresses(&[public, private.parse().unwrap()]).is_err());
        }
        assert!(check_addresses(&[]).is_err());
        assert!(check_addresses(&vec![public; 33]).is_err());
        let base = public_url("https://example.com/source").unwrap();
        for location in [
            "//127.0.0.1/secret",
            "http://[::ffff:10.0.0.1]/secret",
            "https://localhost/private",
            "https://user:pass@example.com/private",
            "file:///secret",
        ] {
            assert!(redirect_url(&base, location).is_err(), "{location}");
        }
        assert_eq!(redirect_url(&base, "/next").unwrap().as_str(), "https://example.com/next");
    }
    #[tokio::test]
    async fn cancellation_stops_an_inflight_actual_http_request() {
        use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_delay(std::time::Duration::from_secs(5))
                    .set_body_json(json!({"results":[]})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let token = CancellationToken::new();
        let trigger = async {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while server.received_requests().await.unwrap().is_empty() {
                assert!(std::time::Instant::now() < deadline);
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            token.cancel();
        };
        let endpoint = format!("{}/search", server.uri());
        let request = research_at("tavily-only", "fixture", false, &token, &endpoint, false);
        let (result, ()) =
            tokio::time::timeout(std::time::Duration::from_secs(3), async { tokio::join!(request, trigger) })
                .await
                .unwrap();
        assert!(result.unwrap_err().to_string().contains("cancelled"));
    }
    #[tokio::test]
    async fn actual_search_extract_http_shapes_bound_results_and_cancellation() {
        use wiremock::{
            matchers::{body_partial_json, header, method, path},
            Mock, MockServer, ResponseTemplate,
        };
        let server = MockServer::start().await;
        for (extract, endpoint, input, body, row) in [
            (
                false,
                "/search",
                "owned fixture query",
                json!({"query":"owned fixture query","max_results":5,"include_images":false}),
                json!({"url":"https://example.com/source","title":"Owned source","content":"Evidence"}),
            ),
            (
                true,
                "/extract",
                "https://example.com/source",
                json!({"urls":["https://example.com/source"],"extract_depth":"basic","include_images":false}),
                json!({"url":"https://example.com/source","raw_content":"Extracted evidence"}),
            ),
        ] {
            Mock::given(method("POST")).and(path(endpoint)).and(header("authorization","Bearer tavily-only"))
                .and(body_partial_json(body)).respond_with(ResponseTemplate::new(200).set_body_json(json!({"results":[row,{"url":"http://[::ffff:127.0.0.1]/secret","title":"bad","content":"bad","raw_content":"bad"}]}))).expect(1).mount(&server).await;
            let sources = research_at(
                "tavily-only",
                input,
                extract,
                &CancellationToken::new(),
                &format!("{}{endpoint}", server.uri()),
                false,
            )
            .await
            .unwrap();
            assert_eq!(sources.len(), 1);
            assert!(sources[0].retrieved_at > 0);
            assert!(sources[0].excerpt.contains("evidence") || sources[0].excerpt == "Evidence");
        }
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        assert!(research_at("tavily-only", "cancelled", false, &cancelled, &format!("{}/never", server.uri()), false)
            .await
            .is_err());
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }
    #[tokio::test]
    async fn actual_http_refuses_redirects_errors_and_oversized_service_bodies() {
        use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        for (endpoint, response) in [
            ("/redirect", ResponseTemplate::new(302).insert_header("location", format!("{}/leak", server.uri()))),
            ("/error", ResponseTemplate::new(401).set_body_string("secret remote body tavily-only")),
            ("/large", ResponseTemplate::new(200).set_body_string("x".repeat(2 * 1024 * 1024 + 1))),
        ] {
            Mock::given(path(endpoint)).respond_with(response).expect(1).mount(&server).await;
            let error = post_json(&format!("{}{endpoint}", server.uri()), "tavily-only", &json!({}))
                .await
                .unwrap_err()
                .to_string();
            assert!(!error.contains("secret remote body") && !error.contains("tavily-only"));
        }
        assert_eq!(server.received_requests().await.unwrap().len(), 3);
        assert!(check_target("http://127.0.0.1/secret").await.is_err());
    }
    #[test]
    fn refuses_nonpublic_urls_and_all_local_address_forms() {
        for value in [
            "file:///secret",
            "http://localhost/a",
            "https://a.local",
            "http://127.1",
            "http://2130706433",
            "http://[::1]",
            "http://[::ffff:127.0.0.1]",
            "https://user:pass@example.com",
            "https://example.com:444",
        ] {
            assert!(public_url(value).is_err(), "{value}");
        }
        for value in [
            "127.0.0.1",
            "10.0.0.1",
            "169.254.169.254",
            "100.64.1.1",
            "192.168.1.1",
            "0.0.0.0",
            "224.0.0.1",
            "::1",
            "::",
            "fc00::1",
            "fe80::1",
            "::ffff:10.0.0.1",
        ] {
            assert!(!public_ip(value.parse().unwrap()), "{value}");
        }
        assert!(public_url("https://example.com/docs").is_ok());
        assert!(public_ip("93.184.216.34".parse().unwrap()));
        assert!(public_ip("2606:4700:4700::1111".parse().unwrap()));
    }
}
