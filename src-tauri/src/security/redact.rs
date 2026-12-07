//! Secret redaction for logs and error messages.

use std::sync::LazyLock;

use regex::Regex;

const MASK: &str = "[redacted]";

static PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        // Provider key shapes: sk-..., sk-ant-..., sk-or-v1-..., managed helios-... keys.
        r"sk-[A-Za-z0-9_\-]{8,}",
        r"tvly-[A-Za-z0-9_\-]{8,}",
        r"\bhelios-[A-Za-z0-9]{20,}\b",
        // Authorization headers / bearer tokens.
        r"(?i)bearer\s+[A-Za-z0-9._~+/\-]{8,}=*",
        // x-api-key / api-key style assignments.
        r#"(?i)(x-api-key|api[_-]?key|authorization)["']?\s*[:=]\s*["']?[A-Za-z0-9._~+/\-]{8,}"#,
    ]
    .iter()
    .map(|p| Regex::new(p).expect("redaction pattern is valid"))
    .collect()
});

/// Replace anything that looks like a credential with a mask.
pub fn redact(input: &str) -> String {
    let mut out = input.to_string();
    for re in PATTERNS.iter() {
        out = re.replace_all(&out, MASK).into_owned();
    }
    out
}

/// Redact, additionally masking exact occurrences of known secret values.
pub fn redact_with(input: &str, secrets: &[&str]) -> String {
    let mut out = redact(input);
    for s in secrets.iter().filter(|s| s.len() >= 6) {
        out = out.replace(s, MASK);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_common_key_shapes() {
        assert!(!redact("Tavily tvly-dev-abcdef123456789").contains("abcdef123456789"));
        assert_eq!(redact("key sk-proj-ABCDEFGH12345678 end"), "key [redacted] end");
        assert!(!redact("Authorization: Bearer abcdefghijklmnop").contains("abcdefghijklmnop"));
        assert!(!redact(r#"{"x-api-key": "abcdef123456"}"#).contains("abcdef123456"));
    }

    #[test]
    fn leaves_plain_text_alone() {
        assert_eq!(redact("rate limit exceeded, retry later"), "rate limit exceeded, retry later");
    }

    #[test]
    fn masks_exact_secret_values() {
        assert_eq!(redact_with("token=hunter2hunter2", &["hunter2hunter2"]), "token=[redacted]");
    }
}
