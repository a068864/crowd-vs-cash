use chrono::{Duration, Months, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::db::Db;
use crate::db::repo::{
    AnalystRecommendationRecord, CompanyValuationRecord, EarningsRecord, EpsEstimateSnapshotRecord,
    MarketQuoteRecord, TextEvidenceRecord,
};
use crate::error::{CvcError, Result, SourceErrorRecord};
use crate::sources::{FetchSpec, SourceClients, clean_snippet, evidence_id, parse_source_json};

const FINNHUB_BASE: &str = "https://finnhub.io/api/v1";
const TTL_QUOTE_SECS: i64 = 15 * 60;
const TTL_NEWS_RECENT_SECS: i64 = 6 * 3_600;
const TTL_NEWS_HIST_SECS: i64 = 30 * 86_400;
const TTL_REC_SECS: i64 = 24 * 3_600;
const TTL_EARNINGS_SECS: i64 = 24 * 3_600;
const TTL_CALENDAR_SECS: i64 = 12 * 3_600;
const TTL_VALUATION_SECS: i64 = 24 * 3_600;

const FINNHUB_NEWS_LOOKBACK_DAYS: i64 = 90;
const FINNHUB_NEWS_CHUNK_DAYS: i64 = 15;
const FINNHUB_NEWS_TRUNCATION_CAP: usize = 200;
const MAX_NEWS_CALLS_PER_SYNC: usize = 10;

#[derive(Debug, Deserialize)]
struct FinnhubQuoteResp {
    c: Option<f64>,
    d: Option<f64>,
    dp: Option<f64>,
    h: Option<f64>,
    l: Option<f64>,
    o: Option<f64>,
    pc: Option<f64>,
    t: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FinnhubProfile2Resp {
    currency: Option<String>,
    finnhub_industry: Option<String>,
    market_capitalization: Option<f64>,
    share_outstanding: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FinnhubMetricSeries {
    #[serde(default)]
    pub pe: Vec<(String, f64)>,
    #[serde(default)]
    pub pb: Vec<(String, f64)>,
    #[serde(default)]
    pub ev_ebitda: Vec<(String, f64)>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FinnhubRecEntry {
    period: String,
    strong_buy: Option<i64>,
    buy: Option<i64>,
    hold: Option<i64>,
    sell: Option<i64>,
    strong_sell: Option<i64>,
}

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
    #[serde(default)]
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

#[derive(Debug, Deserialize)]
struct FinnhubNewsEntry {
    id: Option<i64>,
    datetime: Option<i64>,
    headline: Option<String>,
    source: Option<String>,
    url: Option<String>,
}

/// Syncs all applicable Finnhub free-tier endpoints concurrently for a ticker.
/// Returns silently with no errors if `FINNHUB_API_KEY` is not configured.
pub async fn sync_finnhub_for_ticker(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    company_name: &str,
    force_refresh: bool,
) -> Vec<SourceErrorRecord> {
    if clients.finnhub_http.is_none() {
        return Vec::new();
    }

    let mut errors = Vec::new();
    let (quote_res, news_res, rec_res, earn_res, cal_res, prof_res, metric_res) = tokio::join!(
        sync_quote(clients, db, symbol, force_refresh),
        sync_company_news_90d(clients, db, symbol, Some(company_name), force_refresh),
        sync_recommendations(clients, db, symbol, force_refresh),
        sync_earnings_surprises(clients, db, symbol, force_refresh),
        sync_earnings_calendar(clients, db, symbol, force_refresh),
        sync_profile2(clients, db, symbol, force_refresh),
        sync_basic_financials(clients, db, symbol, force_refresh),
    );

    if let Err(e) = quote_res {
        errors.push(SourceErrorRecord::new("finnhub_quote", e.to_string()));
    }
    if let Err(e) = news_res {
        errors.push(SourceErrorRecord::new("finnhub_news", e.to_string()));
    }
    if let Err(e) = rec_res {
        errors.push(SourceErrorRecord::new("finnhub_ratings", e.to_string()));
    }
    if let Err(e) = earn_res {
        errors.push(SourceErrorRecord::new("finnhub_earnings", e.to_string()));
    }
    if let Err(e) = cal_res {
        errors.push(SourceErrorRecord::new("finnhub_calendar", e.to_string()));
    }
    if let Err(e) = prof_res {
        errors.push(SourceErrorRecord::new("finnhub_profile2", e.to_string()));
    }
    if let Err(e) = metric_res {
        errors.push(SourceErrorRecord::new("finnhub_metrics", e.to_string()));
    }
    errors
}

async fn finnhub_get<F>(
    clients: &SourceClients,
    db: &Db,
    cache_key: &str,
    url: &str,
    ttl_secs: i64,
    force_refresh: bool,
    validator: F,
) -> Result<String>
where
    F: Fn(&str) -> Result<()> + Copy,
{
    let client = clients
        .finnhub_http
        .as_ref()
        .ok_or_else(|| CvcError::source("finnhub", "FINNHUB_API_KEY not configured"))?;

    let (body, was_cached) = clients
        .cached_get(
            db,
            client,
            Some(&clients.finnhub_limiter),
            FetchSpec::new("finnhub", cache_key, url, ttl_secs, force_refresh),
            validator,
        )
        .await?;

    if !was_cached {
        let day = Utc::now().format("%Y-%m-%d").to_string();
        if let Err(e) = db.quota_increment("finnhub", &day).await {
            tracing::warn!(error = %e, "failed recording Finnhub quota usage");
        }
    }

    Ok(body)
}

pub async fn sync_quote(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<bool> {
    let sym = symbol.trim().to_uppercase();
    let encoded = urlencoding::encode(&sym);
    let url = format!("{FINNHUB_BASE}/quote?symbol={encoded}");
    let cache_key = format!("finnhub:quote:{sym}");
    let body = finnhub_get(
        clients,
        db,
        &cache_key,
        &url,
        TTL_QUOTE_SECS,
        force_refresh,
        |body| parse_quote_json(body, &sym).map(|_| ()),
    )
    .await?;

    if let Some(q) = parse_quote_json(&body, &sym)? {
        db.upsert_market_quote(&q).await?;
        Ok(true)
    } else {
        Ok(false)
    }
}

pub async fn sync_profile2(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<bool> {
    let sym = symbol.trim().to_uppercase();
    let encoded = urlencoding::encode(&sym);
    let url = format!("{FINNHUB_BASE}/stock/profile2?symbol={encoded}");
    let cache_key = format!("finnhub:profile2:{sym}");
    let body = finnhub_get(
        clients,
        db,
        &cache_key,
        &url,
        TTL_VALUATION_SECS,
        force_refresh,
        |body| parse_profile2_json(body, &sym).map(|_| ()),
    )
    .await?;

    if let Some(rec) = parse_profile2_json(&body, &sym)? {
        db.upsert_company_valuation(&rec).await?;
        Ok(true)
    } else {
        Ok(false)
    }
}

pub async fn sync_basic_financials(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<bool> {
    let sym = symbol.trim().to_uppercase();
    let encoded = urlencoding::encode(&sym);
    let url = format!("{FINNHUB_BASE}/stock/metric?symbol={encoded}&metric=all");
    let cache_key = format!("finnhub:metric:{sym}");
    let body = finnhub_get(
        clients,
        db,
        &cache_key,
        &url,
        TTL_VALUATION_SECS,
        force_refresh,
        |body| parse_basic_financials_json(body, &sym).map(|_| ()),
    )
    .await?;

    if let Some(rec) = parse_basic_financials_json(&body, &sym)? {
        db.upsert_company_valuation(&rec).await?;
        Ok(true)
    } else {
        Ok(false)
    }
}

pub async fn sync_recommendations(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<usize> {
    let sym = symbol.trim().to_uppercase();
    let encoded = urlencoding::encode(&sym);
    let url = format!("{FINNHUB_BASE}/stock/recommendation?symbol={encoded}");
    let cache_key = format!("finnhub:rec:{sym}");
    let body = finnhub_get(
        clients,
        db,
        &cache_key,
        &url,
        TTL_REC_SECS,
        force_refresh,
        |body| parse_recommendations_json(body, &sym).map(|_| ()),
    )
    .await?;

    let rows = parse_recommendations_json(&body, &sym)?;
    let n = rows.len();
    db.upsert_analyst_recommendations(&rows).await?;
    Ok(n)
}

pub async fn sync_earnings_surprises(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<usize> {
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

    let rows = parse_earnings_surprises_json(&body, &sym)?;
    let n = rows.len();
    db.upsert_earnings_records(&rows).await?;
    Ok(n)
}

pub async fn sync_earnings_calendar(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<usize> {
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

    let rows = parse_earnings_calendar_json(&body, &sym, &today)?;
    let n = rows.len();
    db.replace_upcoming_earnings_records(&sym, &rows).await?;

    // Persist daily EPS consensus snapshots for longitudinal revision momentum tracking
    let snaps: Vec<EpsEstimateSnapshotRecord> = rows
        .iter()
        .filter_map(|r| {
            let eps = r.estimate_eps?;
            let target_period = match (r.year, r.quarter) {
                (Some(y), Some(q)) => format!("{y}Q{q}"),
                _ => r.period.clone(),
            };
            Some(EpsEstimateSnapshotRecord {
                symbol: sym.clone(),
                target_period,
                captured_date: today.clone(),
                eps_estimate: eps,
                revenue_est: r.revenue_estimate,
            })
        })
        .collect();
    if !snaps.is_empty() {
        db.upsert_eps_estimate_snapshots(&snaps).await?;
    }

    Ok(n)
}

/// Syncs market-wide upcoming consensus EPS estimates across all tickers in 14-day forward chunks
/// (covering `today..today+125d`, staying under Finnhub's 1,500-row per-call cap) so any ad-hoc
/// stock accumulates daily `eps_estimate_snapshots` even when the local watchlist is empty.
/// Returns `Ok(0)` silently when `FINNHUB_API_KEY` is not configured.
pub async fn sync_market_earnings_calendar_snapshots(
    clients: &SourceClients,
    db: &Db,
    force_refresh: bool,
) -> Result<usize> {
    if clients.finnhub_http.is_none() {
        return Ok(0);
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
        return Ok(0);
    }

    let n = all_snaps.len();
    db.upsert_eps_estimate_snapshots(&all_snaps).await?;

    let prune_before = (today_dt - Duration::days(120))
        .format("%Y-%m-%d")
        .to_string();
    if let Err(e) = db.prune_old_eps_snapshots(&prune_before).await {
        tracing::warn!(error = %e, "failed pruning old EPS estimate snapshots");
    }

    Ok(n)
}

/// Syncs trailing 90 days of Finnhub company news in 15-day chunks (caching closed
/// historical windows for 30 days) with capped bisection on recent windows and company-name filtering.
pub async fn sync_company_news_90d(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    company_name: Option<&str>,
    force_refresh: bool,
) -> Result<usize> {
    let sym = symbol.trim().to_uppercase();
    let today = Utc::now().date_naive();
    let mut windows: Vec<(NaiveDate, NaiveDate, bool)> = Vec::new();

    let mut end = today;
    let earliest = today - Duration::days(FINNHUB_NEWS_LOOKBACK_DAYS);
    while end > earliest {
        let start = (end - Duration::days(FINNHUB_NEWS_CHUNK_DAYS - 1)).max(earliest);
        let is_current = end == today;
        windows.push((start, end, is_current));
        end = start - Duration::days(1);
    }

    let mut all_items: Vec<TextEvidenceRecord> = Vec::new();
    let mut queue: Vec<(NaiveDate, NaiveDate, bool, u8)> = windows
        .into_iter()
        .map(|(s, e, cur)| (s, e, cur, 0))
        .collect();
    let mut calls = 0usize;

    while let Some((start, end, is_current, depth)) = queue.pop() {
        if calls >= MAX_NEWS_CALLS_PER_SYNC && depth > 0 {
            continue;
        }
        let from_str = start.format("%Y-%m-%d").to_string();
        let to_str = end.format("%Y-%m-%d").to_string();
        let encoded = urlencoding::encode(&sym);
        let url =
            format!("{FINNHUB_BASE}/company-news?symbol={encoded}&from={from_str}&to={to_str}");
        let cache_key = format!("finnhub:news:{sym}:{from_str}:{to_str}");
        let ttl = if is_current {
            TTL_NEWS_RECENT_SECS
        } else {
            TTL_NEWS_HIST_SECS
        };
        let force = is_current && force_refresh;

        calls += 1;
        let body = finnhub_get(clients, db, &cache_key, &url, ttl, force, |body| {
            parse_company_news_with_raw_len(body, &sym, company_name, 500).map(|_| ())
        })
        .await?;
        let (raw_items, raw_api_count) =
            parse_company_news_with_raw_len(&body, &sym, company_name, 500)?;

        // Only bisect recent windows (within 30d) when both halves fit in the call budget
        let span_days = (end - start).num_days();
        let is_recent_win = (today - end).num_days() <= 30;
        if is_recent_win
            && calls + 2 <= MAX_NEWS_CALLS_PER_SYNC
            && raw_api_count >= FINNHUB_NEWS_TRUNCATION_CAP
            && span_days >= 3
            && depth < 1
        {
            let mid = start + Duration::days(span_days / 2);
            queue.push((mid + Duration::days(1), end, is_current, depth + 1));
            queue.push((start, mid, false, depth + 1));
        } else {
            all_items.extend(raw_items);
        }
    }

    let n = all_items.len();
    if n > 0 {
        db.upsert_text_evidence(&all_items).await?;
    }
    Ok(n)
}

pub fn parse_profile2_json(body: &str, symbol: &str) -> Result<Option<CompanyValuationRecord>> {
    let resp: FinnhubProfile2Resp = parse_source_json("finnhub", "profile2 JSON", body)?;

    let mcap = resp
        .market_capitalization
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|m| m * 1_000_000.0);
    let shares = resp
        .share_outstanding
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|s| s * 1_000_000.0);

    if mcap.is_none() && shares.is_none() && resp.finnhub_industry.is_none() {
        return Ok(None);
    }

    Ok(Some(CompanyValuationRecord {
        symbol: symbol.to_uppercase(),
        source: "finnhub".to_string(),
        currency: resp
            .currency
            .map(|c| c.trim().to_uppercase())
            .filter(|c| !c.is_empty()),
        finnhub_industry: resp
            .finnhub_industry
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        market_cap_usd: mcap,
        shares_outstanding: shares,
        pe_ttm: None,
        forward_pe: None,
        pb_annual: None,
        ev_to_fcf_ttm: None,
        ev_to_ebitda_ttm: None,
        operating_margin_ttm_pct: None,
        week_52_high: None,
        week_52_low: None,
        series_json: None,
        updated_at: Utc::now().timestamp(),
    }))
}

pub fn parse_basic_financials_json(
    body: &str,
    symbol: &str,
) -> Result<Option<CompanyValuationRecord>> {
    let root: Value = parse_source_json("finnhub", "basic financials JSON", body)?;

    let metric = root.get("metric").and_then(|v| v.as_object());
    let Some(m) = metric else {
        return Ok(None);
    };

    let pe_ttm = get_f64_any(m, &["peTTM", "peBasicExclExtraTTM", "peNormalizedAnnual"]);
    let forward_pe = get_f64_any(m, &["forwardPE"]);
    let pb_annual = get_f64_any(m, &["pbQuarterly", "pbAnnual", "pb"]);
    // EV/FCF is deliberately excluded: only equity P/FCF can supply an equity FCF yield.
    let pfcf_ttm = get_f64_any(m, &["pfcfShareTTM"]);
    let ev_to_ebitda_ttm = get_f64_any(
        m,
        &[
            "evEbitdaTTM",
            "enterpriseValueOverEbitdaTTM",
            "currentEv/ebitdaTTM",
        ],
    );
    let operating_margin_ttm_pct = get_f64_any(m, &["operatingMarginTTM", "operatingMarginAnnual"]);
    let week_52_high = get_f64_any(m, &["52WeekHigh"]);
    let week_52_low = get_f64_any(m, &["52WeekLow"]);
    let mcap = get_f64_any(m, &["marketCapitalization"]).map(|v| v * 1_000_000.0);

    let series = extract_metric_series(root.get("series"));
    let has_series = !series.pe.is_empty() || !series.pb.is_empty() || !series.ev_ebitda.is_empty();
    let series_json = if has_series {
        serde_json::to_string(&series).ok()
    } else {
        None
    };

    if pe_ttm.is_none()
        && forward_pe.is_none()
        && pb_annual.is_none()
        && pfcf_ttm.is_none()
        && ev_to_ebitda_ttm.is_none()
        && operating_margin_ttm_pct.is_none()
        && series_json.is_none()
    {
        return Ok(None);
    }

    Ok(Some(CompanyValuationRecord {
        symbol: symbol.to_uppercase(),
        source: "finnhub".to_string(),
        currency: None,
        finnhub_industry: None,
        market_cap_usd: mcap,
        shares_outstanding: None,
        pe_ttm,
        forward_pe,
        pb_annual,
        // Legacy storage field now carries only equity P/FCF, never EV/FCF.
        ev_to_fcf_ttm: pfcf_ttm,
        ev_to_ebitda_ttm,
        operating_margin_ttm_pct,
        week_52_high,
        week_52_low,
        series_json,
        updated_at: Utc::now().timestamp(),
    }))
}

fn get_f64_any(map: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<f64> {
    for k in keys {
        if let Some(val) = map.get(*k).and_then(|v| v.as_f64())
            && val.is_finite()
        {
            return Some(val);
        }
    }
    None
}

fn extract_metric_series(series_val: Option<&Value>) -> FinnhubMetricSeries {
    let mut out = FinnhubMetricSeries::default();
    let Some(series_obj) = series_val.and_then(|v| v.as_object()) else {
        return out;
    };

    // Prefer quarterly series (finer resolution across 5 years = ~20 points), fallback to annual
    let q_obj = series_obj.get("quarterly").and_then(|v| v.as_object());
    let a_obj = series_obj.get("annual").and_then(|v| v.as_object());

    out.pe = pick_series_points(q_obj, a_obj, &["pe"], 20);
    out.pb = pick_series_points(q_obj, a_obj, &["pb"], 20);
    out.ev_ebitda = pick_series_points(q_obj, a_obj, &["evEbitda", "ev/ebitda"], 20);
    out
}

fn pick_series_points(
    quarterly: Option<&serde_json::Map<String, Value>>,
    annual: Option<&serde_json::Map<String, Value>>,
    keys: &[&str],
    max_points: usize,
) -> Vec<(String, f64)> {
    let Some(cutoff) = Utc::now().date_naive().checked_sub_months(Months::new(60)) else {
        return Vec::new();
    };
    for obj in [quarterly, annual].into_iter().flatten() {
        for k in keys {
            if let Some(arr) = obj.get(*k).and_then(|v| v.as_array()) {
                let mut pts: Vec<(String, f64)> = arr
                    .iter()
                    .filter_map(|item| {
                        let period = item.get("period")?.as_str()?.trim().to_string();
                        let period_date = NaiveDate::parse_from_str(&period, "%Y-%m-%d").ok()?;
                        if period_date < cutoff {
                            return None;
                        }
                        let v = item.get("v")?.as_f64().filter(|x| x.is_finite())?;
                        Some((period, v))
                    })
                    .collect();
                if !pts.is_empty() {
                    pts.sort_by(|a, b| b.0.cmp(&a.0));
                    pts.truncate(max_points);
                    return pts;
                }
            }
        }
    }
    Vec::new()
}

pub fn parse_quote_json(body: &str, symbol: &str) -> Result<Option<MarketQuoteRecord>> {
    let resp: FinnhubQuoteResp = parse_source_json("finnhub", "quote JSON", body)?;

    let Some(price) = resp.c.filter(|v| v.is_finite() && *v > 0.0) else {
        return Ok(None);
    };

    Ok(Some(MarketQuoteRecord {
        symbol: symbol.to_uppercase(),
        source: "finnhub".to_string(),
        price,
        change: resp.d.filter(|v| v.is_finite()),
        change_pct: resp.dp.filter(|v| v.is_finite()),
        high: resp.h.filter(|v| v.is_finite() && *v > 0.0),
        low: resp.l.filter(|v| v.is_finite() && *v > 0.0),
        open: resp.o.filter(|v| v.is_finite() && *v > 0.0),
        prev_close: resp.pc.filter(|v| v.is_finite() && *v > 0.0),
        quote_ts: resp.t.filter(|t| *t > 0),
        updated_at: Utc::now().timestamp(),
    }))
}

pub fn parse_recommendations_json(
    body: &str,
    symbol: &str,
) -> Result<Vec<AnalystRecommendationRecord>> {
    let entries: Vec<FinnhubRecEntry> = parse_source_json("finnhub", "recommendations JSON", body)?;

    let now = Utc::now().timestamp();
    let sym = symbol.to_uppercase();
    let mut out: Vec<AnalystRecommendationRecord> = entries
        .into_iter()
        .filter(|e| !e.period.trim().is_empty())
        .map(|e| AnalystRecommendationRecord {
            symbol: sym.clone(),
            period: e.period.trim().to_string(),
            strong_buy: e.strong_buy.unwrap_or(0).max(0),
            buy: e.buy.unwrap_or(0).max(0),
            hold: e.hold.unwrap_or(0).max(0),
            sell: e.sell.unwrap_or(0).max(0),
            strong_sell: e.strong_sell.unwrap_or(0).max(0),
            updated_at: now,
        })
        .collect();

    out.sort_by(|a, b| b.period.cmp(&a.period));
    out.truncate(12);
    Ok(out)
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

pub fn parse_company_news_json(
    body: &str,
    symbol: &str,
    limit: usize,
) -> Result<Vec<TextEvidenceRecord>> {
    parse_company_news_json_filtered(body, symbol, None, limit)
}

pub fn parse_company_news_json_filtered(
    body: &str,
    symbol: &str,
    company_name: Option<&str>,
    limit: usize,
) -> Result<Vec<TextEvidenceRecord>> {
    Ok(parse_company_news_with_raw_len(body, symbol, company_name, limit)?.0)
}

fn parse_company_news_with_raw_len(
    body: &str,
    symbol: &str,
    company_name: Option<&str>,
    limit: usize,
) -> Result<(Vec<TextEvidenceRecord>, usize)> {
    let entries: Vec<FinnhubNewsEntry> = parse_source_json("finnhub", "company news JSON", body)?;
    let raw_len = entries.len();

    let sym = symbol.to_uppercase();
    let sym_low = sym.to_lowercase();
    let name_tokens: Vec<String> = company_name
        .map(|n| {
            n.to_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|t| t.len() >= 3)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();

    let mut out = Vec::new();

    for entry in entries {
        let Some(raw_headline) = entry.headline.filter(|h| !h.trim().is_empty()) else {
            continue;
        };
        let cleaned = clean_snippet(&raw_headline, 210);
        if cleaned.is_empty() {
            continue;
        }
        if company_name.is_some() && !headline_matches_ticker(&cleaned, &sym_low, &name_tokens) {
            continue;
        }
        let title_or_text = match entry
            .source
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(pub_name) => clean_snippet(&format!("[{pub_name}] {cleaned}"), 240),
            None => cleaned,
        };
        let unique = entry
            .id
            .map(|i| i.to_string())
            .or_else(|| entry.url.clone())
            .unwrap_or_else(|| title_or_text.clone());

        out.push(TextEvidenceRecord {
            id: evidence_id("finnhub", &unique),
            symbol: sym.clone(),
            source: "finnhub".to_string(),
            published_at: entry
                .datetime
                .filter(|t| *t > 0)
                .unwrap_or_else(|| Utc::now().timestamp()),
            title_or_text,
            url: entry.url.filter(|u| !u.trim().is_empty()),
        });
        if limit > 0 && out.len() >= limit {
            break;
        }
    }

    Ok((out, raw_len))
}

fn headline_matches_ticker(headline: &str, sym_low: &str, name_tokens: &[String]) -> bool {
    let tokens: Vec<&str> = headline
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.iter().any(|t| t.eq_ignore_ascii_case(sym_low)) {
        return true;
    }
    name_tokens
        .iter()
        .any(|nt| tokens.iter().any(|t| t.eq_ignore_ascii_case(nt)))
}
