use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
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

    #[error("source error ({source_name}): {message}")]
    Source {
        source_name: String,
        message: String,
    },
}

impl CvcError {
    pub(crate) fn source(source_name: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Source {
            source_name: source_name.into(),
            message: message.into(),
        }
    }
}

pub type Result<T> = std::result::Result<T, CvcError>;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Non-fatal upstream source fetch or parse failure recorded during sync.")]
pub struct SourceErrorRecord {
    #[schemars(
        description = "Upstream source identifier that failed (e.g. 'wikipedia', 'finnhub_quote')."
    )]
    pub source: String,
    #[schemars(description = "Concise human-readable error message stripped of raw query URLs.")]
    pub message: String,
}

impl SourceErrorRecord {
    pub fn new(source: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            message: sanitize_error_message(&message.into()),
        }
    }
}

fn sanitize_error_message(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    // Strip redundant `source error (X): ` wrapper from CvcError::Source Display
    if let Some(rest) = s.strip_prefix("source error (")
        && let Some(idx) = rest.find("): ")
    {
        s = rest[idx + 3..].to_string();
    }
    // Strip verbose ` for url (https://...)` suffix emitted by reqwest
    if let Some(idx) = s.find(" for url (") {
        s.truncate(idx);
    }
    if s.chars().count() > 160 {
        let mut t: String = s.chars().take(159).collect();
        t.push('…');
        t
    } else {
        s
    }
}
