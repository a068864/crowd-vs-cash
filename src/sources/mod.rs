pub mod apewisdom;
pub mod cftc;
pub mod edgar;
pub mod finnhub;
pub mod finra;
pub mod gdelt;
pub mod kalshi;
pub mod polymarket;
pub mod social;
pub mod wikipedia;

use std::collections::BTreeSet;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use governor::clock::DefaultClock;
use governor::state::{InMemoryState, NotKeyed};
use governor::{Quota, RateLimiter};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::Client;
use tokio::sync::{Mutex, Semaphore};

use crate::config::AppConfig;
use crate::db::Db;
use crate::error::{CvcError, Result};

const GDELT_MIN_GAP: Duration = Duration::from_secs(6);
const GDELT_PACING_CACHE_KEY: &str = "gdelt:__last_req_ms__";

pub type DirectLimiter = RateLimiter<NotKeyed, InMemoryState, DefaultClock>;

pub struct FetchSpec<'a> {
    pub source: &'a str,
    pub cache_key: &'a str,
    pub url: &'a str,
    pub ttl_secs: i64,
    pub force_refresh: bool,
    pub bearer_token: Option<&'a str>,
}

impl<'a> FetchSpec<'a> {
    pub fn new(
        source: &'a str,
        cache_key: &'a str,
        url: &'a str,
        ttl_secs: i64,
        force_refresh: bool,
    ) -> Self {
        Self {
            source,
            cache_key,
            url,
            ttl_secs,
            force_refresh,
            bearer_token: None,
        }
    }
}

#[derive(Clone)]
pub struct SourceClients {
    pub default_http: Client,
    pub sec_http: Client,
    pub wiki_http: Client,
    pub finnhub_http: Option<Client>,
    pub sec_limiter: Arc<DirectLimiter>,
    pub wiki_limiter: Arc<DirectLimiter>,
    pub wiki_sem: Arc<Semaphore>,
    pub poly_limiter: Arc<DirectLimiter>,
    pub kalshi_limiter: Arc<DirectLimiter>,
    pub social_limiter: Arc<DirectLimiter>,
    pub cftc_limiter: Arc<DirectLimiter>,
    pub finnhub_limiter: Arc<DirectLimiter>,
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
            .timeout(Duration::from_secs(20))
            .build()?;

        let wiki_http = Client::builder()
            .user_agent(&cfg.wiki_user_agent)
            .timeout(Duration::from_secs(15))
            .build()?;

        let finnhub_http = if let Some(api_key) = &cfg.finnhub_api_key {
            let mut headers = HeaderMap::new();
            let mut val = HeaderValue::from_str(api_key.trim()).map_err(|e| {
                CvcError::InvalidArg(format!("invalid FINNHUB_API_KEY header value: {e}"))
            })?;
            val.set_sensitive(true);
            headers.insert(HeaderName::from_static("x-finnhub-token"), val);
            Some(
                Client::builder()
                    .user_agent(&cfg.default_user_agent)
                    .default_headers(headers)
                    .timeout(Duration::from_secs(15))
                    .build()?,
            )
        } else {
            None
        };

