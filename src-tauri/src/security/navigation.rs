//! No model-supplied URL may replace the companion or launch an arbitrary protocol.
use crate::error::{AppError, AppResult};

pub fn navigation_allowed(url: &url::Url, development: bool) -> bool {
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let origin = url.origin().ascii_serialization();
    origin == "http://tauri.localhost"
        || (url.scheme() == "tauri" && url.host_str() == Some("localhost") && url.port().is_none())
        || (development && origin == "http://localhost:1420")
}

pub fn external_url(raw: &str) -> AppResult<url::Url> {
    let url = url::Url::parse(raw).map_err(|_| AppError::InvalidInput("Invalid link URL.".into()))?;
    if raw.len() > 8192
        || !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || raw.chars().any(char::is_control)
    {
        return Err(AppError::InvalidInput("Only HTTP(S) links without credentials can be opened.".into()));
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_navigation_allows_only_local_app_and_exact_debug_origin() {
        for local in ["http://tauri.localhost/", "tauri://localhost/index.html"] {
            assert!(navigation_allowed(&url::Url::parse(local).unwrap(), false));
        }
        assert!(navigation_allowed(&url::Url::parse("http://localhost:1420/").unwrap(), true));
        for bad in [
            "https://example.com",
            "http://localhost:1420/",
            "https://tauri.localhost/",
            "http://tauri.localhost.evil/",
            "file:///C:/x",
            "javascript:alert(1)",
        ] {
            assert!(!navigation_allowed(&url::Url::parse(bad).unwrap(), false), "{bad}");
        }
        for bad in ["http://localhost:1421", "http://127.0.0.1:1420", "http://user@localhost:1420"] {
            assert!(!navigation_allowed(&url::Url::parse(bad).unwrap(), true), "{bad}");
        }
    }
    #[test]
    fn browser_command_refuses_protocols_credentials_and_control_characters() {
        for good in ["https://example.com/a?b=c#d", "http://example.com"] {
            assert!(external_url(good).is_ok());
        }
        for bad in [
            "file:///C:/secret",
            "javascript:alert(1)",
            "ms-settings:privacy",
            "https://user:pass@example.com",
            "https://example.com/\nfoo",
            "relative/path",
        ] {
            assert!(external_url(bad).is_err(), "{bad}");
        }
    }
}
