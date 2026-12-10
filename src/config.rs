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

#[derive(Debug, Clone)]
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

impl AppConfig {
    pub fn load() -> Self {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let data_dir = env::var("CVC_DATA_DIR")
            .map_or_else(|_| home.join(DEFAULT_DATA_DIR_NAME), PathBuf::from);

        // Load trusted ~/.crowd-vs-cash/.env only (do not load untrusted CWD .env)
        let global_env = data_dir.join(".env");
        if global_env.exists()
            && let Err(e) = dotenvy::from_path(&global_env)
        {
            tracing::warn!(path = %global_env.display(), error = %e, "failed loading global .env");
        }

        let db_path = env::var("CVC_DB_PATH")
            .map_or_else(|_| data_dir.join(DEFAULT_DB_FILENAME), PathBuf::from);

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
            max_market_cache_age_hours: non_empty_env_f64("CVC_MAX_CACHE_AGE_HOURS")
                .unwrap_or(DEFAULT_MAX_MARKET_CACHE_AGE_HOURS),
            max_sec_cache_age_hours: non_empty_env_f64("CVC_MAX_SEC_CACHE_AGE_HOURS")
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

    #[must_use]
    pub fn rss_news_sources(&self) -> &'static [&'static str] {
        RSS_NEWS_SOURCES
    }

    #[must_use]
    pub fn all_news_sources(&self) -> &'static [&'static str] {
        ALL_NEWS_SOURCES
    }

    #[must_use]
    pub fn macro_news_sources(&self) -> &'static [&'static str] {
        MACRO_NEWS_SOURCES
    }
}

fn non_empty_env(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn non_empty_env_f64(key: &str) -> Option<f64> {
    non_empty_env(key)
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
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
    use super::{AppConfig, is_real_custom_user_agent};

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
            config.rss_news_sources(),
            &["yahoo", "seeking_alpha", "google_news"]
        );
        assert_eq!(
            config.all_news_sources(),
            &["finnhub", "yahoo", "seeking_alpha", "google_news"]
        );
        assert_eq!(
            config.macro_news_sources(),
            &["seeking_alpha", "google_news"]
        );
        assert!(!config.active_optional_sources().contains(&"seeking_alpha"));
    }
}
