//! Provider endpoint validation.
//!
//! Provider traffic carries API keys, so base URLs must be https (plain http is accepted only
//! for loopback, which local OpenAI-compatible servers and tests use), must not embed
//! credentials, and must have a host.

use std::net::IpAddr;

use url::Url;

use crate::error::{AppError, AppResult};

pub fn validate_endpoint(raw: &str) -> AppResult<Url> {
    let url = Url::parse(raw.trim()).map_err(|e| AppError::InvalidInput(format!("invalid endpoint URL: {e}")))?;

    if !url.username().is_empty() || url.password().is_some() {
        return Err(AppError::Security("endpoint URL must not contain credentials".into()));
    }
    let host = url.host_str().ok_or_else(|| AppError::InvalidInput("endpoint URL has no host".into()))?;

    match url.scheme() {
        "https" => Ok(url),
        "http" if is_loopback(host) => Ok(url),
        "http" => Err(AppError::Security("endpoint must use https (http is only allowed for localhost)".into())),
        other => Err(AppError::Security(format!("unsupported endpoint scheme '{other}'"))),
    }
}

/// Loopback, private, link-local and unspecified addresses (including IPv4-mapped IPv6 forms).
pub fn private_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified(),
        IpAddr::V6(ip) => {
            if let Some(v4) = ip.to_ipv4_mapped() {
                return private_ip(&IpAddr::V4(v4));
            }
            let first = ip.segments()[0];
            ip.is_loopback() || ip.is_unspecified() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

fn is_loopback(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost") || host.parse::<IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_https_and_loopback_http() {
        assert!(validate_endpoint("https://api.openai.com/v1").is_ok());
        assert!(validate_endpoint("http://localhost:1234/v1").is_ok());
        assert!(validate_endpoint("http://127.0.0.1:8080").is_ok());
        assert!(validate_endpoint("http://[::1]:8080").is_ok());
    }

    #[test]
    fn rejects_unsafe_endpoints() {
        assert!(validate_endpoint("http://api.example.com").is_err());
        assert!(validate_endpoint("https://user:pw@api.example.com").is_err());
        assert!(validate_endpoint("ftp://example.com").is_err());
        assert!(validate_endpoint("not a url").is_err());
        assert!(validate_endpoint("file:///c:/windows").is_err());
    }
}
