//! Only structured codes enter the diagnostic buffer; arbitrary error text can contain chats.
use crate::error::ErrorCode;
use std::{collections::VecDeque, path::Path, sync::Mutex};
static ERRORS: Mutex<VecDeque<ErrorCode>> = Mutex::new(VecDeque::new());

pub fn record(code: ErrorCode) {
    if let Ok(mut errors) = ERRORS.lock() {
        if errors.len() >= 50 {
            errors.pop_front();
        }
        errors.push_back(code);
    }
}

pub fn report(version: &str, webview: Option<String>, schema: i32, data_dir: &Path) -> serde_json::Value {
    let errors = ERRORS
        .lock()
        .map(|e| {
            e.iter()
                .map(|code| serde_json::json!({"code":code,"message":"Error details removed for privacy"}))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    serde_json::json!({"appVersion":version,"webviewVersion":webview,"schemaVersion":schema,"os":std::env::consts::OS,"architecture":std::env::consts::ARCH,"dataDir":data_dir,"errors":errors})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_only_contains_allowlisted_metadata_and_codes() {
        let source = crate::error::AppError::Internal("private prompt sk-secret123456 file content".into());
        record(source.code());
        let text = report("1.0", None, 2, Path::new("isolated-profile")).to_string();
        assert!(!text.contains("private prompt"));
        assert!(!text.contains("sk-secret"));
        assert!(text.contains("internal"));
        assert!(text.contains("isolated-profile"));
    }
}
