use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::{parse_json_f64, FetchSpec, SourceClients};

const GAMMA_BASE: &str = "https://gamma-api.polymarket.com";
const CLOB_BASE: &str = "https://clob.polymarket.com";
const TTL_SEARCH_SECS: i64 = 10 * 60;
const TTL_QUOTE_SECS: i64 = 15 * 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PredictionMarketCandidate {
    pub venue: String,
    pub external_id: String,
    pub title: String,
    pub yes_prob: Option<f64>,
    pub volume_usd: Option<f64>,
    pub end_date: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MarketQuote {
    pub yes_prob: f64,
    pub volume_usd: Option<f64>,
    pub spread: Option<f64>,
    pub delta_24h: Option<f64>,
    pub delta_7d: Option<f64>,
    pub delta_14d: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GammaEvent {
    slug: Option<String>,
    title: Option<String>,
    markets: Option<Vec<GammaMarket>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GammaMarket {
    id: Option<String>,
    slug: Option<String>,
    question: Option<String>,
    outcome_prices: Option<serde_json::Value>,
    clob_token_ids: Option<serde_json::Value>,
    volume_num: Option<f64>,
    volume: Option<serde_json::Value>,
    end_date: Option<String>,
    active: Option<bool>,
    closed: Option<bool>,
    best_bid: Option<f64>,
    best_ask: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct ClobPriceResp {
    price: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ClobHistoryResp {
    history: Option<Vec<ClobHistoryPoint>>,
}

#[derive(Debug, Deserialize)]
struct ClobHistoryPoint {
    t: i64,
    p: f64,
}

/// Searches active Polymarket markets via Gamma API.
/// Uses Gamma `/public-search` when available and falls back to filtered `/events` scan.
pub async fn search_markets(
    clients: &SourceClients,
    db: &Db,
    query: &str,
    limit: usize,
) -> Result<Vec<PredictionMarketCandidate>> {
    let q_trim = query.trim();
    let encoded = urlencoding::encode(q_trim);
    let search_url = format!("{GAMMA_BASE}/public-search?q={encoded}&limit_per_type=15");
    let cache_key = format!("poly:search:{}", q_trim.to_lowercase());

    let search_res = clients
        .cached_get(
            db,
            &clients.default_http,
            Some(&clients.poly_limiter),
            FetchSpec::new("polymarket", &cache_key, &search_url, TTL_SEARCH_SECS, false),
        )
        .await;

    if let Ok((body, _)) = search_res
        && let Ok(mut parsed) = parse_gamma_search_json(&body)
        && !parsed.is_empty()
    {
        parsed.truncate(limit);
        return Ok(parsed);
    }

    // Fallback: query active high-volume events and match locally by keyword
    let fallback_url =
        format!("{GAMMA_BASE}/events?active=true&closed=false&order=volume24hr&ascending=false&limit=100");
    let (body, _) = clients
        .cached_get(
            db,
            &clients.default_http,
            Some(&clients.poly_limiter),
            FetchSpec::new(
                "polymarket",
                "poly:top_active_events",
                &fallback_url,
                TTL_SEARCH_SECS,
                false,
            ),
        )
        .await?;

    let mut matches = parse_gamma_events_filtered(&body, q_trim)?;
    matches.truncate(limit);
    Ok(matches)
}

/// Fetches live YES probability and historical shifts for a linked Polymarket `external_id`.
/// `external_id` can be a CLOB YES `token_id` (long numeric string) or a Gamma market `slug`/`id`.
pub async fn fetch_market_quote(
    clients: &SourceClients,
    db: &Db,
    external_id: &str,
    force_refresh: bool,
) -> Result<MarketQuote> {
    let (token_id, meta_prob, volume_usd, spread) =
        if external_id.len() > 20 && external_id.chars().all(|c| c.is_ascii_digit()) {
            (external_id.to_string(), None, None, None)
        } else {
            resolve_gamma_market(clients, db, external_id, force_refresh).await?
        };

    // Fetch live CLOB buy/midpoint price if we have a token_id
    let mut yes_prob = meta_prob;
    if !token_id.is_empty() {
        let price_url = format!("{CLOB_BASE}/price?token_id={token_id}&side=buy");
        let cache_key = format!("poly:clob_price:{token_id}");
        if let Ok((body, _)) = clients
            .cached_get(
                db,
                &clients.default_http,
                Some(&clients.poly_limiter),
                FetchSpec::new("polymarket", &cache_key, &price_url, TTL_QUOTE_SECS, force_refresh),
            )
            .await
            && let Ok(resp) = serde_json::from_str::<ClobPriceResp>(&body)
            && let Some(p) = resp.price.and_then(|s| s.parse::<f64>().ok())
        {
            yes_prob = Some(p.clamp(0.0, 1.0));
        }
    }

    let prob = yes_prob.ok_or_else(|| CvcError::Source {
        source_name: "polymarket".into(),
        message: format!("unable to resolve price for {external_id}"),
    })?;

    // Fetch 14d CLOB history for delta calculations
    let (delta_24h, delta_7d, delta_14d) = if !token_id.is_empty() {
        fetch_clob_deltas(clients, db, &token_id, prob, force_refresh).await
    } else {
        (None, None, None)
    };

    Ok(MarketQuote {
        yes_prob: prob,
        volume_usd,
        spread,
        delta_24h,
        delta_7d,
        delta_14d,
    })
}

async fn resolve_gamma_market(
    clients: &SourceClients,
    db: &Db,
    slug_or_id: &str,
    force_refresh: bool,
) -> Result<(String, Option<f64>, Option<f64>, Option<f64>)> {
    let url = if slug_or_id.chars().all(|c| c.is_ascii_digit()) {
        format!("{GAMMA_BASE}/markets/{slug_or_id}")
    } else {
        format!("{GAMMA_BASE}/markets?slug={}", urlencoding::encode(slug_or_id))
    };
    let cache_key = format!("poly:gamma_mkt:{slug_or_id}");
    let (body, _) = clients
        .cached_get(
            db,
            &clients.default_http,
            Some(&clients.poly_limiter),
            FetchSpec::new("polymarket", &cache_key, &url, TTL_QUOTE_SECS, force_refresh),
        )
        .await?;

    let mkt: GammaMarket = if body.trim_start().starts_with('[') {
        let list: Vec<GammaMarket> = serde_json::from_str(&body)?;
        list.into_iter().next().ok_or_else(|| CvcError::Source {
            source_name: "polymarket".into(),
            message: format!("no market found for slug {slug_or_id}"),
        })?
    } else {
        serde_json::from_str(&body)?
    };

    let token_id = extract_first_string(&mkt.clob_token_ids).unwrap_or_default();
    let prob = extract_yes_prob(&mkt.outcome_prices);
    let vol = extract_volume(&mkt);
    let spread = match (mkt.best_bid, mkt.best_ask) {
        (Some(b), Some(a)) if a >= b => Some(a - b),
        _ => None,
    };
    Ok((token_id, prob, vol, spread))
}

async fn fetch_clob_deltas(
    clients: &SourceClients,
    db: &Db,
    token_id: &str,
    current_prob: f64,
    force_refresh: bool,
) -> (Option<f64>, Option<f64>, Option<f64>) {
    let url = format!("{CLOB_BASE}/prices-history?market={token_id}&interval=1m&fidelity=60");
    let cache_key = format!("poly:hist:{token_id}");
    let (body, _) = match clients
        .cached_get(
            db,
            &clients.default_http,
            Some(&clients.poly_limiter),
            FetchSpec::new("polymarket", &cache_key, &url, TTL_QUOTE_SECS, force_refresh),
        )
        .await
    {
        Ok(res) => res,
        Err(e) => {
            tracing::warn!(token_id, error = %e, "Polymarket CLOB price history fetch failed");
            return (None, None, None);
        }
    };

    let parsed = match serde_json::from_str::<ClobHistoryResp>(&body) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(token_id, error = %e, "Polymarket CLOB price history parse failed");
            return (None, None, None);
        }
    };
    let pts = parsed.history.unwrap_or_default();
    if pts.is_empty() {
        return (None, None, None);
    }

    let now = Utc::now().timestamp();
    let d1 = nearest_prob_before(&pts, now - 86_400).map(|old| current_prob - old);
    let d7 = nearest_prob_before(&pts, now - 7 * 86_400).map(|old| current_prob - old);
    let d14 = nearest_prob_before(&pts, now - 14 * 86_400).map(|old| current_prob - old);
    (d1, d7, d14)
}

fn nearest_prob_before(pts: &[ClobHistoryPoint], target_ts: i64) -> Option<f64> {
    pts.iter()
        .min_by_key(|pt| (pt.t - target_ts).abs())
        .filter(|pt| (pt.t - target_ts).abs() <= 3 * 86_400)
        .map(|pt| pt.p)
}

pub fn parse_gamma_search_json(body: &str) -> Result<Vec<PredictionMarketCandidate>> {
    let val: serde_json::Value = serde_json::from_str(body).map_err(|e| CvcError::Source {
        source_name: "polymarket".into(),
        message: format!("failed parsing Gamma search JSON: {e}"),
    })?;

    let mut out = Vec::new();
    if let Some(events) = val.get("events").and_then(|e| e.as_array()) {
        for ev_val in events {
            if let Ok(ev) = serde_json::from_value::<GammaEvent>(ev_val.clone()) {
                collect_event_candidates(ev, &mut out);
            }
        }
    }
    if out.is_empty()
        && let Some(markets) = val.get("markets").and_then(|m| m.as_array())
    {
        for m_val in markets {
            if let Ok(m) = serde_json::from_value::<GammaMarket>(m_val.clone())
                && let Some(c) = market_to_candidate(m, None)
            {
                out.push(c);
            }
        }
    }
    Ok(out)
}

pub fn parse_gamma_events_filtered(
    body: &str,
    query: &str,
) -> Result<Vec<PredictionMarketCandidate>> {
    let events: Vec<GammaEvent> = serde_json::from_str(body).map_err(|e| CvcError::Source {
        source_name: "polymarket".into(),
        message: format!("failed parsing Gamma events JSON: {e}"),
    })?;
    let terms: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(|s| s.to_string())
        .collect();

    let mut out = Vec::new();
    for ev in events {
        let ev_title = ev.title.clone().unwrap_or_default().to_lowercase();
        let ev_slug = ev.slug.clone();
        for m in ev.markets.unwrap_or_default() {
            if m.closed == Some(true) || m.active == Some(false) {
                continue;
            }
            let q = m.question.clone().unwrap_or_default().to_lowercase();
            let matches = terms.is_empty()
                || terms
                    .iter()
                    .any(|t| q.contains(t.as_str()) || ev_title.contains(t.as_str()));
            if matches && let Some(c) = market_to_candidate(m, ev_slug.as_deref()) {
                out.push(c);
            }
        }
    }
    out.sort_by(|a, b| {
        b.volume_usd
            .unwrap_or(0.0)
            .partial_cmp(&a.volume_usd.unwrap_or(0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(out)
}

fn collect_event_candidates(ev: GammaEvent, out: &mut Vec<PredictionMarketCandidate>) {
    let ev_slug = ev.slug.clone();
    for m in ev.markets.unwrap_or_default() {
        if m.closed == Some(true) || m.active == Some(false) {
            continue;
        }
        if let Some(c) = market_to_candidate(m, ev_slug.as_deref()) {
            out.push(c);
        }
    }
}

fn market_to_candidate(
    m: GammaMarket,
    event_slug: Option<&str>,
) -> Option<PredictionMarketCandidate> {
    let title = m.question.clone()?;
    // Prefer CLOB YES token_id if present, else slug or numeric id
    let external_id = extract_first_string(&m.clob_token_ids)
        .or_else(|| m.slug.clone())
        .or_else(|| m.id.clone())?;
    let url = event_slug
        .or(m.slug.as_deref())
        .map(|s| format!("https://polymarket.com/event/{s}"));
    Some(PredictionMarketCandidate {
        venue: "polymarket".to_string(),
        external_id,
        title,
        yes_prob: extract_yes_prob(&m.outcome_prices),
        volume_usd: extract_volume(&m),
        end_date: m.end_date,
        url,
    })
}

fn extract_yes_prob(val: &Option<serde_json::Value>) -> Option<f64> {
    match val {
        Some(serde_json::Value::Array(arr)) => arr
            .first()
            .and_then(|v| v.as_f64().or_else(|| v.as_str()?.parse().ok())),
        Some(serde_json::Value::String(s)) => {
            let parsed: Vec<String> = serde_json::from_str(s).ok()?;
            parsed.first()?.parse::<f64>().ok()
        }
        _ => None,
    }
}

fn extract_first_string(val: &Option<serde_json::Value>) -> Option<String> {
    match val {
        Some(serde_json::Value::Array(arr)) => arr.first()?.as_str().map(|s| s.to_string()),
        Some(serde_json::Value::String(s)) => {
            let parsed: Vec<String> = serde_json::from_str(s).ok()?;
            parsed.into_iter().next()
        }
        _ => None,
    }
}

fn extract_volume(m: &GammaMarket) -> Option<f64> {
    m.volume_num.or_else(|| parse_json_f64(m.volume.as_ref()))
}
