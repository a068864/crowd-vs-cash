use std::collections::BTreeMap;

use chrono::{Duration, NaiveDate, Utc};
use serde::Deserialize;

use crate::db::Db;
use crate::db::repo::MacroSeriesObservationRecord;
use crate::error::{CvcError, Result};
use crate::sources::{FetchSpec, SourceClients, parse_source_json};

const FRED_BASE: &str = "https://api.stlouisfed.org/fred";
const TTL_FRED_SECS: i64 = 6 * 3_600;
const FRED_LOOKBACK_DAYS: i64 = 400;

#[derive(Debug, Clone, Copy)]
pub struct FredSeriesSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub category: &'static str,
    pub unit: &'static str,
}

pub const MACRO_FRED_SERIES: &[FredSeriesSpec] = &[
    FredSeriesSpec {
        id: "BAMLH0A0HYM2",
        label: "US High Yield OAS",
        category: "Rates & Credit",
        unit: "%",
    },
    FredSeriesSpec {
        id: "T10Y2Y",
        label: "10Y-2Y Treasury Spread",
        category: "Rates & Credit",
        unit: "%",
    },
    FredSeriesSpec {
        id: "T10Y3M",
        label: "10Y-3M Treasury Spread",
        category: "Rates & Credit",
        unit: "%",
    },
    FredSeriesSpec {
        id: "DFII10",
        label: "10Y TIPS Real Yield",
        category: "Rates & Credit",
        unit: "%",
    },
    FredSeriesSpec {
        id: "T5YIFR",
        label: "5Y5Y Inflation Expectations",
        category: "Inflation",
        unit: "%",
    },
    FredSeriesSpec {
        id: "NFCI",
        label: "Chicago Fed NFCI",
        category: "Financial Conditions",
        unit: "index",
    },
    FredSeriesSpec {
        id: "ICSA",
        label: "Initial Jobless Claims",
        category: "Labor",
        unit: "persons",
    },
    FredSeriesSpec {
        id: "RRPONTSYD",
        label: "Overnight Reverse Repo",
        category: "Liquidity",
        unit: "USD bn",
    },
    FredSeriesSpec {
        id: "WTREGEN",
        label: "Treasury General Account",
        category: "Liquidity",
        unit: "USD bn",
    },
];

#[derive(Debug, Deserialize)]
struct FredObservationsResponse {
    observations: Option<Vec<FredObservation>>,
}

#[derive(Debug, Deserialize)]
struct FredObservation {
    date: String,
    value: String,
}

/// Fetches recent FRED observations. A missing key is an intentional, non-error skip.
pub async fn fetch_fred_series(
    clients: &SourceClients,
    db: &Db,
    series_id: &str,
    api_key: Option<&str>,
    force_refresh: bool,
) -> Result<Option<Vec<MacroSeriesObservationRecord>>> {
    let Some(api_key) = api_key.filter(|key| !key.trim().is_empty()) else {
        return Ok(None);
    };
    fetch_fred_series_with_base(clients, db, FRED_BASE, series_id, api_key, force_refresh)
        .await
        .map(Some)
}

#[doc(hidden)]
pub async fn fetch_fred_series_with_base(
    clients: &SourceClients,
    db: &Db,
    base_url: &str,
    series_id: &str,
    api_key: &str,
    force_refresh: bool,
) -> Result<Vec<MacroSeriesObservationRecord>> {
    let observation_start =
        (Utc::now().date_naive() - Duration::days(FRED_LOOKBACK_DAYS)).format("%Y-%m-%d");
    let url = format!(
        "{}/series/observations?series_id={}&api_key={}&file_type=json&observation_start={}&sort_order=asc",
        base_url.trim_end_matches('/'),
        urlencoding::encode(series_id),
        urlencoding::encode(api_key),
        observation_start,
    );
    let cache_key = format!("fred:observations:{series_id}:v1");
    let (body, _) = clients
        .cached_get(
            db,
            &clients.default_http,
            Some(&clients.fred_limiter),
            FetchSpec::new("fred", &cache_key, &url, TTL_FRED_SECS, force_refresh),
            |body| parse_fred_observations_json(body, series_id, 0).map(|_| ()),
        )
        .await?;
    parse_fred_observations_json(&body, series_id, Utc::now().timestamp())
}

pub fn parse_fred_observations_json(
    body: &str,
    series_id: &str,
    fetched_at: i64,
) -> Result<Vec<MacroSeriesObservationRecord>> {
    let response: FredObservationsResponse =
        parse_source_json("fred", "FRED observations JSON", body)?;
    let observations = response.observations.ok_or_else(|| {
        CvcError::source("fred", "FRED observations JSON missing observations array")
    })?;
    let mut by_date = BTreeMap::new();
    for observation in observations {
        let Ok(date) = NaiveDate::parse_from_str(&observation.date, "%Y-%m-%d") else {
            continue;
        };
        let Ok(value) = observation.value.parse::<f64>() else {
            continue;
        };
        if !value.is_finite() {
            continue;
        }
        by_date.insert(
            date.format("%Y-%m-%d").to_string(),
            MacroSeriesObservationRecord {
                series_id: series_id.to_string(),
                observation_date: date.format("%Y-%m-%d").to_string(),
                value,
                fetched_at,
            },
        );
    }
    Ok(by_date.into_values().collect())
}
