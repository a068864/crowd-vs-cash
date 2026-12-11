use std::env;
use std::path::PathBuf;

const DEFAULT_DATA_DIR_NAME: &str = ".crowd-vs-cash";
pub(crate) const DEFAULT_DB_FILENAME: &str = "data.db";
pub(crate) const MACRO_REGIME_SYMBOL: &str = "__MACRO__";

const DEFAULT_SEC_USER_AGENT: &str = "CrowdVsCash/0.1 (contact@crowd-vs-cash.local)";
const DEFAULT_WIKI_USER_AGENT: &str =
    "CrowdVsCash/0.1 (https://github.com/crowd-vs-cash/crowd-vs-cash; contact@crowd-vs-cash.local)";
const DEFAULT_HTTP_USER_AGENT: &str =
    "CrowdVsCash/0.1 (+https://github.com/crowd-vs-cash/crowd-vs-cash)";

pub(crate) const DEFAULT_HTTP_TIMEOUT_SECS: u64 = 15;
pub(crate) const SEC_HTTP_TIMEOUT_SECS: u64 = 20;
pub(crate) const MAX_FETCH_RETRIES: u32 = 2;
pub(crate) const MAX_RETRY_AFTER_SECS: u64 = 30;

pub(crate) const SEC_RATE_LIMIT_RPS: u32 = 8;
pub(crate) const WIKI_RATE_LIMIT_RPS: u32 = 2;
pub(crate) const WIKI_MAX_CONCURRENT_REQUESTS: usize = 2;
pub(crate) const POLYMARKET_RATE_LIMIT_RPS: u32 = 15;
pub(crate) const KALSHI_RATE_LIMIT_RPS: u32 = 12;
pub(crate) const SOCIAL_RATE_LIMIT_RPS: u32 = 5;
pub(crate) const CFTC_RATE_LIMIT_RPS: u32 = 4;
pub(crate) const FRED_RATE_LIMIT_RPS: u32 = 4;
pub(crate) const FINRA_RATE_LIMIT_RPS: u32 = 6;
// Finnhub free tier allows 60 calls/min; cap conservatively at 25/min.
pub(crate) const FINNHUB_RATE_LIMIT_RPM: u32 = 25;

pub const RSS_NEWS_SOURCES: &[&str] = &["yahoo", "seeking_alpha", "google_news"];
pub const ALL_NEWS_SOURCES: &[&str] = &["finnhub", "yahoo", "seeking_alpha", "google_news"];
pub const MACRO_NEWS_SOURCES: &[&str] = &["seeking_alpha", "google_news"];

pub(crate) const DEFAULT_MAX_MARKET_CACHE_AGE_HOURS: f64 = 24.0;
pub(crate) const DEFAULT_MAX_SEC_CACHE_AGE_HOURS: f64 = 168.0;

#[derive(Clone)]
pub struct AppConfig {
    pub db_path: PathBuf,
    pub sec_user_agent: String,
    pub wiki_user_agent: String,
    pub default_user_agent: String,
    pub has_custom_sec_ua: bool,
    pub has_custom_wiki_ua: bool,
    pub finnhub_api_key: Option<String>,
    pub fred_api_key: Option<String>,
    pub max_market_cache_age_hours: f64,
    pub max_sec_cache_age_hours: f64,
    #[doc(hidden)]
    pub url_rewrites: Vec<(String, String)>,
    #[doc(hidden)]
    pub crowd_timeout_ms: Option<u64>,
    #[doc(hidden)]
    pub core_timeout_ms: Option<u64>,
    #[doc(hidden)]
    pub retry_max_attempts: Option<u32>,
}

