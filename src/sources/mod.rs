pub mod apewisdom;
pub mod cftc;
pub mod edgar;
pub mod finnhub;
pub mod finra;
pub mod fred;
pub mod kalshi;
pub mod polymarket;
pub mod social;
mod text;
pub mod treasury;
pub mod wikipedia;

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
    FINRA_RATE_LIMIT_RPS, FRED_RATE_LIMIT_RPS, KALSHI_RATE_LIMIT_RPS, MAX_FETCH_RETRIES,
    MAX_RETRY_AFTER_SECS, POLYMARKET_RATE_LIMIT_RPS, SEC_HTTP_TIMEOUT_SECS, SEC_RATE_LIMIT_RPS,
    SOCIAL_RATE_LIMIT_RPS, WIKI_MAX_CONCURRENT_REQUESTS, WIKI_RATE_LIMIT_RPS,
};
use crate::db::Db;
use crate::error::{CvcError, Result};

pub use text::{
    MACRO_HEADLINE_JACCARD_THRESHOLD, candidate_matches_query, canonicalize_news_url,
    clean_snippet, decode_html_entities, deduplicate_headlines, deduplicate_macro_headlines,
    extract_news_catalyst_queries, headline_matches_ticker, is_duplicate_headline,
    normalize_headline_tokens, strip_html_tags, token_overlap,
};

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
    #[must_use]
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
    pub(crate) fred_limiter: Arc<DirectLimiter>,
    pub(crate) finra_limiter: Arc<DirectLimiter>,
    pub(crate) finnhub_limiter: Arc<DirectLimiter>,
    pub(crate) finnhub_sem: Arc<Semaphore>,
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
            fred_limiter: rate_limiter(FRED_RATE_LIMIT_RPS, Quota::per_second)?,
            finra_limiter: rate_limiter(FINRA_RATE_LIMIT_RPS, Quota::per_second)?,
            finnhub_limiter: rate_limiter(FINNHUB_RATE_LIMIT_RPM, Quota::per_minute)?,
            finnhub_sem: Arc::new(Semaphore::new(1)),
        })
    }

    pub(crate) async fn cache_get(
        &self,
        db: &Db,
        key: &str,
        ignore_expiry: bool,
    ) -> Result<Option<crate::db::cache::CachedHttpBody>> {
        db.cache_get(key, ignore_expiry).await
    }

    pub(crate) async fn cache_put(
        &self,
        db: &Db,
        key: &str,
        body_text: &str,
        ttl_secs: i64,
    ) -> Result<()> {
        db.cache_put(key, body_text, ttl_secs).await
    }

    pub async fn cached_get<T, F>(
        &self,
        db: &Db,
        client: &Client,
        limiter: Option<&DirectLimiter>,
        spec: FetchSpec<'_>,
        parser: F,
    ) -> Result<(T, bool)>
    where
        F: Fn(&str) -> Result<T> + Copy,
    {
        if !spec.force_refresh
            && let Some(hit) = db.cache_get(spec.cache_key, false).await?
        {
            match parser(&hit.body_text) {
                Ok(parsed) => return Ok((parsed, true)),
                Err(e) => {
                    tracing::warn!(cache_key = spec.cache_key, error = %e, "refetching invalid cached response");
                }
            }
        }

        let mut attempts = 0u32;
        let response = self
            .fetch_text_inner(
                client,
                limiter,
                spec.source,
                spec.cache_key,
                spec.url,
                MAX_FETCH_RETRIES,
                false,
                &mut attempts,
            )
            .await;
        if spec.source == "finnhub" && attempts > 0 {
            let day = chrono::Utc::now().format("%Y-%m-%d").to_string();
            if let Err(e) = db
                .quota_increment_by("finnhub", &day, i64::from(attempts))
                .await
            {
                tracing::warn!(error = %e, "failed recording Finnhub quota usage");
            }
        }
        let body =
            response?.ok_or_else(|| CvcError::source(spec.source, "unexpected empty response"))?;
        let parsed = parser(&body)?;
        if validate_cache_body(spec.source, &body)? {
            db.cache_put(spec.cache_key, &body, spec.ttl_secs).await?;
        }
        Ok((parsed, false))
    }

    pub(crate) async fn fetch_text_once(
        &self,
        client: &Client,
        limiter: Option<&DirectLimiter>,
        source: &str,
        url: &str,
    ) -> Result<String> {
        let mut attempts = 0u32;
        self.fetch_text_inner(client, limiter, source, url, url, 0, false, &mut attempts)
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
        let mut attempts = 0u32;
        self.fetch_text_inner(
            client,
            limiter,
            source,
            retry_key,
            url,
            MAX_FETCH_RETRIES,
            true,
            &mut attempts,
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
        attempts: &mut u32,
    ) -> Result<Option<String>> {
        let mut retry_attempt = 0;
        'request: loop {
            if let Some(rl) = limiter {
                rl.until_ready().await;
            }
            *attempts = attempts.saturating_add(1);

            let mut resp = match client.get(url).send().await {
                Ok(resp) => resp,
                Err(e) if retry_attempt < max_retries && is_transient_http_error(&e) => {
                    tokio::time::sleep(jittered_backoff(retry_key, retry_attempt)).await;
                    retry_attempt += 1;
                    continue;
                }
                Err(e) => {
                    return Err(CvcError::source(
                        source,
                        format!("request failed: {}", e.without_url()),
                    ));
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
                            format!("failed reading body: {}", e.without_url()),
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
            obj.get("error").is_some_and(is_nonempty_error_value)
                || obj.get("errors").is_some_and(is_nonempty_error_value)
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

fn is_nonempty_error_value(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Null | serde_json::Value::Bool(false) => false,
        serde_json::Value::String(s) => !s.trim().is_empty(),
        serde_json::Value::Array(a) => !a.is_empty(),
        serde_json::Value::Object(m) => !m.is_empty(),
        _ => true,
    }
}

pub(crate) async fn collect_macro_category_markets<F, Fut>(
    source_name: &str,
    fetch: F,
) -> Result<Vec<polymarket::PredictionMarketCandidate>>
where
    F: Fn(&'static str) -> Fut,
    Fut: std::future::Future<Output = Result<Vec<polymarket::PredictionMarketCandidate>>>,
{
    let results = futures::future::join_all(polymarket::MACRO_MARKET_CATEGORIES.iter().map(
        |(category, query)| async {
            let res = fetch(query).await;
            (*category, res)
        },
    ))
    .await;

    let mut out = Vec::new();
    let mut any_ok = false;
    let mut last_error = None;
    let now_ts = chrono::Utc::now().timestamp();
    for (category, result) in results {
        match result {
            Ok(mut items) => {
                any_ok = true;
                items.retain(|item| {
                    polymarket::macro_category_matches(item, category)
                        && polymarket::is_high_signal_macro_market(item, now_ts)
                });
                for item in &mut items {
                    item.matched_query = Some(category.to_string());
                }
                items.sort_by(|a, b| {
                    b.volume_usd
                        .unwrap_or(0.0)
                        .partial_cmp(&a.volume_usd.unwrap_or(0.0))
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| a.external_id.cmp(&b.external_id))
                });
                let cap = if category == "Rates" {
                    polymarket::MACRO_MARKETS_PER_CATEGORY * 4
                } else {
                    polymarket::MACRO_MARKETS_PER_CATEGORY * 2
                };
                items.truncate(cap);
                out.extend(items);
            }
            Err(e) => {
                tracing::warn!(source = source_name, error = %e, "macro category search failed");
                last_error = Some(e);
            }
        }
    }
    if any_ok {
        Ok(out)
    } else {
        Err(last_error
            .unwrap_or_else(|| CvcError::source(source_name, "all macro category searches failed")))
    }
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
        assert!(!validate_cache_body("test", "{\"errors\":[\"bad\"]}").unwrap());
        assert!(validate_cache_body("test", "{\"error\":null,\"data\":[]}").unwrap());
        assert!(validate_cache_body("test", "{\"errors\":[],\"data\":[]}").unwrap());
        assert!(validate_cache_body("test", "{\"error\":false,\"ok\":true}").unwrap());
        assert!(!validate_cache_body("test", "{\"message\":\"bad\"}").unwrap());
        assert!(validate_cache_body("test", "{broken").is_err());
        assert!(validate_cache_body("test", "<rss><channel></rss>").is_err());
        assert!(validate_cache_body("test", "{\"ok\":true}").unwrap());
        assert!(validate_cache_body("test", "plain body").unwrap());
    }

    #[tokio::test]
    async fn cached_get_counts_retry_attempts_and_redacts_query_secrets_on_error() {
        let cfg = AppConfig::default();
        let clients = SourceClients::new(&cfg).unwrap();
        let http = Client::builder().no_proxy().build().unwrap();
        let db = Db::open_in_memory().await.unwrap();

        let (url, handle) = serve_responses(vec![
            ("500 Internal Server Error", "err"),
            ("200 OK", "{\"ok\":true}"),
        ]);
        let (body, from_cache) = clients
            .cached_get(
                &db,
                &http,
                None,
                FetchSpec::new("finnhub", "test:quota:retry", &url, 60, false),
                |b| Ok(b.to_string()),
            )
            .await
            .unwrap();
        assert!(!from_cache);
        assert_eq!(body, "{\"ok\":true}");
        assert_eq!(handle.join().unwrap(), 2);

        let quotas = db.quota_list().await.unwrap();
        assert_eq!(quotas.len(), 1);
        assert_eq!(quotas[0].0, "finnhub");
        assert_eq!(quotas[0].2, 2);

        // Request to an invalid host with an API key query param must never expose the secret.
        let err = clients
            .fetch_text_once(
                &http,
                None,
                "fred",
                "http://127.0.0.1:1/series?api_key=TOP_SECRET_FRED_KEY",
            )
            .await
            .unwrap_err();
        assert!(!err.to_string().contains("TOP_SECRET_FRED_KEY"));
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
