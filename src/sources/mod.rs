pub mod apewisdom;
pub mod cftc;
pub mod edgar;
pub mod finnhub;
pub mod finra;
pub mod kalshi;
pub mod polymarket;
pub mod social;
pub mod wikipedia;

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use governor::clock::DefaultClock;
use governor::state::{InMemoryState, NotKeyed};
use governor::{Quota, RateLimiter};
use reqwest::Client;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, RETRY_AFTER};
use serde::de::DeserializeOwned;
use tokio::sync::Semaphore;

use crate::config::{
    AppConfig, CFTC_RATE_LIMIT_RPS, DEFAULT_HTTP_TIMEOUT_SECS, FINNHUB_RATE_LIMIT_RPM,
    FINRA_RATE_LIMIT_RPS, KALSHI_RATE_LIMIT_RPS, MAX_FETCH_RETRIES, MAX_RETRY_AFTER_SECS,
    POLYMARKET_RATE_LIMIT_RPS, SEC_HTTP_TIMEOUT_SECS, SEC_RATE_LIMIT_RPS, SOCIAL_RATE_LIMIT_RPS,
    WIKI_MAX_CONCURRENT_REQUESTS, WIKI_RATE_LIMIT_RPS,
};
use crate::db::Db;
use crate::error::{CvcError, Result};

pub type DirectLimiter = RateLimiter<NotKeyed, InMemoryState, DefaultClock>;

const MAX_HTTP_RESPONSE_BYTES: usize = 50 * 1024 * 1024;

pub struct FetchSpec<'a> {
    pub source: &'a str,
    pub cache_key: &'a str,
    pub url: &'a str,
    pub ttl_secs: i64,
    pub force_refresh: bool,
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
        }
    }
}

#[derive(Clone)]
pub struct SourceClients {
    pub default_http: Client,
    pub(crate) sec_http: Client,
    pub(crate) wiki_http: Client,
    pub(crate) finnhub_http: Option<Client>,
    pub(crate) sec_limiter: Arc<DirectLimiter>,
    pub(crate) wiki_limiter: Arc<DirectLimiter>,
    pub(crate) wiki_sem: Arc<Semaphore>,
    pub(crate) poly_limiter: Arc<DirectLimiter>,
    pub(crate) kalshi_limiter: Arc<DirectLimiter>,
    pub(crate) social_limiter: Arc<DirectLimiter>,
    pub(crate) cftc_limiter: Arc<DirectLimiter>,
    pub(crate) finra_limiter: Arc<DirectLimiter>,
    pub(crate) finnhub_limiter: Arc<DirectLimiter>,
}

impl SourceClients {
    pub fn new(cfg: &AppConfig) -> Result<Self> {
        let default_http =
            build_http_client(&cfg.default_user_agent, DEFAULT_HTTP_TIMEOUT_SECS, None)?;
        let sec_http = build_http_client(&cfg.sec_user_agent, SEC_HTTP_TIMEOUT_SECS, None)?;
        let wiki_http = build_http_client(&cfg.wiki_user_agent, DEFAULT_HTTP_TIMEOUT_SECS, None)?;

        let finnhub_http = if let Some(api_key) = &cfg.finnhub_api_key {
            let mut headers = HeaderMap::new();
            let mut val = HeaderValue::from_str(api_key.trim()).map_err(|e| {
                CvcError::InvalidArg(format!("invalid FINNHUB_API_KEY header value: {e}"))
            })?;
            val.set_sensitive(true);
            headers.insert(HeaderName::from_static("x-finnhub-token"), val);
            Some(build_http_client(
                &cfg.default_user_agent,
                DEFAULT_HTTP_TIMEOUT_SECS,
                Some(headers),
            )?)
        } else {
            None
        };

        Ok(Self {
            default_http,
            sec_http,
            wiki_http,
            finnhub_http,
            sec_limiter: rate_limiter(SEC_RATE_LIMIT_RPS, Quota::per_second)?,
            wiki_limiter: rate_limiter(WIKI_RATE_LIMIT_RPS, Quota::per_second)?,
            wiki_sem: Arc::new(Semaphore::new(WIKI_MAX_CONCURRENT_REQUESTS)),
            poly_limiter: rate_limiter(POLYMARKET_RATE_LIMIT_RPS, Quota::per_second)?,
            kalshi_limiter: rate_limiter(KALSHI_RATE_LIMIT_RPS, Quota::per_second)?,
            social_limiter: rate_limiter(SOCIAL_RATE_LIMIT_RPS, Quota::per_second)?,
            cftc_limiter: rate_limiter(CFTC_RATE_LIMIT_RPS, Quota::per_second)?,
            finra_limiter: rate_limiter(FINRA_RATE_LIMIT_RPS, Quota::per_second)?,
            finnhub_limiter: rate_limiter(FINNHUB_RATE_LIMIT_RPM, Quota::per_minute)?,
        })
    }