impl std::fmt::Debug for AppConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppConfig")
            .field("db_path", &self.db_path)
            .field("sec_user_agent", &self.sec_user_agent)
            .field("wiki_user_agent", &self.wiki_user_agent)
            .field("default_user_agent", &self.default_user_agent)
            .field("has_custom_sec_ua", &self.has_custom_sec_ua)
            .field("has_custom_wiki_ua", &self.has_custom_wiki_ua)
            .field(
                "finnhub_api_key",
                &self.finnhub_api_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "fred_api_key",
                &self.fred_api_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "max_market_cache_age_hours",
                &self.max_market_cache_age_hours,
            )
            .field("max_sec_cache_age_hours", &self.max_sec_cache_age_hours)
            .field("url_rewrites", &self.url_rewrites)
            .field("crowd_timeout_ms", &self.crowd_timeout_ms)
            .field("core_timeout_ms", &self.core_timeout_ms)
            .field("retry_max_attempts", &self.retry_max_attempts)
            .finish()
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            db_path: PathBuf::from(DEFAULT_DB_FILENAME),
            sec_user_agent: DEFAULT_SEC_USER_AGENT.to_string(),
            wiki_user_agent: DEFAULT_WIKI_USER_AGENT.to_string(),
            default_user_agent: DEFAULT_HTTP_USER_AGENT.to_string(),
            has_custom_sec_ua: false,
            has_custom_wiki_ua: false,
            finnhub_api_key: None,
            fred_api_key: None,
            max_market_cache_age_hours: DEFAULT_MAX_MARKET_CACHE_AGE_HOURS,
            max_sec_cache_age_hours: DEFAULT_MAX_SEC_CACHE_AGE_HOURS,
            url_rewrites: Vec::new(),
            crowd_timeout_ms: None,
            core_timeout_ms: None,
            retry_max_attempts: None,
        }
    }
}

/// Normalize path separators cleanly so Windows paths never mix `/` and `\`.
#[must_use]
pub(crate) fn normalize_path(path: PathBuf) -> PathBuf {
    if path.as_os_str().is_empty() {
        return path;
    }
    path.components().collect()
}

impl AppConfig {
    pub fn load() -> Self {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let data_dir = normalize_path(
            non_empty_env("CVC_DATA_DIR")
                .map_or_else(|| home.join(DEFAULT_DATA_DIR_NAME), PathBuf::from),
        );

        // Load trusted ~/.crowd-vs-cash/.env only (do not load untrusted CWD .env)
        let global_env = data_dir.join(".env");
        if global_env.exists()
            && let Err(e) = dotenvy::from_path(&global_env)
        {
            tracing::warn!(path = %global_env.display(), error = %e, "failed loading global .env");
        }

        let db_path = normalize_path(
            non_empty_env("CVC_DB_PATH")
                .map_or_else(|| data_dir.join(DEFAULT_DB_FILENAME), PathBuf::from),
        );

        let sec_env = non_empty_env("SEC_USER_AGENT");
        let wiki_env = non_empty_env("WIKI_USER_AGENT");

        let has_custom_sec_ua = sec_env.as_deref().is_some_and(is_real_custom_user_agent);
        let has_custom_wiki_ua = wiki_env.as_deref().is_some_and(is_real_custom_user_agent);

        let sec_user_agent = sec_env.unwrap_or_else(|| DEFAULT_SEC_USER_AGENT.to_string());
        let wiki_user_agent = wiki_env.unwrap_or_else(|| DEFAULT_WIKI_USER_AGENT.to_string());

        Self {
            db_path,
            sec_user_agent,
            wiki_user_agent,
            default_user_agent: DEFAULT_HTTP_USER_AGENT.to_string(),
            has_custom_sec_ua,
            has_custom_wiki_ua,
            finnhub_api_key: non_empty_env("FINNHUB_API_KEY"),
            fred_api_key: non_empty_env("FRED_API_KEY"),
            max_market_cache_age_hours: non_empty_env_f64(
                "CVC_MAX_CACHE_AGE_HOURS",
                DEFAULT_MAX_MARKET_CACHE_AGE_HOURS,
            )
            .unwrap_or(DEFAULT_MAX_MARKET_CACHE_AGE_HOURS),
            max_sec_cache_age_hours: non_empty_env_f64(
                "CVC_MAX_SEC_CACHE_AGE_HOURS",
                DEFAULT_MAX_SEC_CACHE_AGE_HOURS,
            )
            .unwrap_or(DEFAULT_MAX_SEC_CACHE_AGE_HOURS),
            url_rewrites: Vec::new(),
            crowd_timeout_ms: None,
            core_timeout_ms: None,
            retry_max_attempts: None,
        }
    }

    #[must_use]
    pub fn active_optional_sources(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        if self.finnhub_api_key.is_some() {
            v.push("finnhub");
        }
        if self.fred_api_key.is_some() {
            v.push("fred");
        }
        v
    }
}

