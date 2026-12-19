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
    Join(#[from] tokio::task::JoinError),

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

    #[error("mcp server error: {0}")]
    Mcp(String),

    #[error("unresolved symbol '{symbol}': no upstream source confirmed this symbol")]
    UnresolvedSymbol { symbol: String },

    #[error("could not verify symbol '{symbol}': {reason}")]
    SymbolResolutionUnavailable { symbol: String, reason: String },

    #[error(
        "all upstream data sources failed for {command} with no cached data ({warning_count} source warning(s))"
    )]
    TotalSourceFailure {
        command: &'static str,
        warning_count: usize,
    },

    #[error("broken pipe")]
    BrokenPipe,

    #[error("local database refused writes during sync")]
    SyncStorageFailure,

    #[error("{0}")]
    NotFound(String),
}

impl CvcError {
    pub fn exit_code(&self) -> std::process::ExitCode {
        match self {
            Self::BrokenPipe => std::process::ExitCode::SUCCESS,
            Self::SyncStorageFailure => std::process::ExitCode::from(2),
            Self::TotalSourceFailure { .. } => std::process::ExitCode::from(3),
            _ => std::process::ExitCode::FAILURE,
        }
    }

    pub(crate) fn source(source_name: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Source {
            source_name: source_name.into(),
            message: redact_url_secrets(&message.into()),
        }
    }

