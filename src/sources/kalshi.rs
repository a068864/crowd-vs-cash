use chrono::Utc;
use serde::Deserialize;

use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::polymarket::{MarketQuote, PredictionMarketCandidate};
use crate::sources::{FetchSpec, SourceClients};

const KALSHI_PRIMARY: &str = "https://api.elections.kalshi.com/trade-api/v2";
const KALSHI_ALT: &str = "https://external-api.kalshi.com/trade-api/v2";
const TTL_SEARCH_SECS: i64 = 10 * 60;
const TTL_QUOTE_SECS: i64 = 15 * 60;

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
    yes_bid: Option<f64>,
    yes_ask: Option<f64>,
    last_price: Option<f64>,
    yes_bid_dollars: Option<String>,
    yes_ask_dollars: Option<String>,
    last_price_dollars: Option<String>,
    volume: Option<f64>,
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

/// Searches open Kalshi v2 events/markets by keyword (or direct series prefix like `KXFED`).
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
            list.truncate(limit);
            return Ok(list);
        }
    }

    // Fetch open events with nested markets and filter locally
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

    results.sort_by(|a, b| {
        b.volume_usd
            .unwrap_or(0.0)
            .partial_cmp(&a.volume_usd.unwrap_or(0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    results.truncate(limit);
    Ok(results)
}

/// Fetches live quote and 24h/7d/14d probability shifts for a Kalshi market ticker.
/// Uses Unix **seconds** for candlesticks (`period_interval=1440`) as required by Kalshi v2.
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
        volume_usd: mkt.volume,
        spread,
        delta_24h,
        delta_7d,
        delta_14d,
    })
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
                .unwrap_or_else(|| ev_title.clone());
            let hay = format!("{ev_hay} {} {}", m_title.to_lowercase(), m.ticker.to_lowercase());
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
            "{} {} {}",
            m.ticker.to_lowercase(),
            m.title.clone().unwrap_or_default().to_lowercase(),
            m.subtitle.clone().unwrap_or_default().to_lowercase()
        );
        if terms.is_empty() || terms.iter().any(|t| hay.contains(t.as_str())) {
            out.push(kalshi_market_to_candidate(m, ""));
        }
    }
    Ok(out)
}

fn kalshi_market_to_candidate(m: KalshiMarket, fallback_title: &str) -> PredictionMarketCandidate {
    let title = match (&m.title, &m.subtitle) {
        (Some(t), Some(sub)) if !sub.is_empty() && !t.contains(sub.as_str()) => {
            format!("{t} ({sub})")
        }
        (Some(t), _) if !t.is_empty() => t.clone(),
        _ if !fallback_title.is_empty() => format!("{fallback_title} — {}", m.ticker),
        _ => m.ticker.clone(),
    };
    let prob = extract_kalshi_prob(&m);
    let url = m
        .event_ticker
        .as_deref()
        .map(|et| format!("https://kalshi.com/markets/{}", et.to_lowercase()));
    PredictionMarketCandidate {
        venue: "kalshi".to_string(),
        external_id: m.ticker,
        title,
        yes_prob: prob,
        volume_usd: m.volume,
        end_date: m.close_time,
        url,
    }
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
