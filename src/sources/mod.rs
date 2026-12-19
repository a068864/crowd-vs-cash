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
pub mod yahoo_prices;

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use governor::clock::DefaultClock;
use governor::state::{InMemoryState, NotKeyed};
use governor::{Quota, RateLimiter};
use reqwest::Client;
use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER, USER_AGENT};
use serde::Deserialize;
use serde::de::{DeserializeOwned, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use tokio::sync::{Semaphore, watch};

use crate::config::{
    AppConfig, CFTC_RATE_LIMIT_RPS, DEFAULT_HTTP_TIMEOUT_SECS, FINNHUB_RATE_LIMIT_RPM,
    FINRA_RATE_LIMIT_RPS, FRED_RATE_LIMIT_RPS, KALSHI_RATE_LIMIT_RPS, MAX_FETCH_RETRIES,
    MAX_RETRY_AFTER_SECS, POLYMARKET_RATE_LIMIT_RPS, SEC_HTTP_TIMEOUT_SECS, SEC_RATE_LIMIT_RPS,
    SOCIAL_RATE_LIMIT_RPS, WIKI_MAX_CONCURRENT_REQUESTS, WIKI_RATE_LIMIT_RPS,
};
use crate::db::Db;
use crate::error::{CvcError, Result};

pub(crate) use text::{match_html_entity, scrub_terminal_controls};
pub use text::{
    HEADLINE_DISPLAY_JACCARD_THRESHOLD, HEADLINE_DISPLAY_MIN_TOKENS,
    MACRO_HEADLINE_JACCARD_THRESHOLD, candidate_matches_query, canonicalize_news_url,
    clean_prose_excerpt, clean_prose_excerpt_checked, clean_snippet, decode_html_entities,
    deduplicate_headlines, deduplicate_macro_headlines, extract_news_catalyst_queries,
    headline_matches_ticker, is_duplicate_headline, normalize_headline_tokens, strip_html_tags,
    token_overlap,
};

pub type DirectLimiter = RateLimiter<NotKeyed, InMemoryState, DefaultClock>;

const MAX_HTTP_RESPONSE_BYTES: usize = 50 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(crate) enum HttpProfile {
    Default,
    Sec,
    Wiki,
    Finnhub,
}

type InflightResult = std::result::Result<Arc<String>, String>;
type InflightMap = Arc<Mutex<HashMap<String, watch::Receiver<Option<InflightResult>>>>>;

struct InflightLeader {
    map: InflightMap,
    key: String,
    tx: Option<watch::Sender<Option<InflightResult>>>,
}

impl InflightLeader {
    fn finish(mut self, outcome: InflightResult) {
        if let Ok(mut guard) = self.map.lock() {
            guard.remove(&self.key);
        }
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Some(outcome));
        }
    }
}

impl Drop for InflightLeader {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            if let Ok(mut guard) = self.map.lock() {
                guard.remove(&self.key);
            }
            drop(tx);
        }
    }
}

#[derive(Debug)]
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
    pub http: Client,
    sec_ua: HeaderValue,
    wiki_ua: HeaderValue,
    pub(crate) finnhub_token: Option<HeaderValue>,
    url_rewrites: Vec<(String, String)>,
    max_fetch_retries: u32,
    inflight: InflightMap,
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

impl std::fmt::Debug for SourceClients {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourceClients")
            .field("http", &self.http)
            .field("sec_ua", &self.sec_ua)
            .field("wiki_ua", &self.wiki_ua)
            .field(
                "finnhub_token",
                &self.finnhub_token.as_ref().map(|_| "<redacted>"),
            )
            .field("url_rewrites", &self.url_rewrites)
            .field("max_fetch_retries", &self.max_fetch_retries)
            .finish_non_exhaustive()
    }
}

