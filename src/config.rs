use std::env;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub db_path: PathBuf,
    pub data_dir: PathBuf,
    pub sec_user_agent: String,
    pub wiki_user_agent: String,
    pub default_user_agent: String,
    pub has_custom_sec_ua: bool,
    pub has_custom_wiki_ua: bool,
    pub finnhub_api_key: Option<String>,
    pub bsky_identifier: Option<String>,
    pub bsky_app_password: Option<String>,
    pub enable_bluesky: bool,
    pub enable_seeking_alpha: bool,
}

impl AppConfig {
    pub fn load() -> Self {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let data_dir = env::var("CVC_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| home.join(".crowd-vs-cash"));

        // Load ~/.crowd-vs-cash/.env first, then current dir .env without overriding explicit env vars
        let global_env = data_dir.join(".env");
        if global_env.exists() {
            let _ = dotenvy::from_path(&global_env);
        }
        let _ = dotenvy::dotenv();

        let db_path = env::var("CVC_DB_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| data_dir.join("data.db"));

        let sec_env = non_empty_env("SEC_USER_AGENT");
        let wiki_env = non_empty_env("WIKI_USER_AGENT");

        let has_custom_sec_ua = sec_env.is_some();
        let has_custom_wiki_ua = wiki_env.is_some();

        let sec_user_agent =
            sec_env.unwrap_or_else(|| "CrowdVsCash/0.1 (contact@crowd-vs-cash.local)".to_string());
        let wiki_user_agent = wiki_env.unwrap_or_else(|| {
            "CrowdVsCash/0.1 (https://github.com/crowd-vs-cash/crowd-vs-cash; contact@crowd-vs-cash.local)".to_string()
        });

        let bsky_identifier = non_empty_env("BSKY_IDENTIFIER");
        let bsky_app_password = non_empty_env("BSKY_APP_PASSWORD");
        let enable_bluesky = (bsky_identifier.is_some() && bsky_app_password.is_some())
            || bool_env("CVC_ENABLE_BLUESKY");
        let enable_seeking_alpha = bool_env("CVC_ENABLE_SEEKING_ALPHA");

        Self {
            db_path,
            data_dir,
            sec_user_agent,
            wiki_user_agent,
            default_user_agent: "CrowdVsCash/0.1 (+https://github.com/crowd-vs-cash/crowd-vs-cash)"
                .to_string(),
            has_custom_sec_ua,
            has_custom_wiki_ua,
            finnhub_api_key: non_empty_env("FINNHUB_API_KEY"),
            bsky_identifier,
            bsky_app_password,
            enable_bluesky,
            enable_seeking_alpha,
        }
    }

    pub fn active_optional_sources(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        if self.finnhub_api_key.is_some() {
            v.push("finnhub");
        }
        if self.bsky_identifier.is_some() && self.bsky_app_password.is_some() {
            v.push("bluesky_auth");
        } else if self.enable_bluesky {
            v.push("bluesky_public");
        }
        if self.enable_seeking_alpha {
            v.push("seeking_alpha");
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

fn bool_env(key: &str) -> bool {
    env::var(key)
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}