    fn cli_message(&self) -> String {
        match self {
            Self::InvalidArg(message) => {
                let message = message
                    .replace("external_id", "contract ID")
                    .replace("sort_by", "sort field");
                format!(
                    "{message}\n\nHow to fix:\n  Check the command arguments with cvc --help and retry."
                )
            }
            Self::Source { source_name, message } => {
                let source = source_label(source_name);
                match classify_source_failure(source_name, message) {
                    SourceFailureKind::Storage => format!(
                        "{source} could not save to the local database.\n\nHow to fix:\n  Check disk permissions and free space, then retry."
                    ),
                    SourceFailureKind::MissingConfig => format!(
                        "{source} is not configured.\n\nHow to fix:\n  Add the provider credentials to ~/.crowd-vs-cash/.env, then retry.\n  Run cvc status to check optional sources."
                    ),
                    SourceFailureKind::RateLimit => format!(
                        "{source} is temporarily rate-limiting requests. Cached data is unchanged.\n\nHow to fix:\n  Wait about a minute, then retry the command."
                    ),
                    SourceFailureKind::RejectedApiKey => format!(
                        "{source} rejected the configured credentials.\n\nHow to fix:\n  Check the provider API key in ~/.crowd-vs-cash/.env, then retry."
                    ),
                    SourceFailureKind::Rejected => format!(
                        "{source} rejected the request. Cached data is unchanged.\n\nHow to fix:\n  Retry later. If the problem continues, check the source's access requirements and run with CVC_LOG=debug for technical details."
                    ),
                    SourceFailureKind::SeekingAlphaNotFound => format!(
                        "The {source} RSS feed was not found. Cached data is unchanged.\n\nHow to fix:\n  Retry later; some symbols do not publish a Seeking Alpha RSS feed."
                    ),
                    SourceFailureKind::NotFoundContract => format!(
                        "{source} could not find the requested item.\n\nHow to fix:\n  Check the contract ID, then retry."
                    ),
                    SourceFailureKind::NotFoundData => format!(
                        "{source} could not find the requested data.\n\nHow to fix:\n  Check the symbol or search terms, then retry."
                    ),
                    SourceFailureKind::ParseFormat => format!(
                        "{source} returned an unexpected response format. Cached data is unchanged.\n\nHow to fix:\n  Retry later or update cvc."
                    ),
                    SourceFailureKind::UnresolvedContract => format!(
                        "{source} could not find or price the requested market.\n\nHow to fix:\n  Check the contract ID, then retry."
                    ),
                    SourceFailureKind::RefreshFailed => format!(
                        "Could not refresh {source}. Available cached data is unchanged.\n\nHow to fix:\n  Check your internet or proxy connection, then retry.\n  Run cvc status to review local data and optional sources."
                    ),
                }
            }
            Self::Db(error) if is_db_corrupt_error(error) => {
                "The local database file appears to be corrupted.\n\nHow to fix:\n  Rename or move ~/.crowd-vs-cash/data.db (or the path set by CVC_DB_PATH);\n  cvc recreates it on the next run, which discards the damaged data.".to_string()
            }
            Self::Db(error) if is_db_locked_error(error) => {
                "The local database is in use.\n\nHow to fix:\n  Close other running cvc commands, then retry.".to_string()
            }
            Self::Db(_) => {
                "Could not access the local database.\n\nHow to fix:\n  Close other cvc commands, check that the data directory is writable, then retry.".to_string()
            }
            Self::LockPoisoned => {
                "An internal database operation was interrupted. No remote data was changed.\n\nHow to fix:\n  Retry the command.".to_string()
            }
            Self::Join(_) => {
                "A background operation was interrupted. No remote data was changed.\n\nHow to fix:\n  Retry the command.".to_string()
            }
            Self::Http(_) => {
                "Could not reach a data provider. Cached data is unchanged.\n\nHow to fix:\n  Check your internet or proxy connection, then retry.".to_string()
            }
            Self::Json(_) => {
                "A provider returned an unexpected response format. Cached data is unchanged.\n\nHow to fix:\n  Retry later or update cvc.".to_string()
            }
            Self::Io(_) => {
                "Could not read or write a local file.\n\nHow to fix:\n  Check the file path and directory permissions, then retry.".to_string()
            }
            Self::Mcp(_) => {
                "The MCP server encountered an error.\n\nHow to fix:\n  Retry the command. If the problem continues, run with CVC_LOG=debug for technical details.".to_string()
            }
            Self::UnresolvedSymbol { symbol } => format!(
                "No upstream source confirmed symbol '{symbol}'.\n\nHow to fix:\n  Check the ticker spelling (e.g., BRK.B instead of BRKB).\n  For non-SEC instruments, pass --wiki-slug <SLUG> with cvc watch add."
            ),
            Self::SymbolResolutionUnavailable { symbol, .. } => format!(
                "Could not verify symbol '{symbol}' because upstream symbol lookup is unreachable. Nothing was added to the watchlist.\n\nHow to fix:\n  Check your internet or proxy connection, then retry.\n  If the symbol is already on your watchlist, cvc analyze will use cached data."
            ),
            Self::TotalSourceFailure {
                command,
                warning_count,
            } => format!(
                "All upstream data sources failed for cvc {command} and no cached baseline exists ({warning_count} source warning(s)).\n\nHow to fix:\n  Check your internet or proxy connection, then retry.\n  Run cvc status to inspect local data and source configuration."
            ),
            Self::BrokenPipe | Self::SyncStorageFailure => String::new(),
            Self::NotFound(message) => format!(
                "{message}\n\nHow to fix:\n  Run cvc watch list or cvc analyze <SYMBOL> to check tracked entries."
            ),
        }
    }
}

/// Renders actionable CLI text without changing the machine-facing `Display` messages used by MCP.
#[must_use]
pub fn render_cli_error(error: &CvcError) -> String {
    error.cli_message()
}

fn is_db_corrupt_error(error: &rusqlite::Error) -> bool {
    if let rusqlite::Error::SqliteFailure(ffi, _) = error
        && matches!(
            ffi.code,
            rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase
        )
    {
        return true;
    }
    let lower = error.to_string().to_ascii_lowercase();
    lower.contains("not a database") || lower.contains("malformed") || lower.contains("corrupt")
}

fn is_db_locked_error(error: &rusqlite::Error) -> bool {
    if let rusqlite::Error::SqliteFailure(ffi, _) = error
        && matches!(
            ffi.code,
            rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
        )
    {
        return true;
    }
    error.to_string().to_ascii_lowercase().contains("locked")
}

