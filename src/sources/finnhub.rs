use chrono::{Duration, Utc};
use serde::Deserialize;

use crate::db::repo::{
    AnalystRecommendationRecord, EarningsRecord, MarketQuoteRecord, TextEvidenceRecord,
};
use crate::db::Db;
use crate::error::{CvcError, Result, SourceErrorRecord};
use crate::sources::{clean_snippet, evidence_id, SourceClients};

const FINNHUB_BASE: &str = "https://finnhub.io/api/v1";
const TTL_QUOTE_SECS: i64 = 15 * 60;
const TTL_NEWS_SECS: i64 = 6 * 3_600;
const TTL_REC_SECS: i64 = 24 * 3_600;
const TTL_EARNINGS_SECS: i64 = 24 * 3_600;
const TTL_CALENDAR_SECS: i64 = 12 * 3_600;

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
    is_macro_etf: bool,
    force_refresh: bool,
) -> Vec<SourceErrorRecord> {
    if clients.finnhub_http.is_none() {
        return Vec::new();
    }

    let mut errors = Vec::new();
    let (quote_res, news_res, rec_res, earn_res, cal_res) = tokio::join!(
        sync_quote(clients, db, symbol, force_refresh),
        sync_company_news(clients, db, symbol, force_refresh),
        async {
            if !is_macro_etf {
                Some(sync_recommendations(clients, db, symbol, force_refresh).await)
            } else {
                None
            }
        },
        async {
            if !is_macro_etf {
                Some(sync_earnings_surprises(clients, db, symbol, force_refresh).await)
            } else {
                None
            }
        },
        async {
            if !is_macro_etf {
                Some(sync_earnings_calendar(clients, db, symbol, force_refresh).await)
            } else {
                None
            }
        }
    );

    if let Err(e) = quote_res {
        errors.push(SourceErrorRecord::new("finnhub_quote", e.to_string()));
    }
    if let Err(e) = news_res {
        errors.push(SourceErrorRecord::new("finnhub_news", e.to_string()));
    }
    if let Some(Err(e)) = rec_res {
        errors.push(SourceErrorRecord::new("finnhub_ratings", e.to_string()));
    }
    if let Some(Err(e)) = earn_res {
        errors.push(SourceErrorRecord::new("finnhub_earnings", e.to_string()));
    }
    if let Some(Err(e)) = cal_res {
        errors.push(SourceErrorRecord::new("finnhub_calendar", e.to_string()));
    }
    errors
}

