use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;

use chrono::{Months, NaiveDate, Utc};
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Serialize};

use crate::db::Db;
use crate::db::repo::{AnalystRecommendationRecord, CompanyValuationRecord, MarketQuoteRecord};
use crate::error::Result;
use crate::sources::{SourceClients, deserialize_opt_f64, parse_source_json};

use super::client::{FINNHUB_BASE, finnhub_get, finnhub_query_symbol};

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
    let query_sym = finnhub_query_symbol(&sym);
    let encoded = urlencoding::encode(&query_sym);
    let url = format!("{FINNHUB_BASE}/quote?symbol={encoded}");
    let cache_key = format!("finnhub:quote:{query_sym}");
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
    let query_sym = finnhub_query_symbol(&sym);
    let encoded = urlencoding::encode(&query_sym);
    let url = format!("{FINNHUB_BASE}/stock/profile2?symbol={encoded}");
    let cache_key = format!("finnhub:profile2:{query_sym}");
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
    let query_sym = finnhub_query_symbol(&sym);
    let encoded = urlencoding::encode(&query_sym);
    let url = format!("{FINNHUB_BASE}/stock/metric?symbol={encoded}&metric=all");
    let cache_key = format!("finnhub:metric:{query_sym}");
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
    let query_sym = finnhub_query_symbol(&sym);
    let encoded = urlencoding::encode(&query_sym);
    let url = format!("{FINNHUB_BASE}/stock/recommendation?symbol={encoded}");
    let cache_key = format!("finnhub:rec:{query_sym}");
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

#[derive(Default, Deserialize)]
struct FinnhubBasicFinancialsResp {
    metric: Option<FinnhubMetricFields>,
    series: Option<FinnhubMetricSeriesSections>,
}

#[derive(Default, Deserialize)]
struct FinnhubMetricFields {
    #[serde(default, rename = "peTTM", deserialize_with = "deserialize_opt_f64")]
    pe_ttm: Option<f64>,
    #[serde(
        default,
        rename = "peBasicExclExtraTTM",
        deserialize_with = "deserialize_opt_f64"
    )]
    pe_basic_excl_extra_ttm: Option<f64>,
    #[serde(
        default,
        rename = "peNormalizedAnnual",
        deserialize_with = "deserialize_opt_f64"
    )]
    pe_normalized_annual: Option<f64>,
    #[serde(
        default,
        rename = "forwardPE",
        deserialize_with = "deserialize_opt_f64"
    )]
    forward_pe: Option<f64>,
    #[serde(
        default,
        rename = "pbQuarterly",
        deserialize_with = "deserialize_opt_f64"
    )]
    pb_quarterly: Option<f64>,
    #[serde(default, rename = "pbAnnual", deserialize_with = "deserialize_opt_f64")]
    pb_annual: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pb: Option<f64>,
    #[serde(
        default,
        rename = "pfcfShareTTM",
        deserialize_with = "deserialize_opt_f64"
    )]
    pfcf_share_ttm: Option<f64>,
    #[serde(
        default,
        rename = "evEbitdaTTM",
        deserialize_with = "deserialize_opt_f64"
    )]
    ev_ebitda_ttm: Option<f64>,
    #[serde(
        default,
        rename = "enterpriseValueOverEbitdaTTM",
        deserialize_with = "deserialize_opt_f64"
    )]
    enterprise_value_over_ebitda_ttm: Option<f64>,
    #[serde(
        default,
        rename = "currentEv/ebitdaTTM",
        deserialize_with = "deserialize_opt_f64"
    )]
    current_ev_ebitda_ttm: Option<f64>,
    #[serde(
        default,
        rename = "operatingMarginTTM",
        deserialize_with = "deserialize_opt_f64"
    )]
    operating_margin_ttm: Option<f64>,
    #[serde(
        default,
        rename = "operatingMarginAnnual",
        deserialize_with = "deserialize_opt_f64"
    )]
    operating_margin_annual: Option<f64>,
    #[serde(
        default,
        rename = "52WeekHigh",
        deserialize_with = "deserialize_opt_f64"
    )]
    week_52_high: Option<f64>,
    #[serde(
        default,
        rename = "52WeekLow",
        deserialize_with = "deserialize_opt_f64"
    )]
    week_52_low: Option<f64>,
    #[serde(
        default,
        rename = "marketCapitalization",
        deserialize_with = "deserialize_opt_f64"
    )]
    market_capitalization: Option<f64>,
}

