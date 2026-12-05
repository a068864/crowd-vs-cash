use std::env;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub db_path: PathBuf,
    pub sec_user_agent: String,
    pub wiki_user_agent: String,
    pub default_user_agent: String,
    pub has_custom_sec_ua: bool,
    pub has_custom_wiki_ua: bool,
    pub finnhub_api_key: Option<String>,
    pub enable_seeking_alpha: bool,
}

impl AppConfig {
    pub fn load() -> Self {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let data_dir = env::var("CVC_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| home.join(".crowd-vs-cash"));

        // Load trusted ~/.crowd-vs-cash/.env only (do not load untrusted CWD .env)
        let global_env = data_dir.join(".env");
        if global_env.exists() {
            let _ = dotenvy::from_path(&global_env);
        }

        let db_path = env::var("CVC_DB_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| data_dir.join("data.db"));

        let sec_env = non_empty_env("SEC_USER_AGENT");
        let wiki_env = non_empty_env("WIKI_USER_AGENT");

        let has_custom_sec_ua = sec_env.as_deref().is_some_and(is_real_custom_user_agent);
        let has_custom_wiki_ua = wiki_env.as_deref().is_some_and(is_real_custom_user_agent);

        let sec_user_agent =
            sec_env.unwrap_or_else(|| "CrowdVsCash/0.1 (contact@crowd-vs-cash.local)".to_string());
        let wiki_user_agent = wiki_env.unwrap_or_else(|| {
            "CrowdVsCash/0.1 (https://github.com/crowd-vs-cash/crowd-vs-cash; contact@crowd-vs-cash.local)".to_string()
        });

        let enable_seeking_alpha = bool_env("CVC_ENABLE_SEEKING_ALPHA");

        Self {
            db_path,
            sec_user_agent,
            wiki_user_agent,
            default_user_agent: "CrowdVsCash/0.1 (+https://github.com/crowd-vs-cash/crowd-vs-cash)"
                .to_string(),
            has_custom_sec_ua,
            has_custom_wiki_ua,
            finnhub_api_key: non_empty_env("FINNHUB_API_KEY"),
            enable_seeking_alpha,
        }
    }

    pub fn active_optional_sources(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        if self.finnhub_api_key.is_some() {
            v.push("finnhub");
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

pub fn is_real_custom_user_agent(ua: &str) -> bool {
    let low = ua.trim().to_lowercase();
    !low.is_empty()
        && !low.contains("your-email@example.com")
        && !low.contains("you@example.com")
        && !low.contains("contact@crowd-vs-cash.local")
        && !low.contains("example.com")
}

#[cfg(test)]
mod tests {
    use super::is_real_custom_user_agent;

    #[test]
    fn placeholder_user_agents_are_not_custom() {
        for ua in [
            "",
            "   ",
            "CrowdVsCash/0.1 (your-email@example.com)",
            "CrowdVsCash/0.1 (contact@crowd-vs-cash.local)",
            "CrowdVsCash/0.1 (https://example.com/contact)",
        ] {
            assert!(!is_real_custom_user_agent(ua), "placeholder accepted: {ua:?}");
        }
        assert!(is_real_custom_user_agent(
            "CrowdVsCash/0.1 (research@my-company.io)"
        ));
    }
}