/// Short, actionable wording for non-fatal source warnings in human output.
#[must_use]
pub fn format_source_warning(source: &str, message: &str) -> String {
    let label = source_label(source);
    let message = sanitize_error_message(message);
    let suffix = match classify_source_failure(source, &message) {
        SourceFailureKind::MissingConfig => {
            "Not configured. Add the provider credentials to ~/.crowd-vs-cash/.env."
        }
        SourceFailureKind::RateLimit => {
            "Rate limit reached. Wait about a minute and retry; cached data is unchanged."
        }
        SourceFailureKind::RejectedApiKey => {
            "Credentials rejected. Check the provider API key, then retry."
        }
        SourceFailureKind::Rejected => {
            "Request rejected. Retry later; cached data is unchanged. Check the source's access requirements if the problem continues."
        }
        SourceFailureKind::SeekingAlphaNotFound => {
            "RSS feed not found. Retry later; cached data is unchanged."
        }
        SourceFailureKind::NotFoundContract => "Item not found. Check the contract ID, then retry.",
        SourceFailureKind::NotFoundData => {
            "Data not found. Check the symbol or search terms, then retry."
        }
        SourceFailureKind::ParseFormat => {
            "Unexpected response format. Retry later or update cvc; cached data is unchanged."
        }
        SourceFailureKind::Storage => {
            "Could not save to the local database. Check disk permissions and free space, then retry."
        }
        SourceFailureKind::UnresolvedContract => {
            "Could not find or price the requested market. Check the contract ID, then retry."
        }
        SourceFailureKind::RefreshFailed => {
            "Refresh failed. Check the connection and retry; cached data is unchanged."
        }
    };
    format!("{label}: {suffix}")
}

#[derive(Clone, Copy)]
enum SourceFailureKind {
    Storage,
    MissingConfig,
    RateLimit,
    RejectedApiKey,
    Rejected,
    SeekingAlphaNotFound,
    NotFoundContract,
    NotFoundData,
    ParseFormat,
    UnresolvedContract,
    RefreshFailed,
}

fn classify_source_failure(source: &str, message: &str) -> SourceFailureKind {
    let status = source_http_status(message);
    let lower = message.to_ascii_lowercase();
    if is_missing_configuration(source, message) {
        SourceFailureKind::MissingConfig
    } else if is_storage_error(message) {
        SourceFailureKind::Storage
    } else if status == Some(429) || lower.starts_with("rate limit") {
        SourceFailureKind::RateLimit
    } else if matches!(status, Some(401 | 403)) && source_uses_api_key(source) {
        SourceFailureKind::RejectedApiKey
    } else if matches!(status, Some(401 | 403)) {
        SourceFailureKind::Rejected
    } else if status == Some(404) && starts_with_ci(source, "seeking_alpha") {
        SourceFailureKind::SeekingAlphaNotFound
    } else if status == Some(404) && source_uses_contract_id(source) {
        SourceFailureKind::NotFoundContract
    } else if status == Some(404) {
        SourceFailureKind::NotFoundData
    } else if status.is_none()
        && (lower.starts_with("failed parsing")
            || lower.starts_with("response json")
            || lower.starts_with("response xml"))
    {
        SourceFailureKind::ParseFormat
    } else if is_unresolved_contract(source, status, &lower) {
        SourceFailureKind::UnresolvedContract
    } else {
        SourceFailureKind::RefreshFailed
    }
}

/// True when a source-error message indicates the local database/file could not be written.
#[must_use]
pub fn is_storage_error(message: &str) -> bool {
    let trimmed = message.trim_start();
    if source_http_status(trimmed).is_some() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("database error:")
        || lower.contains(": database error:")
        || ((lower.starts_with("io error:") || lower.contains(": io error:"))
            && (lower.contains("disk")
                || lower.contains("space")
                || lower.contains("read-only")
                || lower.contains("readonly")
                || lower.contains("permission")))
}

