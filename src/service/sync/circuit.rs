use std::collections::HashMap;
use std::future::Future;
use std::sync::Mutex;
use std::time::Duration as StdDuration;

use chrono::Utc;

use crate::db::repo::{record_source_failure_conn, record_source_success_conn};
use crate::error::{CvcError, Result};
use crate::service::{CvcService, SourceFailureKind};

pub(crate) const DEFAULT_CORE_DEADLINE: StdDuration = StdDuration::from_secs(90);
pub(crate) const DEFAULT_CROWD_DEADLINE: StdDuration = StdDuration::from_secs(25);
const CIRCUIT_OPEN_THRESHOLD: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SourceClass {
    Core,
    NonCoreCrowd,
}

#[derive(Debug, Default)]
pub struct SourceCircuitBreaker {
    consecutive_failures: Mutex<HashMap<String, u32>>,
}

impl SourceCircuitBreaker {
    #[must_use]
    pub(crate) fn is_open(&self, source_name: &str, class: SourceClass) -> bool {
        if class == SourceClass::Core {
            return false;
        }
        let Ok(guard) = self.consecutive_failures.lock() else {
            return false;
        };
        guard.get(source_name).copied().unwrap_or(0) >= CIRCUIT_OPEN_THRESHOLD
    }

    pub fn record_success(&self, source_name: &str) {
        if let Ok(mut guard) = self.consecutive_failures.lock() {
            guard.insert(source_name.to_string(), 0);
        }
    }

    pub fn record_failure(&self, source_name: &str) -> u32 {
        let Ok(mut guard) = self.consecutive_failures.lock() else {
            return 0;
        };
        let entry = guard.entry(source_name.to_string()).or_insert(0);
        *entry = entry.saturating_add(1);
        *entry
    }
}

#[must_use]
pub(crate) fn classify_error(err: &CvcError) -> SourceFailureKind {
    match err {
        CvcError::Json(_) => SourceFailureKind::SchemaOrParseError,
        CvcError::Http(req_err) => {
            if req_err.is_timeout() {
                SourceFailureKind::Timeout
            } else if req_err.is_connect() {
                SourceFailureKind::NetworkError
            } else if let Some(status) = req_err.status() {
                if status.as_u16() == 429 {
                    SourceFailureKind::RateLimited
                } else {
                    SourceFailureKind::UpstreamHttpError
                }
            } else {
                SourceFailureKind::NetworkError
            }
        }
        CvcError::Source { message, .. } => classify_message(message),
        _ => classify_message(&err.to_string()),
    }
}

#[must_use]
pub(crate) fn classify_message(message: &str) -> SourceFailureKind {
    let lower = message.to_ascii_lowercase();
    if lower.contains("circuit open") {
        SourceFailureKind::CircuitOpen
    } else if lower.contains("timed out") || lower.contains("timeout") {
        SourceFailureKind::Timeout
    } else if lower.contains("429")
        || lower.contains("rate limit")
        || lower.contains("rate-limit")
        || lower.contains("too many requests")
    {
        SourceFailureKind::RateLimited
    } else if lower.contains("http 5")
        || lower.contains("http 4")
        || lower.contains("http ")
        || lower.contains("server error")
    {
        SourceFailureKind::UpstreamHttpError
    } else if lower.contains("parse")
        || lower.contains("json")
        || lower.contains("xml")
        || lower.contains("deserialize")
        || lower.contains("unexpected response")
    {
        SourceFailureKind::SchemaOrParseError
    } else if lower.contains("connect")
        || lower.contains("dns")
        || lower.contains("request failed")
        || lower.contains("error sending request")
        || lower.contains("network")
    {
        SourceFailureKind::NetworkError
    } else {
        SourceFailureKind::Other
    }
}

#[cfg(test)]
pub(crate) async fn with_source_deadline<T>(
    deadline: StdDuration,
    source: &'static str,
    symbol: &str,
    fut: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::time::timeout(deadline, fut)
        .await
        .unwrap_or_else(|_| {
            Err(CvcError::source(
                source,
                format!("{symbol}: timed out after {} seconds", deadline.as_secs()),
            ))
        })
}

impl CvcService {
    #[must_use]
    pub(crate) fn source_deadline(&self, class: SourceClass) -> StdDuration {
        match class {
            SourceClass::Core => self
                .config
                .core_timeout_ms
                .map_or(DEFAULT_CORE_DEADLINE, StdDuration::from_millis),
            SourceClass::NonCoreCrowd => self
                .config
                .crowd_timeout_ms
                .map_or(DEFAULT_CROWD_DEADLINE, StdDuration::from_millis),
        }
    }

    pub(crate) async fn record_health_success(&self, scope: &str, source_name: &str) {
        self.circuit_breaker.record_success(source_name);
        let scope_owned = scope.to_string();
        let source_owned = source_name.to_string();
        let now_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        if let Err(e) = self
            .db
            .with_conn(move |conn| {
                record_source_success_conn(conn, &scope_owned, &source_owned, &now_utc)
            })
            .await
        {
            tracing::warn!(source = source_name, scope = scope, error = %e, "failed recording source sync success");
        }
    }

    pub(crate) async fn record_health_failure(
        &self,
        scope: &str,
        source_name: &str,
        kind: SourceFailureKind,
        detail: String,
    ) {
        let _ = self.circuit_breaker.record_failure(source_name);
        let scope_owned = scope.to_string();
        let source_owned = source_name.to_string();
        let now_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        if let Err(e) = self
            .db
            .with_conn(move |conn| {
                record_source_failure_conn(
                    conn,
                    &scope_owned,
                    &source_owned,
                    kind,
                    &detail,
                    &now_utc,
                )
            })
            .await
        {
            tracing::warn!(source = source_name, scope = scope, error = %e, "failed recording source sync failure");
        }
    }

    pub(crate) async fn run_source_task<T, Fut>(
        &self,
        source_name: &str,
        scope: &str,
        class: SourceClass,
        fut: Fut,
    ) -> Result<T>
    where
        Fut: Future<Output = Result<T>>,
    {
        if self.circuit_breaker.is_open(source_name, class) {
            let msg = format!("{scope}: circuit open after repeated failures");
            self.record_health_failure(
                scope,
                source_name,
                SourceFailureKind::CircuitOpen,
                msg.clone(),
            )
            .await;
            return Err(CvcError::source(source_name, msg));
        }

        let deadline = self.source_deadline(class);
        match tokio::time::timeout(deadline, fut).await {
            Ok(Ok(value)) => {
                self.record_health_success(scope, source_name).await;
                Ok(value)
            }
            Ok(Err(err)) => {
                let kind = classify_error(&err);
                self.record_health_failure(scope, source_name, kind, err.to_string())
                    .await;
                Err(err)
            }
            Err(_) => {
                let msg = format!("{scope}: timed out after {} ms", deadline.as_millis());
                self.record_health_failure(
                    scope,
                    source_name,
                    SourceFailureKind::Timeout,
                    msg.clone(),
                )
                .await;
                Err(CvcError::source(source_name, msg))
            }
        }
    }
}
