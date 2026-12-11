use std::collections::BTreeSet;

use chrono::Utc;
use futures::future::join_all;
use serde::Deserialize;

use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::polymarket::{
    MACRO_MARKETS_PER_CATEGORY, MarketQuote, MarketSignals, PredictionMarketCandidate,
    days_to_close,
};
use crate::sources::{SourceClients, collect_macro_category_markets, parse_source_json};

use super::catalog::{MAX_SERIES_TO_FETCH, load_series_catalog, match_series_entries};
use super::kalshi_get;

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
pub(super) struct KalshiMarket {
    pub(super) ticker: String,
    status: Option<String>,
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
    previous_price: Option<f64>,
    previous_price_dollars: Option<String>,
    volume: Option<f64>,
    volume_fp: Option<String>,
    volume_24h: Option<f64>,
    volume_24h_fp: Option<String>,
    open_interest: Option<f64>,
    open_interest_fp: Option<String>,
    liquidity: Option<f64>,
    liquidity_dollars: Option<String>,
    notional_value: Option<f64>,
    notional_value_dollars: Option<String>,
    close_time: Option<String>,
    expiration_time: Option<String>,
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

pub async fn search_markets_with_cache(
    clients: &SourceClients,
    db: &Db,
    query: &str,
    limit: usize,
    ttl_secs: i64,
    force_refresh: bool,
) -> Result<Vec<PredictionMarketCandidate>> {
    let q_trim = query.trim();
    let q_upper = q_trim.to_uppercase();

    // If the user passed a Kalshi series prefix (e.g., KXFED, KXCPI), query it directly first
    if q_upper.starts_with("KX") && !q_upper.contains(' ') {
        let path = format!(
            "/markets?series_ticker={}&status=open&limit=50",
            urlencoding::encode(&q_upper)
        );
        if let Ok(mut list) = kalshi_get(
            clients,
            db,
            &format!("kalshi:series:{q_upper}:{ttl_secs}"),
            &path,
            ttl_secs,
            force_refresh,
            |body| parse_kalshi_markets_json(body, ""),
        )
        .await
            && !list.is_empty()
        {
            crate::sources::sort_candidates_by_volume_desc(&mut list);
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
                    let Ok(mut mkts) = kalshi_get(
                        clients,
                        db,
                        &format!("kalshi:series:{ticker}:{ttl_secs}"),
                        &path,
                        ttl_secs,
                        force_refresh,
                        |body| parse_kalshi_markets_json(body, ""),
                    )
                    .await
                    else {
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
    let mut results = kalshi_get(
        clients,
        db,
        &format!("kalshi:open_events:{ttl_secs}"),
        path,
        ttl_secs,
        force_refresh,
        |body| parse_kalshi_events_filtered(body, q_trim),
    )
    .await?;

    // Also probe open markets endpoint if event search had few hits
    if results.len() < limit {
        let mkt_path = "/markets?status=open&limit=200";
        if let Ok(extra) = kalshi_get(
            clients,
            db,
            &format!("kalshi:open_markets:{ttl_secs}"),
            mkt_path,
            ttl_secs,
            force_refresh,
            |body| parse_kalshi_markets_json(body, q_trim),
        )
        .await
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

pub async fn search_macro_markets(
    clients: &SourceClients,
    db: &Db,
    force_refresh: bool,
) -> Result<Vec<PredictionMarketCandidate>> {
    collect_macro_category_markets("kalshi", |query| {
        search_markets_with_cache(
            clients,
            db,
            query,
            MACRO_MARKETS_PER_CATEGORY * 5,
            TTL_SEARCH_SECS,
            force_refresh,
        )
    })
    .await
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
    let (mkt, yes_prob) = kalshi_get(
        clients,
        db,
        &format!("kalshi:mkt:{market_ticker}"),
        &path,
        TTL_QUOTE_SECS,
        force_refresh,
        |body| parse_kalshi_single_market(body, market_ticker),
    )
    .await?;

    let spread = extract_two_sided_spread(&mkt);

    // Fetch 20-day daily candlesticks (Unix seconds) if series_ticker can be inferred
    let series_ticker = mkt
        .event_ticker
        .as_deref()
        .and_then(|et| et.split('-').next())
        .or_else(|| market_ticker.split('-').next())
        .unwrap_or(market_ticker);
    let url = kalshi_market_url(Some(mkt.event_ticker.as_deref().unwrap_or(series_ticker)));

    let now_sec = Utc::now().timestamp();
    let start_sec = now_sec - 20 * 86_400;
    let candle_path = format!(
        "/series/{}/markets/{encoded}/candlesticks?period_interval=1440&start_ts={start_sec}&end_ts={now_sec}",
        urlencoding::encode(series_ticker)
    );

    let delta_ref = extract_kalshi_last_prob(&mkt).unwrap_or(yes_prob);
    let (delta_24h, delta_7d, delta_14d) = match kalshi_get(
        clients,
        db,
        &format!("kalshi:candles:{market_ticker}"),
        &candle_path,
        TTL_QUOTE_SECS,
        force_refresh,
        |body| {
            let resp: KalshiCandlesticksResp =
                parse_source_json("kalshi", "candlesticks JSON", body)?;
            let candlesticks = resp.candlesticks.ok_or_else(|| {
                CvcError::source(
                    "kalshi",
                    "candlesticks response is missing its candlesticks array",
                )
            })?;
            Ok(compute_kalshi_candle_deltas(
                &candlesticks,
                delta_ref,
                now_sec,
            ))
        },
    )
    .await
    {
        Ok(deltas) => deltas,
        Err(e) => {
            tracing::warn!(market_ticker, error = %e, "Kalshi candlestick fetch failed");
            (None, None, None)
        }
    };

    let title = mkt
        .title
        .clone()
        .or_else(|| mkt.subtitle.clone())
        .or_else(|| mkt.yes_sub_title.clone())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    Ok(MarketQuote {
        title,
        yes_prob,
        volume_usd: extract_kalshi_volume(&mkt),
        liquidity_usd: extract_kalshi_liquidity_usd(&mkt),
        open_interest_usd: extract_kalshi_open_interest_usd(&mkt),
        spread,
        delta_24h,
        delta_7d,
        delta_14d,
        url,
    })
}

pub(super) fn parse_kalshi_single_market(
    body: &str,
    market_ticker: &str,
) -> Result<(KalshiMarket, f64)> {
    let resp: KalshiSingleMarketResp = parse_source_json("kalshi", "market JSON", body)?;
    let market = resp.market.ok_or_else(|| {
        CvcError::source(
            "kalshi",
            format!("market {market_ticker} missing in payload"),
        )
    })?;
    let yes_prob = extract_kalshi_prob(&market)
        .ok_or_else(|| CvcError::source("kalshi", format!("no price fields on {market_ticker}")))?;
    Ok((market, yes_prob))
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

pub fn parse_kalshi_events_filtered(
    body: &str,
    query: &str,
) -> Result<Vec<PredictionMarketCandidate>> {
    let parsed: KalshiEventsResp = parse_source_json("kalshi", "events JSON", body)?;
    let terms: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(std::string::ToString::to_string)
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
            if !is_kalshi_market_open(&m) {
                continue;
            }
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
    let parsed: KalshiMarketsResp = parse_source_json("kalshi", "markets JSON", body)?;
    let terms: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(std::string::ToString::to_string)
        .collect();

    let mut out = Vec::new();
    for m in parsed.markets.unwrap_or_default() {
        if !is_kalshi_market_open(&m) {
            continue;
        }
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
    let bid = extract_bid(&m);
    let ask = extract_ask(&m);
    // Require a genuine two-sided book (bid > 0 and ask > 0) before computing spread/midpoint.
    let spread = extract_two_sided_spread(&m);
    let last_prob = extract_kalshi_last_prob(&m);
    let prob = match (bid, ask, spread) {
        (Some(bid), Some(ask), Some(spread)) if spread <= 0.10 => {
            Some(((bid + ask) / 2.0).clamp(0.0, 1.0))
        }
        _ => last_prob,
    }
    .map(crate::stats::round4);
    let previous_prob = extract_kalshi_previous_prob(&m);
    let end_date = m.close_time.clone().or_else(|| m.expiration_time.clone());
    let volume_usd = extract_kalshi_volume(&m).map(crate::stats::round2);
    let signals = MarketSignals::from_raw(
        prob,
        spread,
        last_prob
            .zip(previous_prob)
            .map(|(last, previous)| last - previous),
        extract_kalshi_volume_24h(&m),
        days_to_close(end_date.as_deref()),
        volume_usd,
    );
    let url = kalshi_market_url(
        m.event_ticker
            .as_deref()
            .or_else(|| m.ticker.split('-').next()),
    );
    PredictionMarketCandidate {
        venue: "kalshi".to_string(),
        external_id: m.ticker,
        title,
        yes_prob: prob,
        volume_usd,
        end_date,
        url,
        matched_query: None,
        signals,
        sibling_count: 0,
    }
}

fn kalshi_market_url(event_or_series: Option<&str>) -> Option<String> {
    event_or_series
        .map(str::trim)
        .filter(|ticker| !ticker.is_empty())
        .map(|ticker| format!("https://kalshi.com/markets/{}", ticker.to_lowercase()))
}

fn is_kalshi_market_open(m: &KalshiMarket) -> bool {
    if let Some(status) = m.status.as_deref().map(str::trim)
        && !status.is_empty()
        && !matches!(
            status.to_ascii_lowercase().as_str(),
            "open" | "active" | "initialized"
        )
    {
        return false;
    }
    true
}

/// Returns the USD payout notional per contract (default `$1.00` for standard Kalshi binaries).
fn kalshi_contract_notional_usd(m: &KalshiMarket) -> f64 {
    m.notional_value_dollars
        .as_deref()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .or_else(|| {
            m.notional_value
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(|cents| cents / 100.0)
        })
        .unwrap_or(1.0)
}

/// Kalshi reports traded volume in contracts; multiplying by per-contract payout notional
/// yields payout notional USD (`$1`/contract on standard binaries, not cash premium traded).
fn extract_kalshi_volume(m: &KalshiMarket) -> Option<f64> {
    let notional = kalshi_contract_notional_usd(m);
    m.volume
        .or_else(|| m.volume_fp.as_deref().and_then(|s| s.parse::<f64>().ok()))
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|contracts| contracts * notional)
        .filter(|v| v.is_finite())
}

fn extract_kalshi_open_interest_usd(m: &KalshiMarket) -> Option<f64> {
    let notional = kalshi_contract_notional_usd(m);
    m.open_interest
        .or_else(|| {
            m.open_interest_fp
                .as_deref()
                .and_then(|s| s.trim().parse::<f64>().ok())
        })
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|contracts| contracts * notional)
        .filter(|v| v.is_finite())
}

fn extract_kalshi_liquidity_usd(m: &KalshiMarket) -> Option<f64> {
    m.liquidity_dollars
        .as_deref()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .or_else(|| m.liquidity.map(|cents| cents / 100.0))
        .filter(|v| v.is_finite() && *v >= 0.0)
}

fn extract_kalshi_volume_24h(m: &KalshiMarket) -> Option<f64> {
    let notional = kalshi_contract_notional_usd(m);
    m.volume_24h
        .or_else(|| {
            m.volume_24h_fp
                .as_deref()
                .and_then(|s| s.parse::<f64>().ok())
        })
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|contracts| contracts * notional)
        .filter(|v| v.is_finite())
}

fn extract_bid(m: &KalshiMarket) -> Option<f64> {
    m.yes_bid_dollars
        .as_deref()
        .and_then(|s| s.parse::<f64>().ok())
        .or_else(|| m.yes_bid.map(cents_or_prob))
        .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
}

fn extract_ask(m: &KalshiMarket) -> Option<f64> {
    m.yes_ask_dollars
        .as_deref()
        .and_then(|s| s.parse::<f64>().ok())
        .or_else(|| m.yes_ask.map(cents_or_prob))
        .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
}

fn extract_two_sided_spread(m: &KalshiMarket) -> Option<f64> {
    match (extract_bid(m), extract_ask(m)) {
        (Some(b), Some(a)) if b > 0.0 && a > 0.0 && a >= b => Some(a - b),
        _ => None,
    }
}

fn extract_kalshi_prob(m: &KalshiMarket) -> Option<f64> {
    let mid = match (extract_bid(m), extract_ask(m)) {
        (Some(b), Some(a)) if b > 0.0 && a > 0.0 && a >= b => Some((b, a, a - b)),
        _ => None,
    };
    if let Some((b, a, spread)) = mid
        && spread <= 0.10
    {
        return Some(((b + a) / 2.0).clamp(0.0, 1.0));
    }
    extract_kalshi_last_prob(m)
}

fn extract_kalshi_last_prob(m: &KalshiMarket) -> Option<f64> {
    // Kalshi returns 0 / "0.0000" as an untraded sentinel; reject <= 0.0.
    m.last_price_dollars
        .as_deref()
        .and_then(|s| s.parse::<f64>().ok())
        .or_else(|| m.last_price.map(cents_or_prob))
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= 1.0)
}

fn extract_kalshi_previous_prob(m: &KalshiMarket) -> Option<f64> {
    // Kalshi returns 0 / "0.0000" on newly listed or previously untraded contracts.
    m.previous_price_dollars
        .as_deref()
        .and_then(|s| s.parse::<f64>().ok())
        .or_else(|| m.previous_price.map(cents_or_prob))
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= 1.0)
}

fn cents_or_prob(v: f64) -> f64 {
    // shortcut: Kalshi numeric price fields are whole cents (1-99); if the API
    // ever switches to probability decimals, update this — a 1 must stay 1 cent.
    (v / 100.0).clamp(0.0, 1.0)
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
    compute_kalshi_candle_deltas(
        parsed.candlesticks.as_deref().unwrap_or(&[]),
        current_prob,
        now_sec,
    )
}

fn compute_kalshi_candle_deltas(
    candlesticks: &[KalshiCandlestick],
    current_prob: f64,
    now_sec: i64,
) -> (Option<f64>, Option<f64>, Option<f64>) {
    let mut pts: Vec<(i64, f64)> = Vec::new();
    for c in candlesticks {
        if let Some(pr) = c.price.as_ref() {
            let val = pr
                .close_dollars
                .as_deref()
                .and_then(|s| s.parse::<f64>().ok())
                .or_else(|| pr.close.map(cents_or_prob))
                .filter(|p| p.is_finite() && (0.0..=1.0).contains(p));
            if let Some(p) = val {
                pts.push((c.end_period_ts, p));
            }
        }
    }
    if pts.is_empty() {
        return (None, None, None);
    }

    let lookup = |target: i64, tolerance: i64| -> Option<f64> {
        let max_diff = u64::try_from(tolerance).unwrap_or(0);
        pts.iter()
            .min_by_key(|(ts, _)| ts.abs_diff(target))
            .filter(|(ts, _)| ts.abs_diff(target) <= max_diff)
            .map(|(_, p)| current_prob - *p)
    };
    (
        lookup(now_sec - 86_400, 12 * 3_600),
        lookup(now_sec - 7 * 86_400, 3 * 86_400),
        lookup(now_sec - 14 * 86_400, 3 * 86_400),
    )
}

#[cfg(test)]
mod source_url_tests {
    use super::{KalshiMarket, extract_kalshi_prob, parse_kalshi_markets_json};

    #[test]
    fn numeric_prices_are_whole_cents_even_at_the_edges() {
        // Pins the cents contract: numeric 1 is one cent (0.01), never a 100%
        // probability — a range-check heuristic would silently invert it.
        let markets = parse_kalshi_markets_json(
            r#"{"markets":[{
                "ticker":"KXTEST",
                "yes_bid":1,
                "yes_ask":99,
                "last_price":55,
                "previous_price":1,
                "close_time":"2999-01-01T00:00:00Z"
            }]}"#,
            "",
        )
        .unwrap();
        let market = &markets[0];
        // Wide 1/99 book falls back to last price: 55 cents -> 0.55.
        assert_eq!(market.signals.implied_probability, Some(0.55));
        // previous_price 1 is one cent (0.01), never a 100% probability.
        assert_eq!(market.signals.price_change_24h, Some(0.54));
    }