pub(crate) fn source_http_status(message: &str) -> Option<u16> {
    message
        .strip_prefix("HTTP ")?
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

fn is_missing_configuration(source: &str, message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    source_uses_api_key(source)
        && (lower.starts_with("finnhub_api_key not configured")
            || lower.starts_with("fred_api_key not configured"))
}

pub(crate) fn is_unresolved_contract_message(lower_message: &str) -> bool {
    lower_message.starts_with("unable to resolve price")
        || lower_message.starts_with("unable to resolve contract")
        || lower_message.starts_with("no market found")
        || lower_message.starts_with("no price fields")
        || (lower_message.starts_with("market ") && lower_message.ends_with(" missing in payload"))
}

fn is_unresolved_contract(source: &str, status: Option<u16>, lower_message: &str) -> bool {
    status.is_none()
        && (source_uses_contract_id(source) || source.eq_ignore_ascii_case("prediction_markets"))
        && is_unresolved_contract_message(lower_message)
}

fn starts_with_ci(s: &str, prefix: &str) -> bool {
    s.get(..prefix.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
}

fn source_uses_contract_id(source: &str) -> bool {
    starts_with_ci(source, "polymarket") || starts_with_ci(source, "kalshi")
}

fn source_uses_api_key(source: &str) -> bool {
    starts_with_ci(source, "finnhub") || starts_with_ci(source, "fred")
}

const SOURCE_LABELS: &[(&str, &str)] = &[
    ("finnhub", "Finnhub"),
    ("fred", "FRED"),
    ("wikipedia", "Wikipedia"),
    ("cftc", "CFTC"),
    ("finra", "FINRA"),
    ("polymarket", "Polymarket"),
    ("kalshi", "Kalshi"),
    ("apewisdom", "ApeWisdom"),
    ("yahoo", "Yahoo Finance"),
    ("news_velocity", "News velocity"),
    ("retail_chatter", "Retail chatter"),
    ("rss_local", "Local RSS"),
    ("treasury", "US Treasury"),
    ("prediction_markets", "Prediction markets"),
    ("google_news", "Google News"),
    ("seeking_alpha", "Seeking Alpha"),
    ("sec", "SEC EDGAR"),
    ("edgar", "SEC EDGAR"),
];

fn source_label(source: &str) -> &str {
    SOURCE_LABELS
        .iter()
        .find_map(|&(prefix, label)| starts_with_ci(source, prefix).then_some(label))
        .unwrap_or(source)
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

fn redact_url_secrets(raw: &str) -> String {
    let mut out = raw.to_string();
    for key in ["api_key=", "token=", "apikey="] {
        let mut search_from = 0;
        while let Some(rel) = out[search_from..].find(key) {
            let val_start = search_from + rel + key.len();
            let val_end = out[val_start..]
                .find(['&', ' ', ')', '"', '\'', '<', '>', '\n', '\r'])
                .map_or(out.len(), |offset| val_start + offset);
            out.replace_range(val_start..val_end, "[REDACTED]");
            search_from = val_start + "[REDACTED]".len();
        }
    }
    out
}

fn sanitize_error_message(raw: &str) -> String {
    let mut s = redact_url_secrets(raw.trim());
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
    crate::cli_format::truncate_words(&s, 160)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cli_message(error: CvcError) -> String {
        render_cli_error(&error)
    }

    #[test]
    fn source_errors_have_recovery_without_changing_display_contract() {
        let error = CvcError::source(
            "finnhub_quote",
            "HTTP 429 for url (https://secret.example/query?key=secret)",
        );
        assert_eq!(
            error.to_string(),
            "source error (finnhub_quote): HTTP 429 for url (https://secret.example/query?key=secret)"
        );
        let output = cli_message(error);
        assert!(output.contains("Finnhub is temporarily rate-limiting requests"));
        assert!(output.contains("Wait about a minute"));
        assert!(!output.contains("secret.example"));
    }

    #[test]
    fn invalid_arguments_and_source_warnings_use_plain_language() {
        let output = cli_message(CvcError::InvalidArg(
            "external_id must contain ASCII characters".to_string(),
        ));
        assert!(output.contains("contract ID"));
        assert!(!output.contains("external_id"));

        let warning = format_source_warning(
            "finnhub_quote",
            "HTTP 500 for url (https://secret.example/query?key=secret)",
        );
        assert_eq!(
            warning,
            "Finnhub: Refresh failed. Check the connection and retry; cached data is unchanged."
        );
        assert!(!warning.contains("secret.example"));
    }

    #[test]
    fn credential_advice_is_limited_to_api_key_sources() {
        let finnhub = cli_message(CvcError::source("finnhub_quote", "HTTP 401"));
        assert!(finnhub.contains("API key"));

        let sec = cli_message(CvcError::source("sec", "HTTP 403"));
        assert!(sec.contains("SEC EDGAR rejected the request"));
        assert!(!sec.contains("API key"));
        assert!(!sec.contains("credentials"));

        let warning = format_source_warning("wikipedia", "HTTP 403");
        assert_eq!(
            warning,
            "Wikipedia: Request rejected. Retry later; cached data is unchanged. Check the source's access requirements if the problem continues."
        );
        assert!(!warning.contains("API key"));
    }

    #[test]
    fn provider_response_text_does_not_change_error_category() {
        let warning = format_source_warning("sec", "HTTP 404: not configured");
        assert!(warning.starts_with("SEC EDGAR: Data not found."));
        assert!(!warning.contains("credentials"));

        let error = cli_message(CvcError::source("sec", "HTTP 404: not configured"));
        assert!(error.contains("could not find the requested data"));
        assert!(!error.contains("credentials"));

        let warning = format_source_warning("wikipedia", "HTTP 500: rate limit exceeded");
        assert!(warning.starts_with("Wikipedia: Refresh failed."));
        assert!(!warning.contains("Rate limit reached"));

        let warning = format_source_warning("sec", "HTTP 500: database error");
        assert!(warning.starts_with("SEC EDGAR: Refresh failed."));
        assert!(!warning.contains("local database"));
        assert!(!is_storage_error("HTTP 500: database error"));
        assert!(!is_storage_error(
            "HTTP 500: upstream: database error: down"
        ));
        assert!(is_storage_error(
            "database error: attempt to write a readonly database"
        ));
        assert!(is_storage_error(
            "failed persisting snapshot: database error: attempt to write a readonly database"
        ));
        assert!(is_storage_error(
            "io error: There is not enough space on the disk"
        ));
        assert!(is_storage_error(
            "io error: No space left on device (os error 28)"
        ));
        assert!(is_storage_error(
            "io error: Read-only file system (os error 30)"
        ));
        assert!(is_storage_error(
            "io error: Permission denied (os error 13)"
        ));

        let error = cli_message(CvcError::source(
            "polymarket",
            "HTTP 500: unable to resolve upstream request",
        ));
        assert!(error.contains("Could not refresh Polymarket"));
        assert!(!error.contains("contract ID"));

        let error = cli_message(CvcError::source(
            "polymarket",
            "request failed: unable to resolve host",
        ));
        assert!(!error.contains("contract ID"));
        assert!(
            cli_message(CvcError::source(
                "polymarket",
                "unable to resolve price for garbage-id"
            ))
            .contains("contract ID")
        );
        assert!(
            cli_message(CvcError::source("polymarket", "no market found for 999999"))
                .contains("contract ID")
        );
        assert!(
            cli_message(CvcError::source("kalshi", "no price fields on KX-MISSING"))
                .contains("contract ID")
        );
        assert!(
            cli_message(CvcError::source(
                "kalshi",
                "market KX-MISSING missing in payload"
            ))
            .contains("contract ID")
        );
        assert!(
            cli_message(CvcError::source(
                "prediction_markets",
                "unable to resolve contract 'ABC' on Polymarket and Kalshi"
            ))
            .contains("contract ID")
        );
    }

    #[test]
    fn contract_id_404_advice_is_limited_to_market_venues() {
        let warning = format_source_warning("wikipedia", "HTTP 404");
        assert_eq!(
            warning,
            "Wikipedia: Data not found. Check the symbol or search terms, then retry."
        );
        assert!(!warning.contains("contract ID"));

        let error = cli_message(CvcError::source("edgar", "HTTP 404"));
        assert!(error.contains("Check the symbol or search terms"));
        assert!(!error.contains("contract ID"));

        let warning = format_source_warning("polymarket", "HTTP 404");
        assert_eq!(
            warning,
            "Polymarket: Item not found. Check the contract ID, then retry."
        );
    }

    #[test]
    fn seeking_alpha_404_has_feed_specific_recovery() {
        let warning = format_source_warning("seeking_alpha", "HTTP 404");
        assert_eq!(
            warning,
            "Seeking Alpha: RSS feed not found. Retry later; cached data is unchanged."
        );
        assert!(!warning.contains("contract ID"));

        let error = cli_message(CvcError::source("seeking_alpha", "HTTP 404"));
        assert!(error.contains("RSS feed was not found"));
        assert!(error.contains("Retry later"));
        assert!(!error.contains("CVC_ENABLE_SEEKING_ALPHA"));
        assert!(!error.contains("contract ID"));
    }

    #[test]
    fn corrupt_database_guidance_does_not_require_opening_the_database() {
        let output = cli_message(CvcError::Db(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
            Some("database disk image is malformed".into()),
        )));
        assert!(output.contains("~/.crowd-vs-cash/data.db"));
        assert!(output.contains("CVC_DB_PATH"));
        assert!(!output.contains("--db"));
        assert!(!output.contains("cvc status"));
    }

    #[test]
    fn missing_credentials_name_the_configuration_file() {
        let output = cli_message(CvcError::source(
            "finnhub_quote",
            "FINNHUB_API_KEY not configured",
        ));
        assert!(output.contains("Finnhub is not configured"));
        assert!(output.contains("~/.crowd-vs-cash/.env"));
        assert!(output.contains("cvc status"));

        let fred_missing = format_source_warning(
            "fred",
            "FRED_API_KEY not configured; FRED indicators skipped",
        );
        assert_eq!(
            fred_missing,
            "FRED: Not configured. Add the provider credentials to ~/.crowd-vs-cash/.env."
        );
        let fred_401 = format_source_warning("fred:T10Y2Y", "HTTP 401");
        assert_eq!(
            fred_401,
            "FRED: Credentials rejected. Check the provider API key, then retry."
        );
        let fred_429 = format_source_warning("fred:T10Y2Y", "HTTP 429");
        assert_eq!(
            fred_429,
            "FRED: Rate limit reached. Wait about a minute and retry; cached data is unchanged."
        );
    }

    #[test]
    fn source_error_redacts_query_api_keys() {
        let err = CvcError::source(
            "fred",
            "request failed for url (https://api.stlouisfed.org/fred/series?series_id=CPI&api_key=MY_SECRET_123&file_type=json)",
        );
        let msg = err.to_string();
        assert!(!msg.contains("MY_SECRET_123"));
        assert!(msg.contains("api_key=[REDACTED]"));
    }

    #[test]
    fn unresolved_symbol_message_omits_watchlist_sentence() {
        let rendered = render_cli_error(&CvcError::UnresolvedSymbol {
            symbol: "NVAS2332".into(),
        });
        assert!(
            rendered.starts_with("No upstream source confirmed symbol 'NVAS2332'.\n\n"),
            "unexpected summary line in: {rendered}"
        );
        assert!(
            !rendered.contains("It was not added to the watchlist."),
            "second sentence should be removed: {rendered}"
        );
    }
}