    pub async fn cached_get<F>(
        &self,
        db: &Db,
        client: &Client,
        limiter: Option<&DirectLimiter>,
        spec: FetchSpec<'_>,
        validator: F,
    ) -> Result<(String, bool)>
    where
        F: Fn(&str) -> Result<()> + Copy,
    {
        if !spec.force_refresh
            && let Some(hit) = db.cache_get(spec.cache_key, false).await?
        {
            match validate_cache_body(spec.source, &hit.body_text)
                .and_then(|cacheable| validator(&hit.body_text).map(|()| cacheable))
            {
                Ok(true) => return Ok((hit.body_text, true)),
                Ok(false) => {}
                Err(e) => {
                    tracing::warn!(cache_key = spec.cache_key, error = %e, "refetching invalid cached response");
                }
            }
        }

        let response = self
            .fetch_text_inner(
                client,
                limiter,
                spec.source,
                spec.cache_key,
                spec.url,
                MAX_FETCH_RETRIES,
                false,
            )
            .await;
        if spec.source == "finnhub" {
            let day = chrono::Utc::now().format("%Y-%m-%d").to_string();
            if let Err(e) = db.quota_increment("finnhub", &day).await {
                tracing::warn!(error = %e, "failed recording Finnhub quota usage");
            }
        }
        let body =
            response?.ok_or_else(|| CvcError::source(spec.source, "unexpected empty response"))?;
        validator(&body)?;
        if validate_cache_body(spec.source, &body)? {
            db.cache_put(spec.cache_key, &body, spec.ttl_secs).await?;
        }
        Ok((body, false))
    }

    pub(crate) async fn fetch_text_once(
        &self,
        client: &Client,
        limiter: Option<&DirectLimiter>,
        source: &str,
        url: &str,
    ) -> Result<String> {
        self.fetch_text_inner(client, limiter, source, url, url, 0, false)
            .await?
            .ok_or_else(|| CvcError::source(source, "unexpected empty response"))
    }

