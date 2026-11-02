//! Application error types.
//!
//! `AppError` is the internal error used across the Rust core. Everything that crosses the IPC
//! boundary is converted into `CommandError`, whose message has been run through the secret
//! redactor so API keys echoed back by providers never reach the frontend or the logs.

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::security::redact::redact;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Database,
    NotFound,
    InvalidInput,
    Security,
    Auth,
    RateLimited,
    Network,
    Timeout,
    Provider,
    Cancelled,
    NotConfigured,
    Io,
    Internal,
}

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("database error: {0}")]
    Database(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    InvalidInput(String),
    #[error("{0}")]
    Security(String),
    #[error("{0}")]
    NotConfigured(String),
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Internal(String),
    #[error(transparent)]
    Provider(#[from] crate::agent::providers::ProviderError),
}

impl AppError {
    pub fn code(&self) -> ErrorCode {
        use crate::agent::providers::ProviderErrorKind as K;
        match self {
            Self::Database(_) => ErrorCode::Database,
            Self::NotFound(_) => ErrorCode::NotFound,
            Self::InvalidInput(_) => ErrorCode::InvalidInput,
            Self::Security(_) => ErrorCode::Security,
            Self::NotConfigured(_) => ErrorCode::NotConfigured,
            Self::Io(_) => ErrorCode::Io,
            Self::Internal(_) => ErrorCode::Internal,
            Self::Provider(e) => match e.kind {
                K::Auth => ErrorCode::Auth,
                K::RateLimited { .. } => ErrorCode::RateLimited,
                K::Network => ErrorCode::Network,
                K::Timeout => ErrorCode::Timeout,
                K::Cancelled => ErrorCode::Cancelled,
                K::NotConfigured => ErrorCode::NotConfigured,
                _ => ErrorCode::Provider,
            },
        }
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Database(e.to_string())
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

impl From<serde_json::Error> for AppError {
    fn from(e: serde_json::Error) -> Self {
        Self::Internal(format!("serialization error: {e}"))
    }
}

pub type AppResult<T> = Result<T, AppError>;

/// The error shape the frontend receives.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CommandError {
    pub code: ErrorCode,
    pub message: String,
}

impl From<AppError> for CommandError {
    fn from(e: AppError) -> Self {
        crate::storage::diagnostics::record(e.code());
        Self { code: e.code(), message: redact(&e.to_string()) }
    }
}

impl CommandError {
    pub fn invalid(message: impl Into<String>) -> Self {
        AppError::InvalidInput(message.into()).into()
    }
}

pub type CmdResult<T> = Result<T, CommandError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_error_redacts_secrets() {
        let err = AppError::Internal("bad key sk-abcdefghijklmnop1234".into());
        let cmd: CommandError = err.into();
        assert!(!cmd.message.contains("sk-abcdefghijklmnop1234"));
        assert_eq!(cmd.code, ErrorCode::Internal);
    }
}