        Ok(Self {
            default_http,
            sec_http,
            wiki_http,
            finnhub_http,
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
            cftc_limiter: Arc::new(RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(4).unwrap(),
            ))),
            // Free tier allows 60 calls/min; cap conservatively at 25/min
            finnhub_limiter: Arc::new(RateLimiter::direct(Quota::per_minute(
                NonZeroU32::new(25).unwrap(),
            ))),
            gdelt_gate: Arc::new(Mutex::new(None)),
        })
    }

    pub async fn wait_gdelt_slot(&self, db: &Db) {
        let mut guard = self.gdelt_gate.lock().await;
        let now_ms = chrono::Utc::now().timestamp_millis();
        let mut wait = Duration::ZERO;

        if let Some(last) = *guard {
            let elapsed = last.elapsed();
            if elapsed < GDELT_MIN_GAP {
                wait = GDELT_MIN_GAP - elapsed;
            }
        } else if let Ok(Some(hit)) = db.cache_get(GDELT_PACING_CACHE_KEY, true).await
            && let Ok(last_ms) = hit.body_text.trim().parse::<i64>()
        {
            let elapsed_ms = (now_ms - last_ms).max(0) as u64;
            let gap_ms = GDELT_MIN_GAP.as_millis() as u64;
            if elapsed_ms < gap_ms {
                wait = Duration::from_millis(gap_ms - elapsed_ms);
            }
        }

        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        *guard = Some(Instant::now());
        if let Err(e) = db
            .cache_put(
                GDELT_PACING_CACHE_KEY,
                &chrono::Utc::now().timestamp_millis().to_string(),
                120,
            )
            .await
        {
            tracing::warn!(error = %e, "failed persisting GDELT request timestamp");
        }
    }

    pub async fn mark_gdelt_finished(&self, db: &Db) {
        let mut guard = self.gdelt_gate.lock().await;
        *guard = Some(Instant::now());
        if let Err(e) = db
            .cache_put(
                GDELT_PACING_CACHE_KEY,
                &chrono::Utc::now().timestamp_millis().to_string(),
                120,
            )
            .await
        {
            tracing::warn!(error = %e, "failed persisting GDELT completion timestamp");
        }
    }

    pub async fn cached_get(
        &self,
        db: &Db,
        client: &Client,
        limiter: Option<&DirectLimiter>,
        spec: FetchSpec<'_>,
    ) -> Result<(String, bool)> {
        if !spec.force_refresh
            && let Some(hit) = db.cache_get(spec.cache_key, false).await?
        {
            return Ok((hit.body_text, true));
        }

        if let Some(rl) = limiter {
            rl.until_ready().await;
        }

        let mut req = client.get(spec.url);
        if let Some(token) = spec.bearer_token {
            req = req.bearer_auth(token);
        }

        let resp = req.send().await.map_err(|e| CvcError::Source {
            source_name: spec.source.to_string(),
            message: format!("request failed: {e}"),
        })?;

        let status = resp.status();
        let body = resp.text().await.map_err(|e| CvcError::Source {
            source_name: spec.source.to_string(),
            message: format!("failed reading body: {e}"),
        })?;

        if !status.is_success() {
            let preview: String = body.chars().take(160).collect();
            return Err(CvcError::Source {
                source_name: spec.source.to_string(),
                message: format!("HTTP {} from {}: {}", status.as_u16(), spec.url, preview),
            });
        }

        db.cache_put(spec.cache_key, &body, spec.ttl_secs).await?;
        Ok((body, false))
    }
}