    pub(crate) async fn fetch_optional_text_with_retry(
        &self,
        client: &Client,
        limiter: Option<&DirectLimiter>,
        source: &str,
        retry_key: &str,
        url: &str,
    ) -> Result<Option<String>> {
        self.fetch_text_inner(
            client,
            limiter,
            source,
            retry_key,
            url,
            MAX_FETCH_RETRIES,
            true,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn fetch_text_inner(
        &self,
        client: &Client,
        limiter: Option<&DirectLimiter>,
        source: &str,
        retry_key: &str,
        url: &str,
        max_retries: u32,
        treat_not_found_as_none: bool,
    ) -> Result<Option<String>> {
        let mut retry_attempt = 0;
        'request: loop {
            if let Some(rl) = limiter {
                rl.until_ready().await;
            }

            let mut resp = match client.get(url).send().await {
                Ok(resp) => resp,
                Err(e) if retry_attempt < max_retries && is_transient_http_error(&e) => {
                    tokio::time::sleep(jittered_backoff(retry_key, retry_attempt)).await;
                    retry_attempt += 1;
                    continue;
                }
                Err(e) => {
                    return Err(CvcError::source(source, format!("request failed: {e}")));
                }
            };

            let status = resp.status();
            if retry_attempt < max_retries && (status.as_u16() == 429 || status.is_server_error()) {
                let delay = if status.as_u16() == 429 {
                    retry_after_delay(resp.headers())
                        .unwrap_or_else(|| jittered_backoff(retry_key, retry_attempt))
                } else {
                    jittered_backoff(retry_key, retry_attempt)
                };
                tokio::time::sleep(delay).await;
                retry_attempt += 1;
                continue;
            }

            if treat_not_found_as_none && matches!(status.as_u16(), 403 | 404) {
                return Ok(None);
            }

            if resp
                .content_length()
                .is_some_and(|len| len > MAX_HTTP_RESPONSE_BYTES as u64)
            {
                return Err(CvcError::source(
                    source,
                    format!("response exceeds {MAX_HTTP_RESPONSE_BYTES} byte limit"),
                ));
            }
            let mut bytes = Vec::new();
            loop {
                let chunk = match resp.chunk().await {
                    Ok(chunk) => chunk,
                    Err(e) if retry_attempt < max_retries && is_transient_http_error(&e) => {
                        tokio::time::sleep(jittered_backoff(retry_key, retry_attempt)).await;
                        retry_attempt += 1;
                        continue 'request;
                    }
                    Err(e) => {
                        return Err(CvcError::source(
                            source,
                            format!("failed reading body: {e}"),
                        ));
                    }
                };
                let Some(chunk) = chunk else {
                    break;
                };
                if bytes.len().saturating_add(chunk.len()) > MAX_HTTP_RESPONSE_BYTES {
                    return Err(CvcError::source(
                        source,
                        format!("response exceeds {MAX_HTTP_RESPONSE_BYTES} byte limit"),
                    ));
                }
                bytes.extend_from_slice(&chunk);
            }
            let body = String::from_utf8_lossy(&bytes).into_owned();

            if !status.is_success() {
                let preview: String = body.chars().take(160).collect();
                return Err(CvcError::source(
                    source,
                    format!("HTTP {}: {}", status.as_u16(), preview),
                ));
            }

            return Ok(Some(body));
        }
    }
}

fn validate_cache_body(source: &str, body: &str) -> Result<bool> {
    let trimmed = body.trim_start();
    if trimmed.is_empty() {
        return Ok(false);
    }
    if trimmed.starts_with(['{', '[']) {
        let value: serde_json::Value = parse_source_json(source, "response JSON", body)?;
        let error_only = value.as_object().is_some_and(|obj| {
            obj.contains_key("error")
                || obj.contains_key("errors")
                || (obj.len() == 1 && obj.contains_key("message"))
        });
        return Ok(!error_only);
    }

    let root = trimmed
        .strip_prefix("<?xml")
        .and_then(|rest| rest.split_once("?>").map(|(_, root)| root))
        .unwrap_or(trimmed)
        .trim_start();
    if ["<rss", "<feed", "<ownershipDocument"]
        .iter()
        .any(|prefix| root.starts_with(prefix))
    {
        let mut reader = quick_xml::Reader::from_str(body);
        let mut buf = Vec::new();
        loop {
            match reader.read_event_into(&mut buf) {
                Ok(quick_xml::events::Event::Eof) => break,
                Ok(_) => {}
                Err(e) => {
                    return Err(CvcError::source(
                        source,
                        format!("failed parsing response XML: {e}"),
                    ));
                }
            }
            buf.clear();
        }
    }
    Ok(true)
}

fn build_http_client(
    user_agent: &str,
    timeout_secs: u64,
    headers: Option<HeaderMap>,
) -> Result<Client> {
    let mut builder = Client::builder()
        .user_agent(user_agent)
        .timeout(Duration::from_secs(timeout_secs));
    if let Some(h) = headers {
        builder = builder.default_headers(h);
    }
    Ok(builder.build()?)
}

fn rate_limiter(limit: u32, make_quota: fn(NonZeroU32) -> Quota) -> Result<Arc<DirectLimiter>> {
    let nz = NonZeroU32::new(limit)
        .ok_or_else(|| CvcError::InvalidArg("rate limit must be > 0".into()))?;
    Ok(Arc::new(RateLimiter::direct(make_quota(nz))))
}

pub(crate) fn parse_source_json<T: DeserializeOwned>(
    source: &str,
    context: &str,
    body: &str,
) -> Result<T> {
    serde_json::from_str(body)
        .map_err(|e| CvcError::source(source, format!("failed parsing {context}: {e}")))
}

fn is_transient_http_error(error: &reqwest::Error) -> bool {
    error.is_timeout() || error.is_connect() || error.is_request() || error.is_body()
}

fn retry_after_delay(headers: &HeaderMap) -> Option<Duration> {
    let value = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
    let delay = if let Ok(seconds) = value.parse::<u64>() {
        Duration::from_secs(seconds)
    } else {
        let at = chrono::DateTime::parse_from_rfc2822(value).ok()?;
        (at.with_timezone(&chrono::Utc) - chrono::Utc::now())
            .to_std()
            .unwrap_or(Duration::ZERO)
    };
    Some(delay.min(Duration::from_secs(MAX_RETRY_AFTER_SECS)))
}

fn jittered_backoff(cache_key: &str, retry_attempt: u32) -> Duration {
    let hash = blake3::hash(cache_key.as_bytes());
    let jitter_ms = u64::from(hash.as_bytes()[retry_attempt as usize % 32]) * 200 / 255;
    let base_ms = 200_u64 << retry_attempt.min(3);
    Duration::from_millis(base_ms + jitter_ms)
}

pub(crate) fn decode_html_entities(raw: &str) -> String {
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

pub(crate) fn strip_html_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(64_000));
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
    out
}

