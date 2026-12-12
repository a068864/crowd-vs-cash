use std::collections::HashMap;

use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;

use crate::db::Db;
use crate::db::repo::EquityDailyPriceRecord;
use crate::error::{CvcError, Result};
use crate::sources::{FetchSpec, SourceClients, parse_source_json};

const TTL_YAHOO_CHART_SECS: i64 = 24 * 3_600;

#[derive(Debug, Deserialize)]
struct YahooChartResp {
    chart: Option<YahooChartBody>,
}

#[derive(Debug, Deserialize)]
struct YahooChartBody {
    #[serde(default)]
    result: Option<Vec<YahooChartResult>>,
    #[serde(default)]
    error: Option<YahooChartError>,
}

#[derive(Debug, Deserialize)]
struct YahooChartError {
    description: Option<String>,
}

#[derive(Debug, Deserialize)]
struct YahooChartResult {
    #[serde(default)]
    timestamp: Vec<i64>,
    #[serde(default)]
    indicators: YahooChartIndicators,
    #[serde(default)]
    events: Option<YahooChartEvents>,
}

#[derive(Debug, Default, Deserialize)]
struct YahooChartEvents {
    #[serde(default)]
    splits: HashMap<String, YahooSplitEvent>,
}

#[derive(Debug, Deserialize)]
struct YahooSplitEvent {
    date: i64,
    numerator: f64,
    denominator: f64,
}

#[derive(Debug, Default, Deserialize)]
struct YahooChartIndicators {
    #[serde(default)]
    quote: Vec<YahooChartQuote>,
    #[serde(default)]
    adjclose: Vec<YahooChartAdjClose>,
}

#[derive(Debug, Default, Deserialize)]
struct YahooChartQuote {
    #[serde(default)]
    close: Vec<Option<f64>>,
}

#[derive(Debug, Default, Deserialize)]
struct YahooChartAdjClose {
    #[serde(default)]
    adjclose: Vec<Option<f64>>,
}

/// Parses Yahoo Finance v8 daily chart JSON into split-adjusted closing prices (`close_usd`).
pub fn parse_yahoo_chart_daily_json(
    body: &str,
    symbol: &str,
    updated_at: i64,
) -> Result<Vec<EquityDailyPriceRecord>> {
    let resp: YahooChartResp = parse_source_json("yahoo_prices", "daily chart", body)?;
    let Some(chart) = resp.chart else {
        return Ok(Vec::new());
    };
    if let Some(err) = chart.error {
        return Err(CvcError::source(
            "yahoo_prices",
            err.description
                .unwrap_or_else(|| "yahoo chart API error".to_string()),
        ));
    }
    let Some(first) = chart.result.and_then(|mut r| r.drain(..).next()) else {
        return Ok(Vec::new());
    };
    let closes = first
        .indicators
        .quote
        .first()
        .map_or(&[][..], |q| q.close.as_slice());
    let adj_closes = first
        .indicators
        .adjclose
        .first()
        .map_or(&[][..], |a| a.adjclose.as_slice());

    let mut splits: Vec<(NaiveDate, f64)> = first
        .events
        .as_ref()
        .map(|ev| {
            ev.splits
                .values()
                .filter_map(|s| {
                    if !s.numerator.is_finite()
                        || !s.denominator.is_finite()
                        || s.numerator <= 0.0
                        || s.denominator <= 0.0
                    {
                        return None;
                    }
                    let ratio = s.numerator / s.denominator;
                    if !ratio.is_finite() || ratio <= 0.0 {
                        return None;
                    }
                    let dt = DateTime::from_timestamp(s.date, 0)?;
                    Some((dt.date_naive(), ratio))
                })
                .collect()
        })
        .unwrap_or_default();
    splits.sort_by_key(|(d, _)| *d);

    let mut by_date = std::collections::BTreeMap::<String, EquityDailyPriceRecord>::new();
    for (idx, &ts) in first.timestamp.iter().enumerate() {
        let Some(close) = closes
            .get(idx)
            .and_then(|v| *v)
            .filter(|v| v.is_finite() && *v > 0.0)
        else {
            continue;
        };
        let Some(dt) = DateTime::from_timestamp(ts, 0) else {
            continue;
        };
        let adj = adj_closes
            .get(idx)
            .and_then(|v| *v)
            .filter(|v| v.is_finite() && *v > 0.0);
        let trade_naive = dt.date_naive();
        let split_factor = splits
            .iter()
            .filter(|(sd, _)| *sd > trade_naive)
            .map(|(_, r)| *r)
            .product::<f64>();
        let split_factor = if split_factor.is_finite() && split_factor > 0.0 {
            split_factor
        } else {
            1.0
        };
        let trade_date = dt.format("%Y-%m-%d").to_string();
        by_date.insert(
            trade_date.clone(),
            EquityDailyPriceRecord {
                symbol: symbol.to_string(),
                trade_date,
                close_usd: close,
                adj_close_usd: adj,
                split_factor,
                source: "yahoo".to_string(),
                updated_at,
            },
        );
    }
    Ok(by_date.into_values().collect())
}