impl SourceClients {
    pub fn new(cfg: &AppConfig) -> Result<Self> {
        let http = Client::builder()
            .user_agent(&cfg.default_user_agent)
            .timeout(Duration::from_secs(DEFAULT_HTTP_TIMEOUT_SECS))
            .build()?;
        let sec_ua = HeaderValue::from_str(cfg.sec_user_agent.trim())
            .map_err(|e| CvcError::InvalidArg(format!("invalid SEC_USER_AGENT header: {e}")))?;
        let wiki_ua = HeaderValue::from_str(cfg.wiki_user_agent.trim())
            .map_err(|e| CvcError::InvalidArg(format!("invalid WIKI_USER_AGENT header: {e}")))?;

        let finnhub_token = if let Some(api_key) = &cfg.finnhub_api_key {
            let mut val = HeaderValue::from_str(api_key.trim()).map_err(|e| {
                CvcError::InvalidArg(format!("invalid FINNHUB_API_KEY header value: {e}"))
            })?;
            val.set_sensitive(true);
            Some(val)
        } else {
            None
        };

        Ok(Self {
            http,
            sec_ua,
            wiki_ua,
            finnhub_token,
            url_rewrites: cfg.url_rewrites.clone(),
            max_fetch_retries: cfg.retry_max_attempts.unwrap_or(MAX_FETCH_RETRIES),
            inflight: Arc::new(Mutex::new(HashMap::new())),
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

    pub(crate) fn has_finnhub(&self) -> bool {
        self.finnhub_token.is_some()
    }

    fn rewrite_url(&self, url: &str) -> String {
        for (from, to) in &self.url_rewrites {
            if let Some(rest) = url.strip_prefix(from.as_str()) {
                return format!("{to}{rest}");
            }
        }
        url.to_string()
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
        self.cached_get_inner(db, client, HttpProfile::Default, limiter, spec, parser)
            .await
    }

    pub(crate) async fn get_cached<T, F>(
        &self,
        db: &Db,
        profile: HttpProfile,
        limiter: Option<&DirectLimiter>,
        spec: FetchSpec<'_>,
        parser: F,
    ) -> Result<T>
    where
        F: Fn(&str) -> Result<T> + Copy,
    {
        let (parsed, _) = self
            .cached_get_inner(db, &self.http, profile, limiter, spec, parser)
            .await?;
        Ok(parsed)
    }

    pub(crate) async fn get_cached_default<T, F>(
        &self,
        db: &Db,
        limiter: Option<&DirectLimiter>,
        spec: FetchSpec<'_>,
        parser: F,
    ) -> Result<T>
    where
        F: Fn(&str) -> Result<T> + Copy,
    {
        self.get_cached(db, HttpProfile::Default, limiter, spec, parser)
            .await
    }

    pub(crate) async fn get_cached_text(
        &self,
        db: &Db,
        profile: HttpProfile,
        limiter: Option<&DirectLimiter>,
        spec: FetchSpec<'_>,
    ) -> Result<String> {
        self.get_cached(db, profile, limiter, spec, |body| Ok(body.to_string()))
            .await
    }

    /// Reads from cache first (unless `force_refresh`), else tries `primary.url` and falls
    /// back to `alt_url` on non-DB errors, persisting valid responses under `primary.cache_key`.
    pub(crate) async fn get_cached_with_fallback<T, F>(
        &self,
        db: &Db,
        profile: HttpProfile,
        limiter: Option<&DirectLimiter>,
        primary: FetchSpec<'_>,
        alt_url: &str,
        parser: F,
    ) -> Result<T>
    where
        F: Fn(&str) -> Result<T> + Copy,
    {
        let (source, cache_key, ttl_secs, force_refresh) = (
            primary.source,
            primary.cache_key,
            primary.ttl_secs,
            primary.force_refresh,
        );
        match self
            .cached_get_inner(db, &self.http, profile, limiter, primary, parser)
            .await
        {
            Ok((parsed, _)) => Ok(parsed),
            Err(e @ CvcError::Db(_)) => Err(e),
            Err(primary_err) => {
                tracing::debug!(
                    cache_key,
                    error = %primary_err,
                    "{source} primary host failed; trying fallback host"
                );
                let alt_spec = FetchSpec::new(source, cache_key, alt_url, ttl_secs, force_refresh);
                let (parsed, _) = self
                    .fetch_and_cache_singleflight(
                        db,
                        &self.http,
                        profile,
                        limiter,
                        &alt_spec,
                        parser,
                    )
                    .await?;
                Ok(parsed)
            }
        }
    }

    async fn cached_get_inner<T, F>(
        &self,
        db: &Db,
        client: &Client,
        profile: HttpProfile,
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

        let parsed = self
            .fetch_and_cache_singleflight(db, client, profile, limiter, &spec, parser)
            .await?;
        Ok((parsed.0, false))
    }

    async fn fetch_and_cache_singleflight<T, F>(
        &self,
        db: &Db,
        client: &Client,
        profile: HttpProfile,
        limiter: Option<&DirectLimiter>,
        spec: &FetchSpec<'_>,
        parser: F,
    ) -> Result<(T, bool)>
    where
        F: Fn(&str) -> Result<T> + Copy,
    {
        let (leader, rx_opt) = if let Ok(mut guard) = self.inflight.lock() {
            if let Some(rx) = guard.get(spec.cache_key) {
                (None, Some(rx.clone()))
            } else {
                let (tx, rx) = watch::channel(None);
                guard.insert(spec.cache_key.to_string(), rx);
                (
                    Some(InflightLeader {
                        map: Arc::clone(&self.inflight),
                        key: spec.cache_key.to_string(),
                        tx: Some(tx),
                    }),
                    None,
                )
            }
        } else {
            (None, None)
        };

        if let Some(mut rx) = rx_opt {
            loop {
                if let Some(outcome) = rx.borrow().as_ref() {
                    return match outcome {
                        Ok(body) => Ok((parser(body)?, false)),
                        Err(msg) => Err(CvcError::source(spec.source, msg.clone())),
                    };
                }
                if rx.changed().await.is_err() {
                    break;
                }
            }
        }

        let outcome: Result<(T, Arc<String>)> = async {
            let mut attempts = 0u32;
            let response = self
                .fetch_text_inner(
                    client,
                    profile,
                    limiter,
                    spec.source,
                    spec.cache_key,
                    spec.url,
                    self.max_fetch_retries,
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
            let body = match response {
                Ok(Some(body)) => body,
                Ok(None) => return Err(CvcError::source(spec.source, "unexpected empty response")),
                Err(err) => return Err(err),
            };
            let parsed = parser(&body)?;
            let shared = Arc::new(body);
            if validate_cache_body(spec.source, &shared)? {
                db.cache_put(spec.cache_key, &shared, spec.ttl_secs).await?;
            }
            Ok((parsed, shared))
        }
        .await;

        match outcome {
            Ok((parsed, shared)) => {
                if let Some(l) = leader {
                    l.finish(Ok(shared));
                }
                Ok((parsed, false))
            }
            Err(err) => {
                if let Some(l) = leader {
                    l.finish(Err(inflight_err_msg(&err)));
                }
                Err(err)
            }
        }
    }

    pub(crate) async fn fetch_text_once(
        &self,
        profile: HttpProfile,
        limiter: Option<&DirectLimiter>,
        source: &str,
        url: &str,
    ) -> Result<String> {
        let mut attempts = 0u32;
        self.fetch_text_inner(
            &self.http,
            profile,
            limiter,
            source,
            url,
            url,
            0,
            false,
            &mut attempts,
        )
        .await?
        .ok_or_else(|| CvcError::source(source, "unexpected empty response"))
    }

    pub(crate) async fn fetch_optional_text_with_retry(
        &self,
        profile: HttpProfile,
        limiter: Option<&DirectLimiter>,
        source: &str,
        retry_key: &str,
        url: &str,
    ) -> Result<Option<String>> {
        let mut attempts = 0u32;
        self.fetch_text_inner(
            &self.http,
            profile,
            limiter,
            source,
            retry_key,
            url,
            self.max_fetch_retries,
            true,
            &mut attempts,
        )
        .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal HTTP retry/rate-limit loop parameterized across all profiles and attempt counters"
    )]
    async fn fetch_text_inner(
        &self,
        client: &Client,
        profile: HttpProfile,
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

            let effective_url = self.rewrite_url(url);
            let mut req = client.get(&effective_url);
            match profile {
                HttpProfile::Default => {}
                HttpProfile::Sec => {
                    req = req
                        .header(USER_AGENT, &self.sec_ua)
                        .timeout(Duration::from_secs(SEC_HTTP_TIMEOUT_SECS));
                }
                HttpProfile::Wiki => {
                    req = req.header(USER_AGENT, &self.wiki_ua);
                }
                HttpProfile::Finnhub => {
                    if let Some(tok) = &self.finnhub_token {
                        req = req.header("x-finnhub-token", tok);
                    }
                }
            }

            let mut resp = match req.send().await {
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
                let delay = if status.as_u16() == 429 || status.as_u16() == 503 {
                    retry_after_delay(resp.headers())
                        .unwrap_or_else(|| jittered_backoff(retry_key, retry_attempt))
                } else {
                    jittered_backoff(retry_key, retry_attempt)
                };
                drop(resp);
                tokio::time::sleep(delay).await;
                retry_attempt += 1;
                continue;
            }

            if treat_not_found_as_none
                && (status.as_u16() == 404
                    || (status.as_u16() == 403 && !matches!(profile, HttpProfile::Sec)))
            {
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
        let check: CacheJsonCheck = parse_source_json(source, "response JSON", body)?;
        return Ok(!check.error_only);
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

struct CacheJsonCheck {
    error_only: bool,
}

impl<'de> Deserialize<'de> for CacheJsonCheck {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct RootVisitor;
        impl<'de> Visitor<'de> for RootVisitor {
            type Value = CacheJsonCheck;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("JSON value")
            }
            fn visit_bool<E>(self, _: bool) -> std::result::Result<Self::Value, E> {
                Ok(CacheJsonCheck { error_only: false })
            }
            fn visit_i64<E>(self, _: i64) -> std::result::Result<Self::Value, E> {
                Ok(CacheJsonCheck { error_only: false })
            }
            fn visit_u64<E>(self, _: u64) -> std::result::Result<Self::Value, E> {
                Ok(CacheJsonCheck { error_only: false })
            }
            fn visit_f64<E>(self, _: f64) -> std::result::Result<Self::Value, E> {
                Ok(CacheJsonCheck { error_only: false })
            }
            fn visit_str<E>(self, _: &str) -> std::result::Result<Self::Value, E> {
                Ok(CacheJsonCheck { error_only: false })
            }
            fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
                Ok(CacheJsonCheck { error_only: false })
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(CacheJsonCheck { error_only: false })
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let (mut key_count, mut saw_message, mut has_error) = (0usize, false, false);
                while let Some(key) = map.next_key::<Cow<'de, str>>()? {
                    key_count += 1;
                    if key == "error" || key == "errors" {
                        has_error |= map.next_value::<NonEmptyError>()?.0;
                    } else {
                        saw_message |= key == "message";
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(CacheJsonCheck {
                    error_only: has_error || (key_count == 1 && saw_message),
                })
            }
        }
        deserializer.deserialize_any(RootVisitor)
    }
}

struct NonEmptyError(bool);

impl<'de> Deserialize<'de> for NonEmptyError {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct ValVisitor;
        impl<'de> Visitor<'de> for ValVisitor {
            type Value = NonEmptyError;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any JSON error value")
            }
            fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
                Ok(NonEmptyError(false))
            }
            fn visit_none<E>(self) -> std::result::Result<Self::Value, E> {
                Ok(NonEmptyError(false))
            }
            fn visit_some<D2: Deserializer<'de>>(
                self,
                d: D2,
            ) -> std::result::Result<Self::Value, D2::Error> {
                Deserialize::deserialize(d)
            }
            fn visit_bool<E>(self, v: bool) -> std::result::Result<Self::Value, E> {
                Ok(NonEmptyError(v))
            }
            fn visit_i64<E>(self, _: i64) -> std::result::Result<Self::Value, E> {
                Ok(NonEmptyError(true))
            }
            fn visit_u64<E>(self, _: u64) -> std::result::Result<Self::Value, E> {
                Ok(NonEmptyError(true))
            }
            fn visit_f64<E>(self, _: f64) -> std::result::Result<Self::Value, E> {
                Ok(NonEmptyError(true))
            }
            fn visit_str<E>(self, v: &str) -> std::result::Result<Self::Value, E> {
                Ok(NonEmptyError(!v.trim().is_empty()))
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut non_empty = false;
                while seq.next_element::<IgnoredAny>()?.is_some() {
                    non_empty = true;
                }
                Ok(NonEmptyError(non_empty))
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut non_empty = false;
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {
                    non_empty = true;
                }
                Ok(NonEmptyError(non_empty))
            }
        }
        deserializer.deserialize_any(ValVisitor)
    }
}

