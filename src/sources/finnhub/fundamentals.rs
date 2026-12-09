use chrono::{Months, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::db::Db;
use crate::db::repo::{AnalystRecommendationRecord, CompanyValuationRecord, MarketQuoteRecord};
use crate::error::Result;
use crate::sources::{SourceClients, parse_source_json};

use super::client::{FINNHUB_BASE, finnhub_get};

const TTL_QUOTE_SECS: i64 = 15 * 60;
const TTL_REC_SECS: i64 = 24 * 3_600;
const TTL_VALUATION_SECS: i64 = 24 * 3_600;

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

pub async fn fetch_quote(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<Option<MarketQuoteRecord>> {
    let sym = symbol.trim().to_uppercase();
    let encoded = urlencoding::encode(&sym);
    let url = format!("{FINNHUB_BASE}/quote?symbol={encoded}");
    let cache_key = format!("finnhub:quote:{sym}");
    finnhub_get(
        clients,
        db,
        &cache_key,
        &url,
        TTL_QUOTE_SECS,
        force_refresh,
        |body| parse_quote_json(body, &sym),
    )
    .await
}

pub async fn fetch_profile2(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<Option<CompanyValuationRecord>> {
    let sym = symbol.trim().to_uppercase();
    let encoded = urlencoding::encode(&sym);
    let url = format!("{FINNHUB_BASE}/stock/profile2?symbol={encoded}");
    let cache_key = format!("finnhub:profile2:{sym}");
    finnhub_get(
        clients,
        db,
        &cache_key,
        &url,
        TTL_VALUATION_SECS,
        force_refresh,
        |body| parse_profile2_json(body, &sym),
    )
    .await
}

pub async fn fetch_basic_financials(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<Option<CompanyValuationRecord>> {
    let sym = symbol.trim().to_uppercase();
    let encoded = urlencoding::encode(&sym);
    let url = format!("{FINNHUB_BASE}/stock/metric?symbol={encoded}&metric=all");
    let cache_key = format!("finnhub:metric:{sym}");
    finnhub_get(
        clients,
        db,
        &cache_key,
        &url,
        TTL_VALUATION_SECS,
        force_refresh,
        |body| parse_basic_financials_json(body, &sym),
    )
    .await
}

pub async fn fetch_recommendations(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<Vec<AnalystRecommendationRecord>> {
    let sym = symbol.trim().to_uppercase();
    let encoded = urlencoding::encode(&sym);
    let url = format!("{FINNHUB_BASE}/stock/recommendation?symbol={encoded}");
    let cache_key = format!("finnhub:rec:{sym}");
    finnhub_get(
        clients,
        db,
        &cache_key,
        &url,
        TTL_REC_SECS,
        force_refresh,
        |body| parse_recommendations_json(body, &sym),
    )
    .await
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
        equity_p_fcf_ttm: None,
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
    let week_52_high = get_f64_any(m, &["52WeekHigh"]).filter(|v| *v > 0.0);
    let week_52_low = get_f64_any(m, &["52WeekLow"]).filter(|v| *v > 0.0);
    let mcap = get_f64_any(m, &["marketCapitalization"])
        .filter(|v| *v > 0.0)
        .map(|v| v * 1_000_000.0);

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
        equity_p_fcf_ttm: pfcf_ttm,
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
        if let Some(val) = map.get(*k).and_then(serde_json::Value::as_f64)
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

    out.pe = pick_series_points(q_obj, a_obj, &["peTTM", "pe"], 20);
    out.pb = pick_series_points(q_obj, a_obj, &["pb"], 20);
    out.ev_ebitda = pick_series_points(q_obj, a_obj, &["evEbitdaTTM", "evEbitda", "ev/ebitda"], 20);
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