/// Best-effort fetch of 7y split-adjusted daily close history + split events from Yahoo Finance v8 chart JSON.
pub async fn fetch_yahoo_daily_prices_6y(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<Vec<EquityDailyPriceRecord>> {
    let yahoo_sym = symbol.trim().replace('.', "-");
    let encoded_sym = urlencoding::encode(&yahoo_sym);
    let url = format!(
        "https://query1.finance.yahoo.com/v8/finance/chart/{encoded_sym}?range=7y&interval=1d&events=splits"
    );
    let cache_key = format!("yahoo:chart7y:{}", symbol.trim().to_ascii_uppercase());
    let updated_at = Utc::now().timestamp();
    let sym_owned = symbol.trim().to_ascii_uppercase();
    let sym_ref = sym_owned.as_str();
    let (rows, _) = clients
        .cached_get(
            db,
            &clients.http,
            Some(&clients.social_limiter),
            FetchSpec::new(
                "yahoo_prices",
                &cache_key,
                &url,
                TTL_YAHOO_CHART_SECS,
                force_refresh,
            ),
            move |body| parse_yahoo_chart_daily_json(body, sym_ref, updated_at),
        )
        .await?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::parse_yahoo_chart_daily_json;

    #[test]
    fn parse_yahoo_chart_daily_json_skips_nulls_and_deduplicates_by_date() {
        let raw = r#"{
          "chart": {
            "result": [{
              "timestamp": [1609770600, 1609857000, 1609943400],
              "indicators": {
                "quote": [{"close": [13.10, null, 13.65]}],
                "adjclose": [{"adjclose": [13.05, 13.20, 13.60]}]
              }
            }],
            "error": null
          }
        }"#;
        let rows = parse_yahoo_chart_daily_json(raw, "NVDA", 123).expect("valid yahoo chart JSON");
        assert_eq!(rows.len(), 2, "null close row must be dropped: {rows:?}");
        assert_eq!(rows[0].trade_date, "2021-01-04");
        assert!((rows[0].close_usd - 13.10).abs() < 1e-9);
        assert_eq!(rows[0].adj_close_usd, Some(13.05));
        assert_eq!(rows[1].trade_date, "2021-01-06");
        assert!((rows[1].close_usd - 13.65).abs() < 1e-9);
        assert!((rows[1].split_factor - 1.0).abs() < 1e-9);
    }

    #[test]
    fn parse_yahoo_chart_daily_json_computes_cumulative_future_split_factor() {
        // 2021-01-04 (before 4:1 on 2021-07-20 and 10:1 on 2024-06-10) -> 40.0
        // 2022-01-04 (between 2021-07-20 and 2024-06-10) -> 10.0
        // 2024-06-10 (on split date) -> 1.0
        let raw = r#"{
          "chart": {
            "result": [{
              "timestamp": [1609770600, 1641306600, 1718026200],
              "indicators": {
                "quote": [{"close": [13.10, 29.0, 121.0]}],
                "adjclose": [{"adjclose": [13.05, 28.9, 121.0]}]
              },
              "events": {
                "splits": {
                  "1626787800": {"date": 1626787800, "numerator": 4, "denominator": 1},
                  "1718026200": {"date": 1718026200, "numerator": 10, "denominator": 1}
                }
              }
            }],
            "error": null
          }
        }"#;
        let rows = parse_yahoo_chart_daily_json(raw, "NVDA", 123).expect("valid yahoo chart JSON");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].trade_date, "2021-01-04");
        assert!((rows[0].split_factor - 40.0).abs() < 1e-9);
        assert_eq!(rows[1].trade_date, "2022-01-04");
        assert!((rows[1].split_factor - 10.0).abs() < 1e-9);
        assert_eq!(rows[2].trade_date, "2024-06-10");
        assert!((rows[2].split_factor - 1.0).abs() < 1e-9);
    }
}