pub(crate) fn clean_snippet(raw: &str, max_chars: usize) -> String {
    let decoded = decode_html_entities(&strip_html_tags(raw));
    // Strip any tags that appeared after entity decoding (e.g. &lt;p&gt;)
    let no_tags = strip_html_tags(&decoded);

    // Strip raw URLs and collapse whitespace
    let cleaned = no_tags
        .split_whitespace()
        .filter(|tok| {
            let trimmed = tok
                .trim_matches(|c: char| {
                    matches!(
                        c,
                        '(' | ')' | '[' | ']' | '"' | '\'' | '<' | '>' | ',' | '.'
                    )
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
pub(crate) fn normalize_headline_tokens(
    text: &str,
    sym_low: Option<&str>,
    company_tokens: Option<&BTreeSet<String>>,
    strip_stopwords: bool,
) -> (String, BTreeSet<String>) {
    let s = strip_headline_chrome(text);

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

pub(crate) fn token_overlap(a: &BTreeSet<String>, b: &BTreeSet<String>) -> (f64, f64) {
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

/// Shared normalized-headline duplicate check used by narrative output and story clustering.
pub(crate) fn is_duplicate_headline(
    previous_norm: &str,
    previous_tokens: &BTreeSet<String>,
    candidate_norm: &str,
    candidate_tokens: &BTreeSet<String>,
    jaccard_threshold: f64,
    min_tokens: usize,
    containment_threshold: Option<f64>,
) -> bool {
    if previous_norm == candidate_norm {
        return true;
    }
    if previous_tokens.len().min(candidate_tokens.len()) < min_tokens {
        return false;
    }
    let (jaccard, containment) = token_overlap(previous_tokens, candidate_tokens);
    jaccard >= jaccard_threshold
        || containment_threshold.is_some_and(|threshold| containment >= threshold)
}

pub(crate) fn parse_json_f64(val: Option<&serde_json::Value>) -> Option<f64> {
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

pub(crate) fn parse_json_i64(val: Option<&serde_json::Value>) -> Option<i64> {
    match val? {
        serde_json::Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.round() as i64)),
        serde_json::Value::String(s) => s.trim().replace(',', "").parse::<i64>().ok(),
        _ => None,
    }
}

pub(crate) fn evidence_id(source: &str, unique_key: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(source.as_bytes());
    hasher.update(b"::");
    hasher.update(unique_key.as_bytes());
    hasher.finalize().to_hex()[..24].to_string()
}

/// Deterministically extracts up to `max_queries` recurring catalyst phrases or named entities
/// from recent headlines for a ticker (requiring ≥2 distinct headlines per phrase) to expand
/// Polymarket/Kalshi prediction-market searches beyond bare ticker/company matches.
pub fn extract_news_catalyst_queries(
    headlines: &[&str],
    symbol: &str,
    company_name: &str,
    max_queries: usize,
) -> Vec<String> {
    if headlines.len() < 2 || max_queries == 0 {
        return Vec::new();
    }

    let sym_low = symbol.trim().to_lowercase();
    let company_tokens: BTreeSet<String> = company_name
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2)
        .map(String::from)
        .collect();

    // (required_words, canonical_query, priority_bonus)
    const PAIR_CATALYSTS: &[(&str, &str, &str, usize)] = &[
        ("china", "tariff", "China tariffs", 16),
        ("china", "tariffs", "China tariffs", 16),
        ("export", "control", "export controls", 16),
        ("export", "controls", "export controls", 16),
        ("export", "ban", "export controls", 15),
        ("chip", "ban", "export controls", 15),
        ("doj", "antitrust", "DOJ antitrust", 16),
        ("antitrust", "lawsuit", "DOJ antitrust", 15),
        ("antitrust", "case", "DOJ antitrust", 15),
        ("antitrust", "probe", "DOJ antitrust", 15),
        ("federal", "reserve", "Fed rate", 13),
        ("fed", "rate", "Fed rate", 13),
        ("rate", "cut", "Fed rate cut", 14),
        ("rate", "cuts", "Fed rate cut", 14),
        ("rate", "hike", "Fed rate", 13),
        ("interest", "rates", "Fed rate", 12),
        ("trade", "war", "trade war", 14),
        ("government", "shutdown", "government shutdown", 14),
        ("debt", "ceiling", "debt ceiling", 14),
        ("fda", "approval", "FDA approval", 14),
        ("clinical", "trial", "FDA approval", 12),
        ("board", "member", "board resignation", 13),
        ("ceo", "resignation", "CEO resignation", 14),
        ("ceo", "resigns", "CEO resignation", 14),
        ("stock", "split", "stock split", 11),
    ];

    const SINGLE_CATALYSTS: &[(&str, &str, usize)] = &[
        ("tariffs", "tariffs", 9),
        ("tariff", "tariffs", 9),
        ("antitrust", "antitrust", 9),
        ("recession", "recession", 9),
        ("inflation", "inflation", 8),
        ("sanctions", "sanctions", 9),
        ("bankruptcy", "bankruptcy", 10),
        ("robotaxi", "robotaxi", 11),
        ("taiwan", "Taiwan", 10),
        ("openai", "OpenAI", 11),
        ("anthropic", "Anthropic", 11),
        ("bitcoin", "Bitcoin", 9),
        ("opec", "OPEC", 9),
        ("tiktok", "TikTok", 11),
        ("acquires", "acquisition", 8),
        ("acquisition", "acquisition", 8),
        ("merger", "merger", 8),
        ("buyout", "buyout", 9),
    ];

    const ENTITY_STOP: &[&str] = &[
        "the",
        "a",
        "an",
        "to",
        "of",
        "in",
        "on",
        "for",
        "with",
        "at",
        "by",
        "from",
        "as",
        "is",
        "are",
        "was",
        "be",
        "why",
        "how",
        "what",
        "when",
        "where",
        "who",
        "will",
        "can",
        "could",
        "should",
        "would",
        "may",
        "might",
        "this",
        "that",
        "these",
        "those",
        "here",
        "there",
        "top",
        "best",
        "new",
        "big",
        "high",
        "low",
        "more",
        "most",
        "after",
        "before",
        "amid",
        "over",
        "under",
        "into",
        "out",
        "about",
        "against",
        "between",
        "stock",
        "stocks",
        "share",
        "shares",
        "market",
        "markets",
        "wall",
        "street",
        "analyst",
        "analysts",
        "investor",
        "investors",
        "trader",
        "traders",
        "quarter",
        "quarterly",
        "earnings",
        "revenue",
        "profit",
        "price",
        "target",
        "targets",
        "rating",
        "ratings",
        "buy",
        "sell",
        "hold",
        "bull",
        "bear",
        "growth",
        "value",
        "fund",
        "funds",
        "etf",
        "index",
        "dow",
        "jones",
        "nasdaq",
        "nyse",
        "sec",
        "inc",
        "corp",
        "corporation",
        "company",
        "companies",
        "group",
        "holdings",
        "capital",
        "partners",
        "bank",
        "financial",
        "finance",
        "research",
        "news",
        "report",
        "reports",
        "update",
        "alert",
        "breaking",
        "exclusive",
        "analysis",
        "opinion",
        "today",
        "week",
        "month",
        "year",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
        "january",
        "february",
        "march",
        "april",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
        "reuters",
        "bloomberg",
        "cnbc",
        "wsj",
        "forbes",
        "barron",
        "barrons",
        "yahoo",
        "google",
        "seeking",
        "alpha",
        "motley",
        "fool",
        "benzinga",
        "tipranks",
        "zacks",
        "barchart",
        "marketwatch",
        "investorplace",
        "associated",
        "press",
        "business",
        "wire",
        "globenewswire",
        "newswire",
        "ceo",
        "cfo",
        "cto",
        "coo",
        "chief",
        "executive",
        "officer",
        "data",
        "center",
        "artificial",
        "intelligence",
        "tech",
        "technology",
        "semiconductor",
        "semiconductors",
        "chip",
        "chips",
        "global",
        "united",
        "states",
        "american",
        "first",
        "second",
        "third",
        "fourth",
        "record",
        "million",
        "billion",
        "trillion",
    ];

    let overlaps_subject = |phrase: &str| -> bool {
        let words: Vec<String> = phrase
            .to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(String::from)
            .collect();
        if words.is_empty() {
            return true;
        }
        words
            .iter()
            .any(|w| (!sym_low.is_empty() && w == &sym_low) || company_tokens.contains(w))
    };

    // key -> (distinct_headline_count, bonus, canonical_display)
    let mut counts: BTreeMap<String, (usize, usize, String)> = BTreeMap::new();

    for raw in headlines {
        let stripped = strip_headline_chrome(raw);
        if stripped.is_empty() {
            continue;
        }

        let lower_words: BTreeSet<String> = stripped
            .to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(String::from)
            .collect();

        let mut seen_in_headline: BTreeSet<String> = BTreeSet::new();

        // Signal A1: high-signal catalyst word pairs
        for &(w1, w2, label, bonus) in PAIR_CATALYSTS {
            if lower_words.contains(w1) && lower_words.contains(w2) && !overlaps_subject(label) {
                let key = label.to_lowercase();
                if seen_in_headline.insert(key.clone()) {
                    let entry = counts
                        .entry(key)
                        .or_insert_with(|| (0, bonus, label.to_string()));
                    entry.0 += 1;
                    entry.1 = entry.1.max(bonus);
                }
            }
        }

        // Signal A2: high-signal single catalyst terms
        for &(word, label, bonus) in SINGLE_CATALYSTS {
            if lower_words.contains(word) && !overlaps_subject(label) {
                let key = label.to_lowercase();
                if seen_in_headline.insert(key.clone()) {
                    let entry = counts
                        .entry(key)
                        .or_insert_with(|| (0, bonus, label.to_string()));
                    entry.0 += 1;
                    entry.1 = entry.1.max(bonus);
                }
            }
        }

        // Signal B: recurring Title-Case / ALL-CAPS 2-word named entities (e.g., "Jensen Huang")
        let raw_tokens: Vec<&str> = stripped.split_whitespace().collect();
        for win in raw_tokens.windows(2) {
            let t1 = clean_entity_token(win[0]);
            let t2 = clean_entity_token(win[1]);
            if !is_named_entity_token(t1) || !is_named_entity_token(t2) {
                continue;
            }
            // Don't cross sentence/clause boundaries
            if win[0].ends_with(['.', ',', ':', ';', '!', '?', ')']) {
                continue;
            }
            let l1 = t1.to_lowercase();
            let l2 = t2.to_lowercase();
            if ENTITY_STOP.contains(&l1.as_str()) || ENTITY_STOP.contains(&l2.as_str()) {
                continue;
            }
            let phrase = format!("{t1} {t2}");
            if overlaps_subject(&phrase) {
                continue;
            }
            let key = format!("{l1} {l2}");
            if seen_in_headline.insert(key.clone()) {
                let entry = counts.entry(key).or_insert_with(|| (0, 4, phrase));
                entry.0 += 1;
            }
        }
    }

    let mut ranked: Vec<(usize, usize, String)> = counts
        .into_values()
        .filter(|(cnt, _, _)| *cnt >= 2)
        .map(|(cnt, bonus, label)| (cnt * 10 + bonus, cnt, label))
        .collect();

    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    });

    let mut selected: Vec<String> = Vec::new();
    for (_, _, label) in ranked {
        let low = label.to_lowercase();
        let redundant = selected.iter().any(|kept| {
            let k = kept.to_lowercase();
            k == low || k.contains(&low) || low.contains(&k)
        });
        if redundant {
            continue;
        }
        selected.push(label);
        if selected.len() >= max_queries {
            break;
        }
    }
    selected
}

fn strip_headline_chrome(raw: &str) -> String {
    let mut s = raw.trim().to_string();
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
    let low_s = s.to_ascii_lowercase();
    for p in wire_prefixes {
        if low_s.starts_with(p) {
            s = s[p.len()..].trim().to_string();
            break;
        }
    }
    s
}

fn clean_entity_token(tok: &str) -> &str {
    let trimmed = tok.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    trimmed
        .strip_suffix("'s")
        .or_else(|| trimmed.strip_suffix("\u{2019}s"))
        .unwrap_or(trimmed)
}

fn is_named_entity_token(tok: &str) -> bool {
    if tok.len() < 3 || tok.len() > 24 {
        return false;
    }
    let mut chars = tok.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_uppercase() {
        return false;
    }
    tok.chars()
        .all(|c| c.is_ascii_alphabetic() || c == '-' || c == '\'')
}

/// Relevance guard ensuring a prediction market title genuinely matches the query
/// (prevents short-ticker false positives like `"SPY"` -> `"spy"` or `"ANT"` -> `"giant"`).
pub fn candidate_matches_query(title: &str, query: &str, is_ticker: bool) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return false;
    }
    if is_ticker {
        let sym = q.to_uppercase();
        if sym.len() <= 3 {
            // Require explicit uppercase ticker token (`(SPY)`, `$SPY`, or standalone `SPY`)
            return title
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '.')
                .any(|tok| tok == sym);
        }
        let sym_low = sym.to_lowercase();
        return title
            .to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '.')
            .any(|tok| tok == sym_low);
    }

    const Q_STOP: &[&str] = &[
        "the", "and", "for", "with", "inc", "corp", "ltd", "plc", "will",
    ];
    let q_words: Vec<String> = q
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 3 && !Q_STOP.contains(t))
        .map(String::from)
        .collect();

    let effective_q: Vec<String> = if q_words.is_empty() {
        q.to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(String::from)
            .collect()
    } else {
        q_words
    };
    if effective_q.is_empty() {
        return false;
    }

    let title_words: BTreeSet<String> = title
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect();

    let matches_word = |qw: &str| -> bool {
        if title_words.contains(qw) {
            return true;
        }
        // Simple singular/plural tolerance ("tariff" <-> "tariffs", "cut" <-> "cuts")
        if let Some(stem) = qw.strip_suffix('s')
            && stem.len() >= 3
            && title_words.contains(stem)
        {
            return true;
        }
        title_words.contains(&format!("{qw}s"))
    };

    let hits = effective_q.iter().filter(|w| matches_word(w)).count();
    let required = if effective_q.len() <= 2 {
        effective_q.len()
    } else {
        2
    };
    hits >= required
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    fn serve_responses(
        responses: Vec<(&'static str, &'static str)>,
    ) -> (String, std::thread::JoinHandle<usize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let mut served = 0;
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0_u8; 1024];
                let _ = stream.read(&mut buf);
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                served += 1;
            }
            served
        });
        (format!("http://{addr}/test"), handle)
    }

    #[test]
    fn cache_validation_rejects_empty_error_and_malformed_payloads() {
        assert!(!validate_cache_body("test", "").unwrap());
        assert!(validate_cache_body("test", "[]").unwrap());
        assert!(validate_cache_body("test", "{}").unwrap());
        assert!(!validate_cache_body("test", "{\"error\":\"bad\"}").unwrap());
        assert!(!validate_cache_body("test", "{\"message\":\"bad\"}").unwrap());
        assert!(validate_cache_body("test", "{broken").is_err());
        assert!(validate_cache_body("test", "<rss><channel></rss>").is_err());
        assert!(validate_cache_body("test", "{\"ok\":true}").unwrap());
        assert!(validate_cache_body("test", "plain body").unwrap());
    }

    #[tokio::test]
    async fn fetch_optional_treats_403_and_404_as_none_without_retry_and_retries_500() {
        let cfg = AppConfig::default();
        let clients = SourceClients::new(&cfg).unwrap();
        let http = Client::builder().no_proxy().build().unwrap();

        let (url, handle) = serve_responses(vec![
            ("404 Not Found", "missing"),
            ("403 Forbidden", "denied"),
            ("500 Internal Server Error", "err"),
            ("200 OK", "ok-body"),
        ]);

        assert_eq!(
            clients
                .fetch_optional_text_with_retry(&http, None, "finra", "k404", &url)
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            clients
                .fetch_optional_text_with_retry(&http, None, "finra", "k403", &url)
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            clients
                .fetch_optional_text_with_retry(&http, None, "finra", "k500", &url)
                .await
                .unwrap()
                .as_deref(),
            Some("ok-body")
        );
        assert_eq!(handle.join().unwrap(), 4);
    }
}