    #[test]
    fn cent_only_wide_spread_uses_last_price_and_preserves_objective_signals() {
        let markets = parse_kalshi_markets_json(
            r#"{"markets":[{
                "ticker":"KXFED-26DEC-T4.25",
                "yes_bid":20,
                "yes_ask":80,
                "last_price":50,
                "previous_price":40,
                "volume_24h":1234,
                "close_time":"2999-01-01T00:00:00Z"
            }]}"#,
            "",
        )
        .unwrap();
        let market = &markets[0];
        assert_eq!(market.yes_prob, Some(0.50));
        assert_eq!(market.signals.implied_probability, Some(0.50));
        assert!((market.signals.bid_ask_spread.unwrap() - 0.60).abs() < 1e-9);
        assert!((market.signals.price_change_24h.unwrap() - 0.10).abs() < 1e-9);
        assert_eq!(market.signals.volume_24h, Some(1_234.0));
        assert!(market.signals.days_to_close.is_some());
    }

    #[test]
    fn tight_dollar_spread_uses_midpoint_and_previous_dollar_price() {
        let markets = parse_kalshi_markets_json(
            r#"{"markets":[{
                "ticker":"KXFED-26DEC-T4.25",
                "yes_bid_dollars":"0.40",
                "yes_ask_dollars":"0.44",
                "last_price_dollars":"0.50",
                "previous_price_dollars":"0.35",
                "volume_24h_fp":"1234.50",
                "expiration_time":"2999-01-01T00:00:00Z"
            }]}"#,
            "",
        )
        .unwrap();
        let market = &markets[0];
        assert_eq!(market.yes_prob, Some(0.42));
        assert!((market.signals.bid_ask_spread.unwrap() - 0.04).abs() < 1e-9);
        assert!((market.signals.price_change_24h.unwrap() - 0.15).abs() < 1e-9);
        assert_eq!(market.signals.volume_24h, Some(1_234.5));
        assert_eq!(market.end_date.as_deref(), Some("2999-01-01T00:00:00Z"));
    }

    #[test]
    fn market_urls_use_event_or_series_ticker_and_allow_missing_metadata() {
        let with_event = parse_kalshi_markets_json(
            r#"{"markets":[{"ticker":"KXFED-26DEC-T4.25","event_ticker":"KXFED-26DEC"}]}"#,
            "",
        )
        .unwrap();
        assert_eq!(
            with_event[0].url.as_deref(),
            Some("https://kalshi.com/markets/kxfed-26dec")
        );

        let series_only =
            parse_kalshi_markets_json(r#"{"markets":[{"ticker":"KXFED-26DEC-T4.25"}]}"#, "")
                .unwrap();
        assert_eq!(
            series_only[0].url.as_deref(),
            Some("https://kalshi.com/markets/kxfed")
        );
    }

    #[test]
    fn zero_book_uses_last_price_and_omits_spread() {
        let markets = parse_kalshi_markets_json(
            r#"{"markets":[{
                "ticker":"KXFED-26DEC-T4.25",
                "yes_bid_dollars":"0.00",
                "yes_ask_dollars":"0.00",
                "last_price_dollars":"0.62"
            }]}"#,
            "",
        )
        .unwrap();
        assert_eq!(markets[0].yes_prob, Some(0.62));
        assert_eq!(markets[0].signals.bid_ask_spread, None);
    }

    #[test]
    fn wide_spread_quote_prefers_last_price_over_midpoint() {
        let mkt: KalshiMarket = serde_json::from_str(
            r#"{
                "ticker":"KXFED-26DEC-T4.25",
                "yes_bid_dollars":"0.10",
                "yes_ask_dollars":"0.90",
                "last_price_dollars":"0.75"
            }"#,
        )
        .unwrap();
        assert_eq!(extract_kalshi_prob(&mkt), Some(0.75));
    }

    #[test]
    fn one_sided_kalshi_book_omits_spread() {
        let mkt: KalshiMarket = serde_json::from_str(
            r#"{
                "ticker":"KXFED-26DEC-T4.25",
                "yes_bid_dollars":"0.00",
                "yes_ask_dollars":"0.50",
                "last_price_dollars":"0.48"
            }"#,
        )
        .unwrap();
        assert_eq!(super::extract_two_sided_spread(&mkt), None);
    }
}
