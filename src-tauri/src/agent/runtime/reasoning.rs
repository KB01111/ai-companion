//! Persist provider-labelled summaries only. Raw thinking, signatures and encrypted data stay out.
use serde_json::Value;

pub fn provider_summary(native: Option<&Value>, redacted: bool) -> Option<String> {
    if redacted {
        return None;
    }
    let native = native?;
    let summary = native.get("summary")?.as_array()?;
    let text = summary
        .iter()
        .filter(|p| p.get("type").and_then(Value::as_str) == Some("summary_text"))
        .filter_map(|p| p.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    if text.trim().is_empty() {
        None
    } else {
        Some(text.chars().take(4000).collect())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_provider_exposed_summary_text_is_retained() {
        let item = json!({"type":"reasoning","summary":[{"type":"summary_text","text":"Public summary"}],"content":[{"text":"private thinking"}],"encrypted_content":"opaque"});
        assert_eq!(provider_summary(Some(&item), false).as_deref(), Some("Public summary"));
        assert!(provider_summary(Some(&item), true).is_none());
        assert!(provider_summary(Some(&json!({"text":"raw thinking"})), false).is_none());
        assert!(provider_summary(None, false).is_none());
    }
}
