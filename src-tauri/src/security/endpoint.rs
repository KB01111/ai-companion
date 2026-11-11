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

/// Addresses that are not publicly routable unicast: loopback, RFC 1918, link-local, CGNAT (100.64/10),
/// documentation and benchmarking ranges, multicast, broadcast and reserved space. IPv4-mapped IPv6 forms use
/// the IPv4 rules.
pub fn private_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let o = ip.octets();
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || ip.is_multicast()
                || ip.is_documentation()
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64.0.0/10 shared address space
                || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0.0/24 IETF protocol assignments
                || (o[0] == 198 && (o[1] & 0xfe) == 18) // 198.18.0.0/15 benchmarking
                || o[0] >= 240 // 240.0.0.0/4 reserved
        }
        IpAddr::V6(ip) => {
            if let Some(v4) = ip.to_ipv4_mapped() {
                return private_ip(&IpAddr::V4(v4));
            }
            let s = ip.segments();
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // unique local
                || (s[0] & 0xffc0) == 0xfe80 // link-local
                || (s[0] & 0xffc0) == 0xfec0 // deprecated site-local (fec0::/10)
                || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
                || (s[0] == 0x0064 && s[1] == 0xff9b && private_ip(&IpAddr::V4(embedded_v4(&s))))
            // NAT64
        }
    }
}

fn embedded_v4(s: &[u16; 8]) -> std::net::Ipv4Addr {
    std::net::Ipv4Addr::new((s[6] >> 8) as u8, s[6] as u8, (s[7] >> 8) as u8, s[7] as u8)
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
    fn private_ip_covers_non_global_ranges() {
        for ip in [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.5.5",
            "192.168.1.1",
            "169.254.1.1",
            "0.0.0.0",
            "100.64.1.1",
            "100.127.255.255",
            "192.0.0.5",
            "198.18.0.1",
            "198.19.255.1",
            "192.0.2.1",
            "203.0.113.9",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fc00::1",
            "fe80::1",
            "fec0::1",
            "feff::1",
            "ff02::1",
            "2001:db8::1",
            "::ffff:100.64.1.1",
            "::ffff:10.0.0.1",
            "64:ff9b::a00:1",
        ] {
            assert!(private_ip(&ip.parse().unwrap()), "{ip} must not be treated as public");
        }
        for ip in
            ["8.8.8.8", "1.1.1.1", "100.63.255.255", "100.128.0.1", "198.20.0.1", "93.184.216.34", "2606:4700::1111"]
        {
            assert!(!private_ip(&ip.parse().unwrap()), "{ip} is public");
        }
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