async fn finnhub_get(
    clients: &SourceClients,
    db: &Db,
    cache_key: &str,
    url: &str,
    ttl_secs: i64,
    force_refresh: bool,
) -> Result<String> {
    let client = clients.finnhub_http.as_ref().ok_or_else(|| CvcError::Source {
        source_name: "finnhub".into(),
        message: "FINNHUB_API_KEY not configured".into(),
    })?;

    let (body, was_cached) = clients
        .cached_get(
            db,
            client,
            Some(&clients.finnhub_limiter),
            "finnhub",
            cache_key,
            url,
            ttl_secs,
            force_refresh,
        )
        .await?;

    if !was_cached {
        let day = Utc::now().format("%Y-%m-%d").to_string();
        let _ = db.quota_increment("finnhub", &day).await;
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
    let body = finnhub_get(clients, db, &cache_key, &url, TTL_QUOTE_SECS, force_refresh).await?;

    if let Some(q) = parse_quote_json(&body, &sym)? {
        let today = Utc::now().format("%Y-%m-%d").to_string();
        db.upsert_market_quote(&q).await?;
        db.upsert_daily_close_price(&sym, &today, q.price).await?;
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
    let body = finnhub_get(clients, db, &cache_key, &url, TTL_REC_SECS, force_refresh).await?;

    let rows = parse_recommendations_json(&body, &sym)?;
    let n = rows.len();
    db.upsert_analyst_recommendations(&rows).await?;

    if let Some(latest) = rows.first() {
        let total = latest.strong_buy + latest.buy + latest.hold + latest.sell + latest.strong_sell;
        if total > 0 {
            let buy_pct = ((latest.strong_buy + latest.buy) as f64 / total as f64) * 100.0;
            let today = Utc::now().format("%Y-%m-%d").to_string();
            db.upsert_daily_analyst_summary(&sym, &today, (buy_pct * 100.0).round() / 100.0, total)
                .await?;
        }
    }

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
    let body = finnhub_get(clients, db, &cache_key, &url, TTL_EARNINGS_SECS, force_refresh).await?;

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
    let to_date = (Utc::now() + Duration::days(105))
        .format("%Y-%m-%d")
        .to_string();
    let url = format!("{FINNHUB_BASE}/calendar/earnings?symbol={encoded}&from={today}&to={to_date}");
    let cache_key = format!("finnhub:cal:{sym}:{today}");
    let body = finnhub_get(clients, db, &cache_key, &url, TTL_CALENDAR_SECS, force_refresh).await?;

    let rows = parse_earnings_calendar_json(&body, &sym, &today)?;
    let n = rows.len();
    db.upsert_earnings_records(&rows).await?;
    Ok(n)
}

pub async fn sync_company_news(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<usize> {
    let sym = symbol.trim().to_uppercase();
    let encoded = urlencoding::encode(&sym);
    let today = Utc::now().format("%Y-%m-%d").to_string();
    let from_date = (Utc::now() - Duration::days(14))
        .format("%Y-%m-%d")
        .to_string();
    let url = format!("{FINNHUB_BASE}/company-news?symbol={encoded}&from={from_date}&to={today}");
    let cache_key = format!("finnhub:news:{sym}:{today}");
    let body = finnhub_get(clients, db, &cache_key, &url, TTL_NEWS_SECS, force_refresh).await?;

    let items = parse_company_news_json(&body, &sym, 10)?;
    let n = items.len();
    db.upsert_text_evidence(&items).await?;
    Ok(n)
}

pub fn parse_quote_json(body: &str, symbol: &str) -> Result<Option<MarketQuoteRecord>> {
    let resp: FinnhubQuoteResp = serde_json::from_str(body).map_err(|e| CvcError::Source {
        source_name: "finnhub".into(),
        message: format!("failed parsing quote JSON: {e}"),
    })?;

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
    let entries: Vec<FinnhubRecEntry> = serde_json::from_str(body).map_err(|e| CvcError::Source {
        source_name: "finnhub".into(),
        message: format!("failed parsing recommendations JSON: {e}"),
    })?;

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
    let entries: Vec<FinnhubSurpriseEntry> =
        serde_json::from_str(body).map_err(|e| CvcError::Source {
            source_name: "finnhub".into(),
            message: format!("failed parsing earnings JSON: {e}"),
        })?;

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
    let resp: FinnhubCalendarResp = serde_json::from_str(body).map_err(|e| CvcError::Source {
        source_name: "finnhub".into(),
        message: format!("failed parsing earnings calendar JSON: {e}"),
    })?;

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
            hour: e.hour.map(|h| h.trim().to_string()).filter(|h| !h.is_empty()),
            updated_at: now,
        })
        .collect();

    out.sort_by(|a, b| a.period.cmp(&b.period));
    out.truncate(4);
    Ok(out)
}

pub fn parse_company_news_json(
    body: &str,
    symbol: &str,
    limit: usize,
) -> Result<Vec<TextEvidenceRecord>> {
    let entries: Vec<FinnhubNewsEntry> =
        serde_json::from_str(body).map_err(|e| CvcError::Source {
            source_name: "finnhub".into(),
            message: format!("failed parsing company news JSON: {e}"),
        })?;

    let sym = symbol.to_uppercase();
    let mut out = Vec::new();

    for entry in entries {
        let Some(raw_headline) = entry.headline.filter(|h| !h.trim().is_empty()) else {
            continue;
        };
        let cleaned = clean_snippet(&raw_headline, 210);
        if cleaned.is_empty() {
            continue;
        }
        let title_or_text = match entry.source.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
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
            raw_tone: None,
        });
        if out.len() >= limit {
            break;
        }
    }

    Ok(out)
}
