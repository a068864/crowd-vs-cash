use chrono::{Duration, Utc};
use serde::Deserialize;

use crate::db::Db;
use crate::db::repo::{EarningsRecord, EpsEstimateSnapshotRecord};
use crate::error::{CvcError, Result};
use crate::sources::{SourceClients, parse_source_json};

use super::client::{FINNHUB_BASE, finnhub_get, finnhub_query_symbol};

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

pub async fn fetch_earnings_surprises(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<Vec<EarningsRecord>> {
    let sym = symbol.trim().to_uppercase();
    let query_sym = finnhub_query_symbol(&sym);
    let encoded = urlencoding::encode(&query_sym);
    let url = format!("{FINNHUB_BASE}/stock/earnings?symbol={encoded}");
    let cache_key = format!("finnhub:earnings:{query_sym}");
    finnhub_get(
        clients,
        db,
        &cache_key,
        &url,
        TTL_EARNINGS_SECS,
        force_refresh,
        |body| parse_earnings_surprises_json(body, &sym),
    )
    .await
}

pub async fn fetch_earnings_calendar(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<EarningsCalendarData> {
    let sym = symbol.trim().to_uppercase();
    let query_sym = finnhub_query_symbol(&sym);
    let encoded = urlencoding::encode(&query_sym);
    let now_est = Utc::now() - Duration::hours(5);
    let today = now_est.format("%Y-%m-%d").to_string();
    let to_date = (now_est + Duration::days(195))
        .format("%Y-%m-%d")
        .to_string();
    let url =
        format!("{FINNHUB_BASE}/calendar/earnings?symbol={encoded}&from={today}&to={to_date}");
    let cache_key = format!("finnhub:cal:{query_sym}:{today}");
    let upcoming_records = finnhub_get(
        clients,
        db,
        &cache_key,
        &url,
        TTL_CALENDAR_SECS,
        force_refresh,
        |body| parse_earnings_calendar_json(body, &sym, &today),
    )
    .await?;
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
) -> Result<Option<Vec<EpsEstimateSnapshotRecord>>> {
    if !clients.has_finnhub() {
        return Ok(None);
    }

    let today_dt = (Utc::now() - Duration::hours(5)).date_naive();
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
            |body| parse_market_earnings_calendar_snapshots(body, &today),
        )
        .await
        {
            Ok(snaps) => all_snaps.extend(snaps),
            Err(e) => last_err = Some(e),
        }
    }

    if all_snaps.is_empty() {
        if let Some(err) = last_err {
            return Err(err);
        }
        return Ok(None);
    }

    Ok(Some(all_snaps))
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

#[cfg(test)]
mod tests {
    use super::fetch_earnings_surprises;
    use crate::config::AppConfig;
    use crate::db::Db;
    use crate::sources::SourceClients;
    use crate::sources::finnhub::{fetch_basic_financials, fetch_quote};

    #[tokio::test]
    async fn finnhub_cached_fetches_key_on_dotted_symbol_and_preserve_canonical_symbol() {
        let mut clients = SourceClients::new(&AppConfig::default()).unwrap();
        clients.finnhub_token = Some(reqwest::header::HeaderValue::from_static("test-token"));
        let db = Db::open_in_memory().await.unwrap();

        db.cache_put(
            "finnhub:earnings:BRK.B",
            r#"[{"period":"2026-09-30","quarter":3,"year":2026,"actual":5.1,"estimate":4.9,"surprise":0.2,"surprisePercent":4.08}]"#,
            3_600,
        )
        .await
        .unwrap();
        db.cache_put(
            "finnhub:quote:BRK.B",
            r#"{"c":560.72,"d":1.2,"dp":0.21,"h":562.0,"l":558.0,"o":559.0,"pc":559.52,"t":1796600000}"#,
            3_600,
        )
        .await
        .unwrap();
        db.cache_put(
            "finnhub:metric:BRK.B",
            r#"{"metric":{"marketCapitalization":1192270.0,"peTTM":15.55,"52WeekLow":450.0,"52WeekHigh":570.0}}"#,
            3_600,
        )
        .await
        .unwrap();

        let surprises = fetch_earnings_surprises(&clients, &db, "brk-b", false)
            .await
            .unwrap();
        assert_eq!(surprises.len(), 1);
        assert_eq!(surprises[0].symbol, "BRK-B");

        let quote = fetch_quote(&clients, &db, "brk-b", false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(quote.symbol, "BRK-B");
        assert!((quote.price - 560.72).abs() < 1e-6);

        let val = fetch_basic_financials(&clients, &db, "brk-b", false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(val.symbol, "BRK-B");
    }
}