pub(crate) fn sort_candidates_by_volume_desc(items: &mut [polymarket::PredictionMarketCandidate]) {
    items.sort_by(|a, b| {
        b.volume_usd
            .unwrap_or(0.0)
            .total_cmp(&a.volume_usd.unwrap_or(0.0))
            .then_with(|| a.external_id.cmp(&b.external_id))
    });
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
                        && polymarket::is_high_signal_macro_market_without_geo(item, now_ts)
                });
                for item in &mut items {
                    item.matched_query = Some(category.to_string());
                }
                sort_candidates_by_volume_desc(&mut items);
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

fn parse_str_ignoring_commas<T>(s: &str, parse: impl FnOnce(&str) -> Option<T>) -> Option<T> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.contains(',') {
        return parse(trimmed);
    }
    let clean: String = trimmed.chars().filter(|c| *c != ',').collect();
    parse(&clean)
}

#[derive(Deserialize)]
#[serde(untagged)]
enum FlexScalar<'a> {
    Int(i64),
    Uint(u64),
    Float(f64),
    Str(#[serde(borrow)] Cow<'a, str>),
    Other(IgnoredAny),
}

pub(crate) fn deserialize_opt_f64<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<f64>, D::Error> {
    Ok(
        match Option::<FlexScalar<'de>>::deserialize(deserializer)? {
            Some(FlexScalar::Int(v)) => Some(v as f64),
            Some(FlexScalar::Uint(v)) => Some(v as f64),
            Some(FlexScalar::Float(v)) => v.is_finite().then_some(v),
            Some(FlexScalar::Str(s)) => {
                parse_str_ignoring_commas(&s, |t| t.parse::<f64>().ok().filter(|v| v.is_finite()))
            }
            Some(FlexScalar::Other(_)) | None => None,
        },
    )
}

