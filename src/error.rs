use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CvcError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("database lock poisoned")]
    LockPoisoned,

    #[error("blocking task failed: {0}")]
    Join(String),

    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("invalid argument: {0}")]
    InvalidArg(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("source error ({source_name}): {message}")]
    Source {
        source_name: String,
        message: String,
    },
}

pub type Result<T> = std::result::Result<T, CvcError>;

#[derive(Debug, Clone, Serialize)]
pub struct SourceErrorRecord {
    pub source: String,
    pub message: String,
}

impl SourceErrorRecord {
    pub fn new(source: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            message: message.into(),
        }
    }
}