fn non_empty_env(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn parse_non_negative_env_f64(
    key: &str,
    raw: Option<&str>,
    default_hours: f64,
) -> (Option<f64>, Option<String>) {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return (None, None);
    };
    match trimmed.parse::<f64>() {
        Ok(v) if v.is_finite() && v >= 0.0 => (Some(v), None),
        _ => (
            None,
            Some(format!(
                "ignoring invalid {key}={trimmed:?} (expected finite number >= 0, using default {default_hours}h)"
            )),
        ),
    }
}

fn non_empty_env_f64(key: &str, default_hours: f64) -> Option<f64> {
    let raw = env::var(key).ok();
    let (value, warning) = parse_non_negative_env_f64(key, raw.as_deref(), default_hours);
    if let Some(msg) = warning {
        tracing::warn!(env_var = key, "{msg}");
    }
    value
}

fn is_real_custom_user_agent(ua: &str) -> bool {
    let low = ua.trim().to_lowercase();
    !low.is_empty()
        && !low.contains("your-email@example.com")
        && !low.contains("you@example.com")
        && !low.contains("contact@crowd-vs-cash.local")
        && !low.contains("example.com")
}

#[cfg(test)]
mod tests {
    use super::{AppConfig, is_real_custom_user_agent, parse_non_negative_env_f64};

    #[test]
    fn default_config_is_isolated_from_host_environment() {
        let config = AppConfig::default();
        assert_eq!(config.active_optional_sources(), [] as [&str; 0]);
        assert!(!config.has_custom_sec_ua);
        assert!(!config.has_custom_wiki_ua);
    }

    #[test]
    fn placeholder_user_agents_are_not_custom() {
        for ua in [
            "",
            "   ",
            "CrowdVsCash/0.1 (your-email@example.com)",
            "CrowdVsCash/0.1 (contact@crowd-vs-cash.local)",
            "CrowdVsCash/0.1 (https://example.com/contact)",
        ] {
            assert!(
                !is_real_custom_user_agent(ua),
                "placeholder accepted: {ua:?}"
            );
        }
        assert!(is_real_custom_user_agent(
            "CrowdVsCash/0.1 (research@my-company.io)"
        ));
    }

    #[test]
    fn seeking_alpha_is_always_included_in_default_news_sources() {
        let config = AppConfig::default();
        assert_eq!(
            super::RSS_NEWS_SOURCES,
            &["yahoo", "seeking_alpha", "google_news"]
        );
        assert_eq!(
            super::ALL_NEWS_SOURCES,
            &["finnhub", "yahoo", "seeking_alpha", "google_news"]
        );
        assert_eq!(super::MACRO_NEWS_SOURCES, &["seeking_alpha", "google_news"]);
        assert!(!config.active_optional_sources().contains(&"seeking_alpha"));
    }

    #[test]
    fn cache_age_env_parser_accepts_zero_and_warns_on_invalid_values() {
        assert_eq!(
            parse_non_negative_env_f64("CVC_MAX_CACHE_AGE_HOURS", None, 24.0),
            (None, None)
        );
        assert_eq!(
            parse_non_negative_env_f64("CVC_MAX_CACHE_AGE_HOURS", Some("  "), 24.0),
            (None, None)
        );
        assert_eq!(
            parse_non_negative_env_f64("CVC_MAX_CACHE_AGE_HOURS", Some("0"), 24.0),
            (Some(0.0), None)
        );
        assert_eq!(
            parse_non_negative_env_f64("CVC_MAX_CACHE_AGE_HOURS", Some("12.5"), 24.0),
            (Some(12.5), None)
        );
        for bad in ["abc", "-1", "NaN", "inf"] {
            let (val, warn) =
                parse_non_negative_env_f64("CVC_MAX_CACHE_AGE_HOURS", Some(bad), 24.0);
            assert!(val.is_none(), "bad input {bad:?} accepted");
            let msg = warn.expect("expected warning");
            assert!(msg.contains("CVC_MAX_CACHE_AGE_HOURS"));
            assert!(msg.contains(bad));
        }
    }

    #[test]
    fn app_config_debug_redacts_api_keys() {
        let cfg = AppConfig {
            finnhub_api_key: Some("secret-finnhub-999".to_string()),
            fred_api_key: Some("secret-fred-888".to_string()),
            ..AppConfig::default()
        };
        let dbg = format!("{cfg:?}");
        assert!(!dbg.contains("secret-finnhub-999"), "{dbg}");
        assert!(!dbg.contains("secret-fred-888"), "{dbg}");
        assert!(dbg.contains("[REDACTED]"), "{dbg}");
    }
}
