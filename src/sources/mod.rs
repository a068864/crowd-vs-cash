pub mod edgar;
pub mod finra;
pub mod gdelt;
pub mod kalshi;
pub mod polymarket;
pub mod social;
pub mod wikipedia;

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use governor::clock::DefaultClock;
use governor::state::{InMemoryState, NotKeyed};
use governor::{Quota, RateLimiter};
use reqwest::Client;
use tokio::sync::{Mutex, Semaphore};

use crate::config::AppConfig;
use crate::db::Db;
use crate::error::{CvcError, Result};

pub type DirectLimiter = RateLimiter<NotKeyed, InMemoryState, DefaultClock>;

#[derive(Clone)]
pub struct SourceClients {
    pub default_http: Client,
    pub sec_http: Client,
    pub wiki_http: Client,
    pub sec_limiter: Arc<DirectLimiter>,
    pub wiki_limiter: Arc<DirectLimiter>,
    pub wiki_sem: Arc<Semaphore>,
    pub poly_limiter: Arc<DirectLimiter>,
    pub kalshi_limiter: Arc<DirectLimiter>,
    pub social_limiter: Arc<DirectLimiter>,
    pub gdelt_gate: Arc<Mutex<Option<Instant>>>,
}

impl SourceClients {
    pub fn new(cfg: &AppConfig) -> Result<Self> {
        let default_http = Client::builder()
            .user_agent(&cfg.default_user_agent)
            .timeout(Duration::from_secs(15))
            .build()?;

        let sec_http = Client::builder()
            .user_agent(&cfg.sec_user_agent)
            .timeout(Duration::from_secs(15))
            .build()?;

        let wiki_http = Client::builder()
            .user_agent(&cfg.wiki_user_agent)
            .timeout(Duration::from_secs(15))
            .build()?;

        Ok(Self {
            default_http,
            sec_http,
            wiki_http,
            sec_limiter: Arc::new(RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(8).unwrap(),
            ))),
            wiki_limiter: Arc::new(RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(2).unwrap(),
            ))),
            wiki_sem: Arc::new(Semaphore::new(2)),
            poly_limiter: Arc::new(RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(15).unwrap(),
            ))),
            kalshi_limiter: Arc::new(RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(12).unwrap(),
            ))),
            social_limiter: Arc::new(RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(5).unwrap(),
            ))),
            gdelt_gate: Arc::new(Mutex::new(None)),
        })
    }

    pub async fn wait_gdelt_slot(&self) {
        let mut guard = self.gdelt_gate.lock().await;
        if let Some(last) = *guard {
            let min_gap = Duration::from_millis(7500);
            let elapsed = last.elapsed();
            if elapsed < min_gap {
                tokio::time::sleep(min_gap - elapsed).await;
            }
        }
        *guard = Some(Instant::now());
    }

    pub async fn mark_gdelt_finished(&self) {
        let mut guard = self.gdelt_gate.lock().await;
        *guard = Some(Instant::now());
    }

    pub async fn cached_get(
        &self,
        db: &Db,
        client: &Client,
        limiter: Option<&DirectLimiter>,
        source_name: &str,
        cache_key: &str,
        url: &str,
        ttl_secs: i64,
        force_refresh: bool,
    ) -> Result<(String, bool)> {
        if !force_refresh {
            if let Some(hit) = db.cache_get(cache_key, false).await? {
                return Ok((hit.body_text, true));
            }
        }

        if let Some(rl) = limiter {
            rl.until_ready().await;
        }

        let resp = client.get(url).send().await.map_err(|e| CvcError::Source {
            source_name: source_name.to_string(),
            message: format!("request failed: {e}"),
        })?;

        let status = resp.status();
        let body = resp.text().await.map_err(|e| CvcError::Source {
            source_name: source_name.to_string(),
            message: format!("failed reading body: {e}"),
        })?;

        if !status.is_success() {
            let preview: String = body.chars().take(160).collect();
            return Err(CvcError::Source {
                source_name: source_name.to_string(),
                message: format!("HTTP {} from {}: {}", status.as_u16(), url, preview),
            });
        }

        db.cache_put(cache_key, &body, ttl_secs).await?;
        Ok((body, false))
    }
}

pub fn clean_snippet(raw: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_chars + 32));
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }

    let decoded = out
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&#x2F;", "/")
        .replace("&#47;", "/")
        .replace("&lt;", "<")
        .replace("&gt;", ">");

    // Strip raw URLs and collapse whitespace
    let cleaned = decoded
        .split_whitespace()
        .filter(|tok| {
            let trimmed = tok.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '"' | '\''));
            !trimmed.starts_with("http://") && !trimmed.starts_with("https://")
        })
        .collect::<Vec<_>>()
        .join(" ");

    if cleaned.chars().count() <= max_chars {
        cleaned
    } else {
        let mut s: String = cleaned.chars().take(max_chars.saturating_sub(1)).collect();
        s.push('…');
        s
    }
}

pub fn evidence_id(source: &str, unique_key: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(source.as_bytes());
    hasher.update(b"::");
    hasher.update(unique_key.as_bytes());
    hasher.finalize().to_hex()[..24].to_string()
}