#[derive(Default, Deserialize)]
struct FinnhubMetricSeriesSections {
    quarterly: Option<SelectedSeriesMap>,
    annual: Option<SelectedSeriesMap>,
}

#[derive(Deserialize)]
struct FinnhubSeriesPoint {
    period: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    v: Option<f64>,
}

#[derive(Default)]
struct SelectedSeriesMap(HashMap<String, Vec<FinnhubSeriesPoint>>);

impl<'de> Deserialize<'de> for SelectedSeriesMap {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct MapVisitor;
        impl<'de> Visitor<'de> for MapVisitor {
            type Value = SelectedSeriesMap;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("series section object")
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut out = HashMap::new();
                while let Some(key) = map.next_key::<Cow<'de, str>>()? {
                    if matches!(
                        key.as_ref(),
                        "peTTM" | "pe" | "pb" | "evEbitdaTTM" | "evEbitda" | "ev/ebitda"
                    ) {
                        if let Some(pts) = map.next_value::<Option<Vec<FinnhubSeriesPoint>>>()? {
                            out.insert(key.into_owned(), pts);
                        }
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(SelectedSeriesMap(out))
            }
        }
        deserializer.deserialize_map(MapVisitor)
    }
}

pub fn parse_basic_financials_json(
    body: &str,
    symbol: &str,
) -> Result<Option<CompanyValuationRecord>> {
    let root: FinnhubBasicFinancialsResp =
        parse_source_json("finnhub", "basic financials JSON", body)?;

    let Some(m) = root.metric else {
        return Ok(None);
    };

    let pe_ttm = m
        .pe_ttm
        .or(m.pe_basic_excl_extra_ttm)
        .or(m.pe_normalized_annual);
    let forward_pe = m.forward_pe;
    let pb_annual = m.pb_quarterly.or(m.pb_annual).or(m.pb);
    // EV/FCF is deliberately excluded: only equity P/FCF can supply an equity FCF yield.
    let pfcf_ttm = m.pfcf_share_ttm;
    let ev_to_ebitda_ttm = m
        .ev_ebitda_ttm
        .or(m.enterprise_value_over_ebitda_ttm)
        .or(m.current_ev_ebitda_ttm);
    let operating_margin_ttm_pct = m.operating_margin_ttm.or(m.operating_margin_annual);
    let week_52_high = m.week_52_high.filter(|v| *v > 0.0);
    let week_52_low = m.week_52_low.filter(|v| *v > 0.0);
    let mcap = m
        .market_capitalization
        .filter(|v| *v > 0.0)
        .map(|v| v * 1_000_000.0);

    let series = extract_metric_series(root.series.as_ref());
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

fn extract_metric_series(series: Option<&FinnhubMetricSeriesSections>) -> FinnhubMetricSeries {
    let mut out = FinnhubMetricSeries::default();
    let Some(s) = series else {
        return out;
    };
    let q_obj = s.quarterly.as_ref().map(|m| &m.0);
    let a_obj = s.annual.as_ref().map(|m| &m.0);

    out.pe = pick_series_points(q_obj, a_obj, &["peTTM", "pe"], 20);
    out.pb = pick_series_points(q_obj, a_obj, &["pb"], 20);
    out.ev_ebitda = pick_series_points(q_obj, a_obj, &["evEbitdaTTM", "evEbitda", "ev/ebitda"], 20);
    out
}

fn pick_series_points(
    quarterly: Option<&HashMap<String, Vec<FinnhubSeriesPoint>>>,
    annual: Option<&HashMap<String, Vec<FinnhubSeriesPoint>>>,
    keys: &[&str],
    max_points: usize,
) -> Vec<(String, f64)> {
    let Some(cutoff) = Utc::now().date_naive().checked_sub_months(Months::new(60)) else {
        return Vec::new();
    };
    for obj in [quarterly, annual].into_iter().flatten() {
        for k in keys {
            if let Some(arr) = obj.get(*k) {
                let mut pts: Vec<(String, f64)> = arr
                    .iter()
                    .filter_map(|item| {
                        let period = item.period.as_deref()?.trim().to_string();
                        let period_date = NaiveDate::parse_from_str(&period, "%Y-%m-%d").ok()?;
                        if period_date < cutoff {
                            return None;
                        }
                        let v = item.v?;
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
