use chrono::{Duration, Utc};
use serde::Deserialize;

use crate::db::Db;
use crate::db::repo::{EarningsRecord, EpsEstimateSnapshotRecord};
use crate::error::{CvcError, Result};
use crate::sources::{SourceClients, parse_source_json};

use super::client::{FINNHUB_BASE, finnhub_get};

const TTL_EARNINGS_SECS: i64 = 24 * 3_600;
const TTL_CALENDAR_SECS: i64 = 12 * 3_600;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FinnhubSurpriseEntry {
    period: String,
    actual: Option<f64>,
    estimate: Option<f64>,
    surprise: Option<f64>,
    surprise_percent: Option<f64>,
    quarter: Option<i64>,
    year: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FinnhubCalendarResp {
    earnings_calendar: Vec<FinnhubCalendarEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FinnhubCalendarEntry {
    symbol: Option<String>,
    date: String,
    hour: Option<String>,
    quarter: Option<i64>,
    year: Option<i64>,
    eps_estimate: Option<f64>,
    eps_actual: Option<f64>,
    revenue_estimate: Option<f64>,
    revenue_actual: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct EarningsCalendarData {
    pub symbol: String,
    pub upcoming_records: Vec<EarningsRecord>,
    pub eps_snapshots: Vec<EpsEstimateSnapshotRecord>,
}

#[derive(Debug, Clone)]
pub struct MarketEpsCalendarData {
    pub snapshots: Vec<EpsEstimateSnapshotRecord>,
    pub prune_before: String,
}

pub async fn fetch_earnings_surprises(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<Vec<EarningsRecord>> {
    let sym = symbol.trim().to_uppercase();
    let encoded = urlencoding::encode(&sym);
    let url = format!("{FINNHUB_BASE}/stock/earnings?symbol={encoded}");
    let cache_key = format!("finnhub:earnings:{sym}");
    let body = finnhub_get(
        clients,
        db,
        &cache_key,
        &url,
        TTL_EARNINGS_SECS,
        force_refresh,
        |body| parse_earnings_surprises_json(body, &sym).map(|_| ()),
    )
    .await?;

    parse_earnings_surprises_json(&body, &sym)
}

pub async fn fetch_earnings_calendar(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<EarningsCalendarData> {
    let sym = symbol.trim().to_uppercase();
    let encoded = urlencoding::encode(&sym);
    let today = Utc::now().format("%Y-%m-%d").to_string();
    let to_date = (Utc::now() + Duration::days(195))
        .format("%Y-%m-%d")
        .to_string();
    let url =
        format!("{FINNHUB_BASE}/calendar/earnings?symbol={encoded}&from={today}&to={to_date}");
    let cache_key = format!("finnhub:cal:{sym}:{today}");
    let body = finnhub_get(
        clients,
        db,
        &cache_key,
        &url,
        TTL_CALENDAR_SECS,
        force_refresh,
        |body| parse_earnings_calendar_json(body, &sym, &today).map(|_| ()),
    )
    .await?;

    let upcoming_records = parse_earnings_calendar_json(&body, &sym, &today)?;
    let eps_snapshots = extract_eps_snapshots_from_earnings(&sym, &today, &upcoming_records);

    Ok(EarningsCalendarData {
        symbol: sym,
        upcoming_records,
        eps_snapshots,
    })
}

pub(crate) fn extract_eps_snapshots_from_earnings(
    symbol: &str,
    captured_date: &str,
    rows: &[EarningsRecord],
) -> Vec<EpsEstimateSnapshotRecord> {
    rows.iter()
        .filter_map(|r| {
            let eps = r.estimate_eps?;
            let target_period = match (r.year, r.quarter) {
                (Some(y), Some(q)) => format!("{y}Q{q}"),
                _ => r.period.clone(),
            };
            Some(EpsEstimateSnapshotRecord {
                symbol: symbol.to_string(),
                target_period,
                captured_date: captured_date.to_string(),
                eps_estimate: eps,
                revenue_est: r.revenue_estimate,
            })
        })
        .collect()
}

/// Fetches market-wide upcoming consensus EPS estimates across all tickers in 14-day forward chunks
/// (covering `today..today+125d`, staying under Finnhub's 1,500-row per-call cap) so any ad-hoc
/// stock accumulates daily `eps_estimate_snapshots` even when the local watchlist is empty.
/// Returns `Ok(None)` silently when `FINNHUB_API_KEY` is not configured or no snapshots were found.
pub async fn fetch_market_earnings_calendar_snapshots(
    clients: &SourceClients,
    db: &Db,
    force_refresh: bool,
) -> Result<Option<MarketEpsCalendarData>> {
    if clients.finnhub_http.is_none() {
        return Ok(None);
    }

    let today_dt = Utc::now().date_naive();
    let today = today_dt.format("%Y-%m-%d").to_string();
    let mut all_snaps: Vec<EpsEstimateSnapshotRecord> = Vec::new();
    let mut last_err: Option<CvcError> = None;

    // 9 x 14-day chunks = 126 calendar days forward (~9 Finnhub calls/day total)
    for chunk_idx in 0..9_i64 {
        let from_dt = today_dt + Duration::days(chunk_idx * 14);
        let to_dt = from_dt + Duration::days(13);
        let from_str = from_dt.format("%Y-%m-%d").to_string();
        let to_str = to_dt.format("%Y-%m-%d").to_string();
        let url = format!("{FINNHUB_BASE}/calendar/earnings?from={from_str}&to={to_str}");
        let cache_key = format!("finnhub:cal_mkt:{today}:{from_str}:{to_str}");

        match finnhub_get(
            clients,
            db,
            &cache_key,
            &url,
            TTL_CALENDAR_SECS,
            force_refresh,
            |body| parse_market_earnings_calendar_snapshots(body, &today).map(|_| ()),
        )
        .await
        {
            Ok(body) => match parse_market_earnings_calendar_snapshots(&body, &today) {
                Ok(snaps) => all_snaps.extend(snaps),
                Err(e) => last_err = Some(e),
            },
            Err(e) => last_err = Some(e),
        }
    }

    if all_snaps.is_empty() {
        if let Some(err) = last_err {
            return Err(err);
        }
        return Ok(None);
    }

    let prune_before = (today_dt - Duration::days(120))
        .format("%Y-%m-%d")
        .to_string();
    Ok(Some(MarketEpsCalendarData {
        snapshots: all_snaps,
        prune_before,
    }))
}

pub fn parse_earnings_surprises_json(body: &str, symbol: &str) -> Result<Vec<EarningsRecord>> {
    let entries: Vec<FinnhubSurpriseEntry> = parse_source_json("finnhub", "earnings JSON", body)?;

    let now = Utc::now().timestamp();
    let sym = symbol.to_uppercase();
    let mut out: Vec<EarningsRecord> = entries
        .into_iter()
        .filter(|e| !e.period.trim().is_empty())
        .map(|e| EarningsRecord {
            symbol: sym.clone(),
            period: e.period.trim().to_string(),
            record_type: "surprise".to_string(),
            quarter: e.quarter,
            year: e.year,
            actual_eps: e.actual.filter(|v| v.is_finite()),
            estimate_eps: e.estimate.filter(|v| v.is_finite()),
            surprise: e.surprise.filter(|v| v.is_finite()),
            surprise_pct: e.surprise_percent.filter(|v| v.is_finite()),
            revenue_estimate: None,
            revenue_actual: None,
            hour: None,
            updated_at: now,
        })
        .collect();

    out.sort_by(|a, b| b.period.cmp(&a.period));
    out.truncate(8);
    Ok(out)
}

pub fn parse_earnings_calendar_json(
    body: &str,
    symbol: &str,
    today: &str,
) -> Result<Vec<EarningsRecord>> {
    let resp: FinnhubCalendarResp = parse_source_json("finnhub", "earnings calendar JSON", body)?;

    let now = Utc::now().timestamp();
    let sym = symbol.to_uppercase();
    let mut out: Vec<EarningsRecord> = resp
        .earnings_calendar
        .into_iter()
        .filter(|e| !e.date.trim().is_empty() && e.date.trim() >= today && e.eps_actual.is_none())
        .map(|e| EarningsRecord {
            symbol: sym.clone(),
            period: e.date.trim().to_string(),
            record_type: "upcoming".to_string(),
            quarter: e.quarter,
            year: e.year,
            actual_eps: e.eps_actual.filter(|v| v.is_finite()),
            estimate_eps: e.eps_estimate.filter(|v| v.is_finite()),
            surprise: None,
            surprise_pct: None,
            revenue_estimate: e.revenue_estimate.filter(|v| v.is_finite()),
            revenue_actual: e.revenue_actual.filter(|v| v.is_finite()),
            hour: e
                .hour
                .map(|h| h.trim().to_string())
                .filter(|h| !h.is_empty()),
            updated_at: now,
        })
        .collect();

    out.sort_by(|a, b| a.period.cmp(&b.period));
    out.truncate(4);
    Ok(out)
}

/// Pure parser for symbol-less Finnhub `/calendar/earnings?from=...&to=...` JSON,
/// extracting upcoming consensus EPS snapshots across all valid symbols.
pub fn parse_market_earnings_calendar_snapshots(
    body: &str,
    today: &str,
) -> Result<Vec<EpsEstimateSnapshotRecord>> {
    let resp: FinnhubCalendarResp =
        parse_source_json("finnhub", "market earnings calendar JSON", body)?;

    let mut out = Vec::new();
    for e in resp.earnings_calendar {
        let date = e.date.trim();
        if date.is_empty() || date < today || e.eps_actual.is_some() {
            continue;
        }
        let Some(eps) = e.eps_estimate.filter(|v| v.is_finite()) else {
            continue;
        };
        let Some(raw_sym) = e.symbol.as_deref() else {
            continue;
        };
        let sym = raw_sym.trim().to_uppercase();
        if sym.is_empty()
            || sym.len() > 12
            || !sym
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        {
            continue;
        }
        let target_period = match (e.year, e.quarter) {
            (Some(y), Some(q)) => format!("{y}Q{q}"),
            _ => date.to_string(),
        };
        out.push(EpsEstimateSnapshotRecord {
            symbol: sym,
            target_period,
            captured_date: today.to_string(),
            eps_estimate: eps,
            revenue_est: e.revenue_estimate.filter(|v| v.is_finite()),
        });
    }
    Ok(out)
}