pub fn decode_html_entities(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&#160;", " ")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&#8217;", "'")
        .replace("&#8216;", "'")
        .replace("&#8220;", "\"")
        .replace("&#8221;", "\"")
        .replace("&#8211;", "-")
        .replace("&#8212;", "-")
        .replace("&mdash;", "-")
        .replace("&ndash;", "-")
        .replace("&#x2F;", "/")
        .replace("&#47;", "/")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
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

    let decoded = decode_html_entities(&out);

    // Strip any tags that appeared after entity decoding (e.g. &lt;p&gt;)
    let mut no_tags = String::with_capacity(decoded.len());
    let mut in_decoded_tag = false;
    for ch in decoded.chars() {
        match ch {
            '<' => {
                in_decoded_tag = true;
                no_tags.push(' ');
            }
            '>' => in_decoded_tag = false,
            _ if !in_decoded_tag => no_tags.push(ch),
            _ => {}
        }
    }

    // Strip raw URLs and collapse whitespace
    let cleaned = no_tags
        .split_whitespace()
        .filter(|tok| {
            let trimmed = tok
                .trim_matches(|c: char| {
                    matches!(c, '(' | ')' | '[' | ']' | '"' | '\'' | '<' | '>' | ',' | '.')
                })
                .to_lowercase();
            !trimmed.starts_with("http://")
                && !trimmed.starts_with("https://")
                && !trimmed.starts_with("www.")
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

/// Strips `[Publisher] `, trailing ` - Publisher`, and optional wire prefixes,
/// returning normalized text and token set for deduplication/clustering.
pub fn normalize_headline_tokens(
    text: &str,
    sym_low: Option<&str>,
    company_tokens: Option<&BTreeSet<String>>,
    strip_stopwords: bool,
) -> (String, BTreeSet<String>) {
    let mut s = text.trim().to_string();
    if s.starts_with('[')
        && let Some(end) = s.find("] ")
    {
        s = s[end + 2..].trim().to_string();
    }
    for sep in [" - ", " | ", " — ", " – "] {
        if let Some(idx) = s.rfind(sep) {
            let suffix = &s[idx + sep.len()..];
            if !suffix.is_empty() && suffix.len() <= 45 && !suffix.contains('?') {
                s.truncate(idx);
                break;
            }
        }
    }
    let wire_prefixes = [
        "update 1-",
        "update 2-",
        "update 3-",
        "update:",
        "brief-",
        "brief:",
        "corrected-",
        "rpt-",
        "exclusive:",
        "analysis:",
        "explainer:",
        "breaking:",
        "alert:",
        "press release:",
    ];
    let low_s = s.to_lowercase();
    for p in wire_prefixes {
        if low_s.starts_with(p) {
            s = s[p.len()..].trim().to_string();
            break;
        }
    }

    let unified = s
        .replace(['\u{2018}', '\u{2019}'], "'")
        .replace(['\u{201c}', '\u{201d}'], "\"")
        .replace(['\u{2013}', '\u{2014}'], " ");

    const STOP: &[&str] = &[
        "the", "a", "an", "to", "of", "in", "on", "for", "with", "at", "by", "from", "as", "is",
        "are", "was", "be", "says", "said", "report", "reports", "stock", "shares", "inc", "corp",
        "ltd", "plc", "co",
    ];

    let tokens: Vec<String> = unified
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty() && (!strip_stopwords || !STOP.contains(t)))
        .map(|t| match (sym_low, company_tokens) {
            (Some(sym), Some(ct)) if !sym.is_empty() && ct.contains(t) => sym.to_string(),
            _ => t.to_string(),
        })
        .collect();
    let norm = tokens.join(" ");
    let set: BTreeSet<String> = tokens.into_iter().collect();
    (norm, set)
}

pub fn token_overlap(a: &BTreeSet<String>, b: &BTreeSet<String>) -> (f64, f64) {
    let min_len = a.len().min(b.len());
    if min_len == 0 {
        return (0.0, 0.0);
    }
    let inter = a.intersection(b).count();
    let union = a.union(b).count();
    let jaccard = if union == 0 {
        0.0
    } else {
        inter as f64 / union as f64
    };
    let containment = inter as f64 / min_len as f64;
    (jaccard, containment)
}

pub fn parse_json_f64(val: Option<&serde_json::Value>) -> Option<f64> {
    match val? {
        serde_json::Value::Number(n) => n.as_f64().filter(|v| v.is_finite()),
        serde_json::Value::String(s) => s
            .trim()
            .replace(',', "")
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite()),
        _ => None,
    }
}

pub fn parse_json_i64(val: Option<&serde_json::Value>) -> Option<i64> {
    match val? {
        serde_json::Value::Number(n) => {
            n.as_i64().or_else(|| n.as_f64().map(|f| f.round() as i64))
        }
        serde_json::Value::String(s) => s.trim().replace(',', "").parse::<i64>().ok(),
        _ => None,
    }
}

pub fn evidence_id(source: &str, unique_key: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(source.as_bytes());
    hasher.update(b"::");
    hasher.update(unique_key.as_bytes());
    hasher.finalize().to_hex()[..24].to_string()
}
