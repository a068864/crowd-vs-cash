use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use chrono::Utc;
use futures::future::join_all;
use serde::{Deserialize, Serialize};

use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::polymarket::{MarketQuote, PredictionMarketCandidate};
use crate::sources::{candidate_matches_query, FetchSpec, SourceClients};

const KALSHI_PRIMARY: &str = "https://api.elections.kalshi.com/trade-api/v2";
const KALSHI_ALT: &str = "https://external-api.kalshi.com/trade-api/v2";
const TTL_SEARCH_SECS: i64 = 10 * 60;
const TTL_QUOTE_SECS: i64 = 15 * 60;
const TTL_SERIES_CATALOG_SECS: i64 = 6 * 3600;
const SERIES_CATALOG_CACHE_KEY: &str = "kalshi:series_catalog:v1";
const SERIES_CATALOG_CATEGORIES: &[&str] = &[
    "Companies",
    "Financials",
    "Economics",
    "Science and Technology",
];
const MAX_SERIES_TO_FETCH: usize = 8;

static SERIES_CATALOG_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

#[derive(Debug, Deserialize)]
struct KalshiSeriesListResp {
    series: Option<Vec<KalshiSeriesRaw>>,
}

#[derive(Debug, Deserialize)]
struct KalshiSeriesRaw {
    ticker: String,
    title: Option<String>,
    tags: Option<Vec<String>>,
    volume: Option<f64>,
    volume_fp: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KalshiSeriesEntry {
    pub ticker: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct KalshiEventsResp {
    events: Option<Vec<KalshiEvent>>,
}

#[derive(Debug, Deserialize)]
struct KalshiEvent {
    event_ticker: Option<String>,
    series_ticker: Option<String>,
    title: Option<String>,
    markets: Option<Vec<KalshiMarket>>,
}

#[derive(Debug, Deserialize)]
struct KalshiMarketsResp {
    markets: Option<Vec<KalshiMarket>>,
}

#[derive(Debug, Deserialize)]
struct KalshiSingleMarketResp {
    market: Option<KalshiMarket>,
}

#[derive(Debug, Deserialize)]
struct KalshiMarket {
    ticker: String,
    event_ticker: Option<String>,
    title: Option<String>,
    subtitle: Option<String>,
    yes_sub_title: Option<String>,
    yes_bid: Option<f64>,
    yes_ask: Option<f64>,
    last_price: Option<f64>,
    yes_bid_dollars: Option<String>,
    yes_ask_dollars: Option<String>,
    last_price_dollars: Option<String>,
    volume: Option<f64>,
    volume_fp: Option<String>,
    close_time: Option<String>,
}

#[derive(Debug, Deserialize)]
struct KalshiCandlesticksResp {
    candlesticks: Option<Vec<KalshiCandlestick>>,
}

#[derive(Debug, Deserialize)]
struct KalshiCandlestick {
    end_period_ts: i64,
    price: Option<KalshiCandlePrice>,
}

#[derive(Debug, Deserialize)]
struct KalshiCandlePrice {
    close: Option<f64>,
    close_dollars: Option<String>,
}

/// Searches open Kalshi events/markets by keyword (or direct series prefix like `KXFED`).
pub async fn search_markets(
    clients: &SourceClients,
    db: &Db,
    query: &str,
    limit: usize,
) -> Result<Vec<PredictionMarketCandidate>> {
    let q_trim = query.trim();
    let q_upper = q_trim.to_uppercase();

    // If the user passed a Kalshi series prefix (e.g., KXFED, KXCPI), query it directly first
    if q_upper.starts_with("KX") && !q_upper.contains(' ') {
        let path = format!("/markets?series_ticker={q_upper}&status=open&limit=50");
        if let Ok(body) = kalshi_get(
            clients,
            db,
            &format!("kalshi:series:{q_upper}"),
            &path,
            TTL_SEARCH_SECS,
            false,
        )
        .await
            && let Ok(mut list) = parse_kalshi_markets_json(&body, "")
            && !list.is_empty()
        {
            list.sort_by(|a, b| {
                b.volume_usd
                    .unwrap_or(0.0)
                    .partial_cmp(&a.volume_usd.unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            list.truncate(limit);
            return Ok(list);
        }
    }

    // Query cached series catalog (Companies / Financials / Economics / Science & Tech)
    // and fetch open markets for the top matching series tickers.
    if let Ok(catalog) = load_series_catalog(clients, db).await {
        let matched_series = match_series_entries(&catalog, q_trim, MAX_SERIES_TO_FETCH);
        if !matched_series.is_empty() {
            let per_series_lists: Vec<Vec<PredictionMarketCandidate>> =
                join_all(matched_series.into_iter().map(|entry| async move {
                    let ticker = entry.ticker.to_uppercase();
                    let path = format!(
                        "/markets?series_ticker={}&status=open&limit=50",
                        urlencoding::encode(&ticker)
                    );
                    let Ok(body) = kalshi_get(
                        clients,
                        db,
                        &format!("kalshi:series:{ticker}"),
                        &path,
                        TTL_SEARCH_SECS,
                        false,
                    )
                    .await
                    else {
                        return Vec::new();
                    };
                    let Ok(mut mkts) = parse_kalshi_markets_json(&body, "") else {
                        return Vec::new();
                    };
                    sort_candidates_by_volume_desc(&mut mkts);
                    mkts
                }))
                .await
                .into_iter()
                .filter(|v| !v.is_empty())
                .collect();

            if !per_series_lists.is_empty() {
                let merged = merge_series_markets(per_series_lists, limit);
                if !merged.is_empty() {
                    return Ok(merged);
                }
            }
        }
    }

    // Fallback: fetch first page of open events/markets and filter locally
    // (covers categories outside the investment series catalog, e.g. politics/sports).
    let path = "/events?status=open&with_nested_markets=true&limit=100";
    let body = kalshi_get(clients, db, "kalshi:open_events", path, TTL_SEARCH_SECS, false).await?;
    let mut results = parse_kalshi_events_filtered(&body, q_trim)?;

    // Also probe open markets endpoint if event search had few hits
    if results.len() < limit {
        let mkt_path = "/markets?status=open&limit=200";
        if let Ok(m_body) = kalshi_get(
            clients,
            db,
            "kalshi:open_markets",
            mkt_path,
            TTL_SEARCH_SECS,
            false,
        )
        .await
            && let Ok(extra) = parse_kalshi_markets_json(&m_body, q_trim)
        {
            for item in extra {
                if !results.iter().any(|r| r.external_id == item.external_id) {
                    results.push(item);
                }
            }
        }
    }

    sort_candidates_by_volume_desc(&mut results);
    results.truncate(limit);
    Ok(results)
}

/// Fetches live quote and 24h/7d/14d probability shifts for a Kalshi market ticker.
/// Uses Unix **seconds** for candlesticks (`period_interval=1440`) as required by Kalshi.
pub async fn fetch_market_quote(
    clients: &SourceClients,
    db: &Db,
    market_ticker: &str,
    force_refresh: bool,
) -> Result<MarketQuote> {
    let encoded = urlencoding::encode(market_ticker.trim());
    let path = format!("/markets/{encoded}");
    let body = kalshi_get(
        clients,
        db,
        &format!("kalshi:mkt:{market_ticker}"),
        &path,
        TTL_QUOTE_SECS,
        force_refresh,
    )
    .await?;

    let resp: KalshiSingleMarketResp = serde_json::from_str(&body).map_err(|e| CvcError::Source {
        source_name: "kalshi".into(),
        message: format!("failed parsing market JSON: {e}"),
    })?;
    let mkt = resp.market.ok_or_else(|| CvcError::Source {
        source_name: "kalshi".into(),
        message: format!("market {market_ticker} missing in payload"),
    })?;

    let yes_prob = extract_kalshi_prob(&mkt).ok_or_else(|| CvcError::Source {
        source_name: "kalshi".into(),
        message: format!("no price fields on {market_ticker}"),
    })?;

    let spread = match (extract_bid(&mkt), extract_ask(&mkt)) {
        (Some(b), Some(a)) if a >= b => Some(a - b),
        _ => None,
    };

    // Fetch 20-day daily candlesticks (Unix seconds) if series_ticker can be inferred
    let series_ticker = mkt
        .event_ticker
        .as_deref()
        .and_then(|et| et.split('-').next())
        .or_else(|| market_ticker.split('-').next())
        .unwrap_or(market_ticker);

    let now_sec = Utc::now().timestamp();
    let start_sec = now_sec - 20 * 86_400;
    let candle_path = format!(
        "/series/{}/markets/{encoded}/candlesticks?period_interval=1440&start_ts={start_sec}&end_ts={now_sec}",
        urlencoding::encode(series_ticker)
    );

    let (delta_24h, delta_7d, delta_14d) = match kalshi_get(
        clients,
        db,
        &format!("kalshi:candles:{market_ticker}"),
        &candle_path,
        TTL_QUOTE_SECS,
        force_refresh,
    )
    .await
    {
        Ok(c_body) => parse_kalshi_candle_deltas(&c_body, yes_prob, now_sec),
        Err(e) => {
            tracing::warn!(market_ticker, error = %e, "Kalshi candlestick fetch failed");
            (None, None, None)
        }
    };

    Ok(MarketQuote {
        yes_prob,
        volume_usd: extract_kalshi_volume(&mkt),
        spread,
        delta_24h,
        delta_7d,
        delta_14d,
    })
}

async fn kalshi_get_raw(clients: &SourceClients, path: &str) -> Result<String> {
    let urls = [format!("{KALSHI_PRIMARY}{path}"), format!("{KALSHI_ALT}{path}")];
    let mut last_err: Option<CvcError> = None;

    for url in urls {
        clients.kalshi_limiter.until_ready().await;
        match clients.default_http.get(&url).send().await {
            Ok(resp) => {
                let status = resp.status();
                match resp.text().await {
                    Ok(body) if status.is_success() => return Ok(body),
                    Ok(body) => {
                        let preview: String = body.chars().take(160).collect();
                        last_err = Some(CvcError::Source {
                            source_name: "kalshi".into(),
                            message: format!("HTTP {}: {}", status.as_u16(), preview),
                        });
                    }
                    Err(e) => {
                        last_err = Some(CvcError::Source {
                            source_name: "kalshi".into(),
                            message: format!("failed reading body: {e}"),
                        });
                    }
                }
            }
            Err(e) => {
                last_err = Some(CvcError::Source {
                    source_name: "kalshi".into(),
                    message: format!("request failed: {e}"),
                });
            }
        }
    }

    Err(last_err.unwrap_or_else(|| CvcError::Source {
        source_name: "kalshi".into(),
        message: "kalshi request failed".into(),
    }))
}

async fn load_series_catalog(
    clients: &SourceClients,
    db: &Db,
) -> Result<Vec<KalshiSeriesEntry>> {
    if let Some(hit) = db.cache_get(SERIES_CATALOG_CACHE_KEY, false).await?
        && let Ok(entries) = serde_json::from_str::<Vec<KalshiSeriesEntry>>(&hit.body_text)
    {
        return Ok(entries);
    }

    let _guard = SERIES_CATALOG_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;

    // Double-check cache after acquiring lock so concurrent queries share one refresh.
    if let Some(hit) = db.cache_get(SERIES_CATALOG_CACHE_KEY, false).await?
        && let Ok(entries) = serde_json::from_str::<Vec<KalshiSeriesEntry>>(&hit.body_text)
    {
        return Ok(entries);
    }

    let fetched = join_all(SERIES_CATALOG_CATEGORIES.iter().map(|cat| async move {
        let path = format!(
            "/series?category={}&include_volume=true",
            urlencoding::encode(cat)
        );
        let body = kalshi_get_raw(clients, &path).await?;
        parse_kalshi_series_json(&body)
    }))
    .await;

    let mut dedup: BTreeMap<String, KalshiSeriesEntry> = BTreeMap::new();
    let mut any_ok = false;
    let mut last_err: Option<CvcError> = None;

    for res in fetched {
        match res {
            Ok(entries) => {
                any_ok = true;
                for entry in entries {
                    let key = entry.ticker.to_uppercase();
                    match dedup.get_mut(&key) {
                        Some(existing) => {
                            if entry.volume.unwrap_or(-1.0) > existing.volume.unwrap_or(-1.0) {
                                existing.volume = entry.volume;
                            }
                            if existing.title.is_empty() && !entry.title.is_empty() {
                                existing.title = entry.title;
                            }
                            for tag in entry.tags {
                                if !existing.tags.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
                                    existing.tags.push(tag);
                                }
                            }
                        }
                        None => {
                            dedup.insert(key, entry);
                        }
                    }
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "Kalshi series category fetch failed");
                last_err = Some(e);
            }
        }
    }

    if !any_ok {
        if let Some(stale) = db.cache_get(SERIES_CATALOG_CACHE_KEY, true).await?
            && let Ok(entries) = serde_json::from_str::<Vec<KalshiSeriesEntry>>(&stale.body_text)
        {
            return Ok(entries);
        }
        return Err(last_err.unwrap_or_else(|| CvcError::Source {
            source_name: "kalshi".into(),
            message: "failed loading Kalshi series catalog".into(),
        }));
    }

    let entries: Vec<KalshiSeriesEntry> = dedup.into_values().collect();
    if let Ok(serialized) = serde_json::to_string(&entries) {
        let _ = db
            .cache_put(SERIES_CATALOG_CACHE_KEY, &serialized, TTL_SERIES_CATALOG_SECS)
            .await;
    }
    Ok(entries)
}

pub fn parse_kalshi_series_json(body: &str) -> Result<Vec<KalshiSeriesEntry>> {
    let parsed: KalshiSeriesListResp = serde_json::from_str(body).map_err(|e| CvcError::Source {
        source_name: "kalshi".into(),
        message: format!("failed parsing series JSON: {e}"),
    })?;
    let mut out = Vec::new();
    for s in parsed.series.unwrap_or_default() {
        let ticker = s.ticker.trim().to_string();
        if ticker.is_empty() {
            continue;
        }
        let volume = s
            .volume
            .or_else(|| s.volume_fp.as_deref().and_then(|v| v.parse::<f64>().ok()))
            .filter(|v| v.is_finite());
        let tags: Vec<String> = s
            .tags
            .unwrap_or_default()
            .into_iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        out.push(KalshiSeriesEntry {
            ticker,
            title: s.title.unwrap_or_default().trim().to_string(),
            tags,
            volume,
        });
    }
    Ok(out)
}

pub fn match_series_entries(
    catalog: &[KalshiSeriesEntry],
    query: &str,
    max_series: usize,
) -> Vec<KalshiSeriesEntry> {
    let q_trim = query.trim();
    if q_trim.is_empty() || max_series == 0 {
        return Vec::new();
    }
    let single_word = !q_trim.contains(char::is_whitespace);
    let q_up = q_trim.to_uppercase();
    let is_alnum_token =
        single_word && (2..=6).contains(&q_up.len()) && q_up.chars().all(|c| c.is_ascii_alphanumeric());

    let mut matched: Vec<KalshiSeriesEntry> = catalog
        .iter()
        .filter(|entry| {
            let hay = if entry.tags.is_empty() {
                entry.title.clone()
            } else {
                format!("{} {}", entry.title, entry.tags.join(" "))
            };
            if candidate_matches_query(&hay, q_trim, false) {
                return true;
            }
            if is_alnum_token {
                let t_up = entry.ticker.to_uppercase();
                return t_up == q_up
                    || t_up == format!("KX{q_up}")
                    || t_up == format!("KX{q_up}REV")
                    || t_up == format!("KX{q_up}EPS")
                    || t_up == format!("KX{q_up}A")
                    || t_up == format!("KX{q_up}PERP")
                    || t_up == format!("KX{q_up}KPI")
                    || t_up == format!("KXCEO{q_up}")
                    || t_up == format!("KXEARNINGSMENTION{q_up}")
                    || t_up.ends_with(&format!("-{q_up}"));
            }
            false
        })
        .cloned()
        .collect();

    matched.sort_by(|a, b| {
        b.volume
            .unwrap_or(-1.0)
            .partial_cmp(&a.volume.unwrap_or(-1.0))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                let a_kx = a.ticker.to_uppercase().starts_with("KX");
                let b_kx = b.ticker.to_uppercase().starts_with("KX");
                b_kx.cmp(&a_kx)
            })
            .then_with(|| a.ticker.cmp(&b.ticker))
    });
    matched.truncate(max_series);
    matched
}

fn sort_candidates_by_volume_desc(list: &mut [PredictionMarketCandidate]) {
    list.sort_by(|a, b| {
        b.volume_usd
            .unwrap_or(0.0)
            .partial_cmp(&a.volume_usd.unwrap_or(0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.external_id.cmp(&b.external_id))
    });
}

/// Merges open markets across multiple matched series without letting a single
/// multi-bucket series crowd out other active series before downstream event deduplication.
fn merge_series_markets(
    per_series_lists: Vec<Vec<PredictionMarketCandidate>>,
    limit: usize,
) -> Vec<PredictionMarketCandidate> {
    if per_series_lists.len() == 1 {
        let mut only = per_series_lists.into_iter().next().unwrap_or_default();
        sort_candidates_by_volume_desc(&mut only);
        only.truncate(limit);
        return only;
    }

    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    let mut picked: Vec<PredictionMarketCandidate> = Vec::new();
    let mut overflow: Vec<PredictionMarketCandidate> = Vec::new();

    for list in per_series_lists {
        let mut taken_from_series = 0usize;
        for m in list {
            if !seen_ids.insert(m.external_id.clone()) {
                continue;
            }
            if taken_from_series < 2 {
                picked.push(m);
                taken_from_series += 1;
            } else {
                overflow.push(m);
            }
        }
    }

    sort_candidates_by_volume_desc(&mut picked);
    if picked.len() < limit {
        sort_candidates_by_volume_desc(&mut overflow);
        for m in overflow {
            picked.push(m);
            if picked.len() >= limit {
                break;
            }
        }
        sort_candidates_by_volume_desc(&mut picked);
    }
    picked.truncate(limit);
    picked
}

async fn kalshi_get(
    clients: &SourceClients,
    db: &Db,
    cache_key: &str,
    path: &str,
    ttl_secs: i64,
    force_refresh: bool,
) -> Result<String> {
    let primary_url = format!("{KALSHI_PRIMARY}{path}");
    match clients
        .cached_get(
            db,
            &clients.default_http,
            Some(&clients.kalshi_limiter),
            FetchSpec::new("kalshi", cache_key, &primary_url, ttl_secs, force_refresh),
        )
        .await
    {
        Ok((body, _)) => Ok(body),
        Err(_) => {
            let alt_url = format!("{KALSHI_ALT}{path}");
            let (body, _) = clients
                .cached_get(
                    db,
                    &clients.default_http,
                    Some(&clients.kalshi_limiter),
                    FetchSpec::new("kalshi", cache_key, &alt_url, ttl_secs, force_refresh),
                )
                .await?;
            Ok(body)
        }
    }
}

pub fn parse_kalshi_events_filtered(
    body: &str,
    query: &str,
) -> Result<Vec<PredictionMarketCandidate>> {
    let parsed: KalshiEventsResp = serde_json::from_str(body).map_err(|e| CvcError::Source {
        source_name: "kalshi".into(),
        message: format!("failed parsing events JSON: {e}"),
    })?;
    let terms: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(|s| s.to_string())
        .collect();

    let mut out = Vec::new();
    for ev in parsed.events.unwrap_or_default() {
        let ev_title = ev.title.clone().unwrap_or_default();
        let ev_hay = format!(
            "{} {} {}",
            ev_title,
            ev.event_ticker.clone().unwrap_or_default(),
            ev.series_ticker.clone().unwrap_or_default()
        )
        .to_lowercase();

        for m in ev.markets.unwrap_or_default() {
            let m_title = m
                .title
                .clone()
                .or_else(|| m.subtitle.clone())
                .or_else(|| m.yes_sub_title.clone())
                .unwrap_or_else(|| ev_title.clone());
            let hay = format!(
                "{ev_hay} {} {} {}",
                m_title.to_lowercase(),
                m.yes_sub_title.clone().unwrap_or_default().to_lowercase(),
                m.ticker.to_lowercase()
            );
            let matched = terms.is_empty() || terms.iter().any(|t| hay.contains(t.as_str()));
            if matched {
                out.push(kalshi_market_to_candidate(m, &ev_title));
            }
        }
    }
    Ok(out)
}

pub fn parse_kalshi_markets_json(
    body: &str,
    query: &str,
) -> Result<Vec<PredictionMarketCandidate>> {
    let parsed: KalshiMarketsResp = serde_json::from_str(body).map_err(|e| CvcError::Source {
        source_name: "kalshi".into(),
        message: format!("failed parsing markets JSON: {e}"),
    })?;
    let terms: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(|s| s.to_string())
        .collect();

    let mut out = Vec::new();
    for m in parsed.markets.unwrap_or_default() {
        let hay = format!(
            "{} {} {} {}",
            m.ticker.to_lowercase(),
            m.title.clone().unwrap_or_default().to_lowercase(),
            m.subtitle.clone().unwrap_or_default().to_lowercase(),
            m.yes_sub_title.clone().unwrap_or_default().to_lowercase()
        );
        if terms.is_empty() || terms.iter().any(|t| hay.contains(t.as_str())) {
            out.push(kalshi_market_to_candidate(m, ""));
        }
    }
    Ok(out)
}

fn kalshi_market_to_candidate(m: KalshiMarket, fallback_title: &str) -> PredictionMarketCandidate {
    let sub_label = m
        .subtitle
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            m.yes_sub_title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    let raw_title = match (&m.title, sub_label) {
        (Some(t), Some(sub))
            if !t.is_empty() && !t.to_lowercase().contains(&sub.to_lowercase()) =>
        {
            format!("{t} ({sub})")
        }
        (Some(t), _) if !t.is_empty() => t.clone(),
        (_, Some(sub)) if !fallback_title.is_empty() => format!("{fallback_title} ({sub})"),
        _ if !fallback_title.is_empty() => format!("{fallback_title} — {}", m.ticker),
        _ => m.ticker.clone(),
    };
    let title = {
        let cleaned = crate::sources::clean_snippet(&raw_title, 220);
        if cleaned.is_empty() {
            m.ticker.clone()
        } else {
            cleaned
        }
    };
    let prob = extract_kalshi_prob(&m);
    let volume_usd = extract_kalshi_volume(&m).map(crate::stats::round2);
    let url = m
        .event_ticker
        .as_deref()
        .map(|et| format!("https://kalshi.com/markets/{}", et.to_lowercase()));
    PredictionMarketCandidate {
        venue: "kalshi".to_string(),
        external_id: m.ticker,
        title,
        yes_prob: prob.map(crate::stats::round4),
        volume_usd,
        end_date: m.close_time,
        url,
        matched_query: None,
    }
}

fn extract_kalshi_volume(m: &KalshiMarket) -> Option<f64> {
    m.volume
        .or_else(|| m.volume_fp.as_deref().and_then(|s| s.parse::<f64>().ok()))
        .filter(|v| v.is_finite())
}

fn extract_bid(m: &KalshiMarket) -> Option<f64> {
    m.yes_bid_dollars
        .as_deref()
        .and_then(|s| s.parse::<f64>().ok())
        .or_else(|| m.yes_bid.map(cents_or_prob))
}

fn extract_ask(m: &KalshiMarket) -> Option<f64> {
    m.yes_ask_dollars
        .as_deref()
        .and_then(|s| s.parse::<f64>().ok())
        .or_else(|| m.yes_ask.map(cents_or_prob))
}

fn extract_kalshi_prob(m: &KalshiMarket) -> Option<f64> {
    if let (Some(b), Some(a)) = (extract_bid(m), extract_ask(m))
        && a > 0.0
        && a >= b
    {
        return Some(((b + a) / 2.0).clamp(0.0, 1.0));
    }
    m.last_price_dollars
        .as_deref()
        .and_then(|s| s.parse::<f64>().ok())
        .or_else(|| m.last_price.map(cents_or_prob))
        .map(|p| p.clamp(0.0, 1.0))
}

fn cents_or_prob(v: f64) -> f64 {
    if v > 1.0 {
        (v / 100.0).clamp(0.0, 1.0)
    } else {
        v.clamp(0.0, 1.0)
    }
}

pub fn parse_kalshi_candle_deltas(
    body: &str,
    current_prob: f64,
    now_sec: i64,
) -> (Option<f64>, Option<f64>, Option<f64>) {
    let parsed: KalshiCandlesticksResp = match serde_json::from_str(body) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(error = %e, "Kalshi candlestick parse failed");
            return (None, None, None);
        }
    };
    let mut pts: Vec<(i64, f64)> = Vec::new();
    for c in parsed.candlesticks.unwrap_or_default() {
        if let Some(pr) = c.price {
            let val = pr
                .close_dollars
                .as_deref()
                .and_then(|s| s.parse::<f64>().ok())
                .or_else(|| pr.close.map(cents_or_prob));
            if let Some(p) = val {
                pts.push((c.end_period_ts, p));
            }
        }
    }
    if pts.is_empty() {
        return (None, None, None);
    }

    let lookup = |target: i64| -> Option<f64> {
        pts.iter()
            .min_by_key(|(ts, _)| (*ts - target).abs())
            .filter(|(ts, _)| (*ts - target).abs() <= 3 * 86_400)
            .map(|(_, p)| current_prob - *p)
    };
    (
        lookup(now_sec - 86_400),
        lookup(now_sec - 7 * 86_400),
        lookup(now_sec - 14 * 86_400),
    )
}