pub(crate) fn deserialize_opt_i64<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<i64>, D::Error> {
    Ok(
        match Option::<FlexScalar<'de>>::deserialize(deserializer)? {
            Some(FlexScalar::Int(v)) => Some(v),
            Some(FlexScalar::Uint(v)) => i64::try_from(v).ok(),
            Some(FlexScalar::Float(v)) => {
                let r = v.round();
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "value is explicitly range-checked within i64 bounds"
                )]
                (r.is_finite() && r >= i64::MIN as f64 && r < 9_223_372_036_854_775_808.0)
                    .then_some(r as i64)
            }
            Some(FlexScalar::Str(s)) => parse_str_ignoring_commas(&s, |t| t.parse::<i64>().ok()),
            Some(FlexScalar::Other(_)) | None => None,
        },
    )
}

pub(crate) fn evidence_id(source: &str, unique_key: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(source.as_bytes());
    hasher.update(b"::");
    hasher.update(unique_key.as_bytes());
    hasher.finalize().to_hex()[..24].to_string()
}

fn inflight_err_msg(err: &CvcError) -> String {
    match err {
        CvcError::Source { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

/// Splits a single-letter share-class ticker (`BRK-B`, or `BRK.B` when `allow_dot` is true)
/// into `(base, class_letter)`.
pub(crate) fn split_share_class(symbol: &str, allow_dot: bool) -> Option<(&str, &str)> {
    let (base, cls) = symbol
        .split_once('-')
        .or_else(|| allow_dot.then(|| symbol.split_once('.')).flatten())?;
    (!base.is_empty() && cls.len() == 1 && cls.chars().all(|c| c.is_ascii_alphabetic()))
        .then_some((base, cls))
}

pub(crate) fn nearest_prob_in_window(
    pts: &[(i64, f64)],
    target_ts: i64,
    tolerance_secs: i64,
) -> Option<f64> {
    let max_diff = u64::try_from(tolerance_secs).unwrap_or(0);
    pts.iter()
        .filter(|(_, price)| price.is_finite())
        .min_by_key(|(ts, _)| ts.abs_diff(target_ts))
        .filter(|(ts, _)| ts.abs_diff(target_ts) <= max_diff)
        .map(|(_, price)| *price)
}

pub(crate) fn compute_prob_history_deltas(
    pts: &[(i64, f64)],
    current_ref: f64,
    now_sec: i64,
) -> (Option<f64>, Option<f64>, Option<f64>) {
    let d1 = nearest_prob_in_window(pts, now_sec - 86_400, 12 * 3_600).map(|old| current_ref - old);
    let d7 =
        nearest_prob_in_window(pts, now_sec - 7 * 86_400, 3 * 86_400).map(|old| current_ref - old);
    let d14 = nearest_prob_in_window(pts, now_sec - 14 * 86_400, 3 * 86_400)
        .map(|old| current_ref - old);
    (d1, d7, d14)
}

#[cfg(test)]
pub(crate) fn serve_http_responses(
    responses: Vec<(&'static str, &'static str)>,
) -> (String, std::thread::JoinHandle<Vec<String>>) {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let mut paths = Vec::with_capacity(responses.len());
        for (status, body) in responses {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0_u8; 2048];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .unwrap_or("")
                .to_string();
            paths.push(path);
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        paths
    });
    (format!("http://{addr}"), handle)
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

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
        let mut clients = SourceClients::new(&cfg).unwrap();
        clients.http = Client::builder().no_proxy().build().unwrap();
        let db = Db::open_in_memory().await.unwrap();

        let (base_url, handle) = serve_http_responses(vec![
            ("500 Internal Server Error", "err"),
            ("200 OK", "{\"ok\":true}"),
        ]);
        let url = format!("{base_url}/test");
        let (body, from_cache) = clients
            .cached_get(
                &db,
                &clients.http,
                None,
                FetchSpec::new("finnhub", "test:quota:retry", &url, 60, false),
                |b| Ok(b.to_string()),
            )
            .await
            .unwrap();
        assert!(!from_cache);
        assert_eq!(body, "{\"ok\":true}");
        assert_eq!(handle.join().unwrap().len(), 2);

        let quotas = db.quota_list().await.unwrap();
        assert_eq!(quotas.len(), 1);
        assert_eq!(quotas[0].0, "finnhub");
        assert_eq!(quotas[0].2, 2);

        // Request to an invalid host with an API key query param must never expose the secret.
        let err = clients
            .fetch_text_once(
                HttpProfile::Default,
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
        let mut clients = SourceClients::new(&cfg).unwrap();
        clients.http = Client::builder().no_proxy().build().unwrap();

        let (base_url, handle) = serve_http_responses(vec![
            ("404 Not Found", "missing"),
            ("403 Forbidden", "denied"),
            ("500 Internal Server Error", "err"),
            ("200 OK", "ok-body"),
        ]);
        let url = format!("{base_url}/test");

        assert_eq!(
            clients
                .fetch_optional_text_with_retry(HttpProfile::Default, None, "finra", "k404", &url)
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            clients
                .fetch_optional_text_with_retry(HttpProfile::Default, None, "finra", "k403", &url)
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            clients
                .fetch_optional_text_with_retry(HttpProfile::Default, None, "finra", "k500", &url)
                .await
                .unwrap()
                .as_deref(),
            Some("ok-body")
        );
        assert_eq!(handle.join().unwrap().len(), 4);

        let (sec_base_url, sec_handle) = serve_http_responses(vec![
            ("404 Not Found", "missing"),
            ("403 Forbidden", "denied"),
        ]);
        let sec_url = format!("{sec_base_url}/test");
        assert_eq!(
            clients
                .fetch_optional_text_with_retry(
                    HttpProfile::Sec,
                    None,
                    "edgar_filing_text",
                    "sec404",
                    &sec_url
                )
                .await
                .unwrap(),
            None
        );
        let sec_err = clients
            .fetch_optional_text_with_retry(
                HttpProfile::Sec,
                None,
                "edgar_filing_text",
                "sec403",
                &sec_url,
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(sec_err.contains("HTTP 403"), "{sec_err}");
        assert_eq!(sec_handle.join().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn http_profiles_send_expected_headers_and_singleflight_dedups_concurrent_gets() {
        let cfg = AppConfig {
            sec_user_agent: "CustomSecAgent/1.0 test@example.com".to_string(),
            finnhub_api_key: Some("fh-secret-123".to_string()),
            ..AppConfig::default()
        };
        let mut clients = SourceClients::new(&cfg).unwrap();
        clients.http = Client::builder().no_proxy().build().unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let mut captured = Vec::new();
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0_u8; 2048];
                let n = stream.read(&mut buf).unwrap();
                captured.push(String::from_utf8_lossy(&buf[..n]).to_lowercase());
                let body = "{\"ok\":true}";
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
            captured
        });
        let db = Db::open_in_memory().await.unwrap();
        let url_sec = format!("http://{addr}/sec");
        let url_fh = format!("http://{addr}/fh");
        clients
            .get_cached_text(
                &db,
                HttpProfile::Sec,
                None,
                FetchSpec::new("edgar", "k:sec:hdr", &url_sec, 60, true),
            )
            .await
            .unwrap();
        clients
            .get_cached_text(
                &db,
                HttpProfile::Finnhub,
                None,
                FetchSpec::new("finnhub", "k:fh:hdr", &url_fh, 60, true),
            )
            .await
            .unwrap();
        let reqs = handle.join().unwrap();
        assert!(reqs[0].contains("user-agent: customsecagent/1.0 test@example.com"));
        assert!(reqs[1].contains("x-finnhub-token: fh-secret-123"));

        let (sf_base_url, sf_handle) = serve_http_responses(vec![("200 OK", "{\"ok\":true}")]);
        let sf_url = format!("{sf_base_url}/test");
        let (r1, r2) = tokio::join!(
            clients.get_cached_text(
                &db,
                HttpProfile::Default,
                None,
                FetchSpec::new("edgar", "k:sf", &sf_url, 60, false)
            ),
            clients.get_cached_text(
                &db,
                HttpProfile::Default,
                None,
                FetchSpec::new("edgar", "k:sf", &sf_url, 60, false)
            ),
        );
        assert_eq!(r1.unwrap(), "{\"ok\":true}");
        assert_eq!(r2.unwrap(), "{\"ok\":true}");
        assert_eq!(sf_handle.join().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn singleflight_follower_preserves_http_status_without_double_wrapping() {
        let cfg = AppConfig {
            retry_max_attempts: Some(0),
            ..AppConfig::default()
        };
        let mut clients = SourceClients::new(&cfg).unwrap();
        clients.http = Client::builder().no_proxy().build().unwrap();
        let db = Db::open_in_memory().await.unwrap();

        let (base_url, handle) =
            serve_http_responses(vec![("429 Too Many Requests", "rate limited")]);
        let url = format!("{base_url}/test");
        let (r1, r2) = tokio::join!(
            clients.get_cached_text(
                &db,
                HttpProfile::Default,
                None,
                FetchSpec::new("edgar", "k:sf:429", &url, 60, false)
            ),
            clients.get_cached_text(
                &db,
                HttpProfile::Default,
                None,
                FetchSpec::new("edgar", "k:sf:429", &url, 60, false)
            ),
        );
        for res in [r1, r2] {
            let err = res.unwrap_err();
            let CvcError::Source { ref message, .. } = err else {
                panic!("expected Source error, got {err}");
            };
            assert_eq!(
                crate::error::source_http_status(message),
                Some(429),
                "{message}"
            );
        }
        assert_eq!(handle.join().unwrap().len(), 1);
    }
}
