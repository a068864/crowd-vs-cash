use std::collections::BTreeMap;

use chrono::{Duration, NaiveDate, Utc};
use serde::Deserialize;

use crate::db::Db;
use crate::db::repo::MacroSeriesObservationRecord;
use crate::error::{CvcError, Result};
use crate::sources::{FetchSpec, SourceClients, parse_source_json};

const FRED_BASE: &str = "https://api.stlouisfed.org/fred";
const CBOE_VIX_HISTORY_URL: &str =
    "https://cdn.cboe.com/api/global/us_indices/daily_prices/VIX_History.csv";
const CBOE_VIX3M_HISTORY_URL: &str =
    "https://cdn.cboe.com/api/global/us_indices/daily_prices/VIX3M_History.csv";
const TTL_FRED_SECS: i64 = 6 * 3_600;
const FRED_LOOKBACK_DAYS: i64 = 400;

#[derive(Debug, Clone, Copy)]
pub struct FredSeriesSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub category: &'static str,
    pub unit: &'static str,
    pub scale_divisor: f64,
}

/// Returns the unit normalization divisor for raw FRED observations.
/// `WTREGEN` and `WALCL` are reported by FRED in millions of USD and normalized to USD billions.
#[must_use]
pub fn fred_scale_divisor(series_id: &str) -> f64 {
    MACRO_FRED_SERIES
        .iter()
        .find(|s| s.id == series_id)
        .map_or(1.0, |s| s.scale_divisor)
}

pub const MACRO_FRED_SERIES: &[FredSeriesSpec] = &[
    FredSeriesSpec {
        id: "BAMLH0A0HYM2",
        label: "US High Yield OAS",
        category: "Rates & Credit",
        unit: "%",
        scale_divisor: 1.0,
    },
    FredSeriesSpec {
        id: "BAMLC0A0CM",
        label: "US IG Corporate OAS",
        category: "Rates & Credit",
        unit: "%",
        scale_divisor: 1.0,
    },
    FredSeriesSpec {
        id: "T10Y2Y",
        label: "10Y-2Y Treasury Spread",
        category: "Rates & Credit",
        unit: "%",
        scale_divisor: 1.0,
    },
    FredSeriesSpec {
        id: "T10Y3M",
        label: "10Y-3M Treasury Spread",
        category: "Rates & Credit",
        unit: "%",
        scale_divisor: 1.0,
    },
    FredSeriesSpec {
        id: "DFII10",
        label: "10Y TIPS Real Yield",
        category: "Rates & Credit",
        unit: "%",
        scale_divisor: 1.0,
    },
    FredSeriesSpec {
        id: "DGS5",
        label: "5-Year Treasury Constant Maturity Rate",
        category: "Rates & Credit",
        unit: "%",
        scale_divisor: 1.0,
    },
    FredSeriesSpec {
        id: "SOFR",
        label: "Secured Overnight Financing Rate",
        category: "Rates & Credit",
        unit: "%",
        scale_divisor: 1.0,
    },
    FredSeriesSpec {
        id: "IORB",
        label: "Interest on Reserve Balances",
        category: "Rates & Credit",
        unit: "%",
        scale_divisor: 1.0,
    },
    FredSeriesSpec {
        id: "T5YIFR",
        label: "5Y5Y Inflation Expectations",
        category: "Inflation",
        unit: "%",
        scale_divisor: 1.0,
    },
    FredSeriesSpec {
        id: "NFCI",
        label: "Chicago Fed NFCI",
        category: "Financial Conditions",
        unit: "index",
        scale_divisor: 1.0,
    },
    FredSeriesSpec {
        id: "VIXCLS",
        label: "Spot VIX",
        category: "Volatility",
        unit: "index",
        scale_divisor: 1.0,
    },
    FredSeriesSpec {
        id: "VIX3M",
        label: "3-Month VIX (VIX3M)",
        category: "Volatility",
        unit: "index",
        scale_divisor: 1.0,
    },
    FredSeriesSpec {
        id: "ICSA",
        label: "Initial Jobless Claims",
        category: "Labor",
        unit: "persons",
        scale_divisor: 1.0,
    },
    FredSeriesSpec {
        id: "CCSA",
        label: "Continued Jobless Claims",
        category: "Labor",
        unit: "persons",
        scale_divisor: 1.0,
    },
    FredSeriesSpec {
        id: "SAHMREALTIME",
        label: "Sahm Rule Recession Indicator",
        category: "Recession",
        unit: "pp",
        scale_divisor: 1.0,
    },
    FredSeriesSpec {
        id: "WALCL",
        label: "Fed Total Assets",
        category: "Liquidity",
        unit: "USD bn",
        scale_divisor: 1_000.0,
    },
    FredSeriesSpec {
        id: "RRPONTSYD",
        label: "Overnight Reverse Repo",
        category: "Liquidity",
        unit: "USD bn",
        scale_divisor: 1.0,
    },
    FredSeriesSpec {
        id: "WTREGEN",
        label: "Treasury General Account",
        category: "Liquidity",
        unit: "USD bn",
        scale_divisor: 1_000.0,
    },
];

/// FRED release IDs for major US macro catalyst releases.
/// FOMC is intentionally omitted: FRED release 101 (target range) emits daily calendar dates, not meeting days.
pub const FRED_MACRO_RELEASES: &[(u32, &str, &str)] = &[
    (10, "CPI", "Consumer Price Index"),
    (50, "NFP", "Employment Situation (NFP)"),
    (54, "PCE", "Personal Income & Outlays (PCE)"),
];

#[derive(Debug, Deserialize)]
struct FredReleaseDatesResponse {
    release_dates: Option<Vec<FredReleaseDateRow>>,
}

#[derive(Debug, Deserialize)]
struct FredReleaseDateRow {
    date: String,
}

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
    let now_ts = Utc::now().timestamp();
    let (rows, _) = clients
        .cached_get(
            db,
            &clients.http,
            Some(&clients.fred_limiter),
            FetchSpec::new("fred", &cache_key, &url, TTL_FRED_SECS, force_refresh),
            |body| parse_fred_observations_json(body, series_id, now_ts),
        )
        .await?;
    Ok(rows)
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
    let divisor = fred_scale_divisor(series_id);
    let mut by_date = BTreeMap::new();
    for observation in observations {
        let Ok(date) = NaiveDate::parse_from_str(&observation.date, "%Y-%m-%d") else {
            continue;
        };
        let Ok(raw_value) = observation.value.parse::<f64>() else {
            continue;
        };
        if !raw_value.is_finite() {
            continue;
        }
        let value = raw_value / divisor;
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

/// Fetches the next scheduled release date (>= `today`) for a FRED release ID.
/// Returns `Ok(None)` when no API key is configured or no upcoming date is listed.
pub async fn fetch_fred_next_release_date(
    clients: &SourceClients,
    db: &Db,
    release_id: u32,
    api_key: Option<&str>,
    today: NaiveDate,
    force_refresh: bool,
) -> Result<Option<NaiveDate>> {
    let Some(api_key) = api_key.filter(|key| !key.trim().is_empty()) else {
        return Ok(None);
    };
    fetch_fred_next_release_date_with_base(
        clients,
        db,
        FRED_BASE,
        release_id,
        api_key,
        today,
        force_refresh,
    )
    .await
}

#[doc(hidden)]
pub async fn fetch_fred_next_release_date_with_base(
    clients: &SourceClients,
    db: &Db,
    base_url: &str,
    release_id: u32,
    api_key: &str,
    today: NaiveDate,
    force_refresh: bool,
) -> Result<Option<NaiveDate>> {
    let start_str = today.format("%Y-%m-%d").to_string();
    let url = format!(
        "{}/release/dates?release_id={release_id}&api_key={}&file_type=json&include_release_dates_with_no_data=true&realtime_start={start_str}&sort_order=asc&limit=50",
        base_url.trim_end_matches('/'),
        urlencoding::encode(api_key),
    );
    let cache_key = format!("fred:release_dates:{release_id}:{start_str}:v1");
    let (dates, _) = clients
        .cached_get(
            db,
            &clients.http,
            Some(&clients.fred_limiter),
            FetchSpec::new("fred", &cache_key, &url, 24 * 3_600, force_refresh),
            parse_fred_release_dates_json,
        )
        .await?;
    Ok(dates.into_iter().find(|d| *d >= today))
}

pub fn parse_fred_release_dates_json(body: &str) -> Result<Vec<NaiveDate>> {
    let response: FredReleaseDatesResponse =
        parse_source_json("fred", "FRED release dates JSON", body)?;
    let rows = response.release_dates.ok_or_else(|| {
        CvcError::source(
            "fred",
            "FRED release dates response missing release_dates array",
        )
    })?;
    let mut dates: Vec<NaiveDate> = rows
        .into_iter()
        .filter_map(|r| NaiveDate::parse_from_str(&r.date, "%Y-%m-%d").ok())
        .collect();
    dates.sort();
    dates.dedup();
    Ok(dates)
}

/// Fetches daily Spot VIX closes directly from Cboe's free historical CSV (no 1-day FRED lag).
pub async fn fetch_cboe_vix_history(
    clients: &SourceClients,
    db: &Db,
    force_refresh: bool,
) -> Result<Vec<MacroSeriesObservationRecord>> {
    fetch_cboe_vix_history_from_url(clients, db, CBOE_VIX_HISTORY_URL, force_refresh).await
}

#[doc(hidden)]
pub async fn fetch_cboe_vix_history_from_url(
    clients: &SourceClients,
    db: &Db,
    url: &str,
    force_refresh: bool,
) -> Result<Vec<MacroSeriesObservationRecord>> {
    fetch_cboe_index_history_from_url(
        clients,
        db,
        url,
        "cboe:vix_history:v1",
        "VIXCLS",
        force_refresh,
    )
    .await
}

/// Fetches daily 3-Month VIX (`VIX3M`) closes directly from Cboe's free historical CSV.
pub async fn fetch_cboe_vix3m_history(
    clients: &SourceClients,
    db: &Db,
    force_refresh: bool,
) -> Result<Vec<MacroSeriesObservationRecord>> {
    fetch_cboe_vix3m_history_from_url(clients, db, CBOE_VIX3M_HISTORY_URL, force_refresh).await
}

#[doc(hidden)]
pub async fn fetch_cboe_vix3m_history_from_url(
    clients: &SourceClients,
    db: &Db,
    url: &str,
    force_refresh: bool,
) -> Result<Vec<MacroSeriesObservationRecord>> {
    fetch_cboe_index_history_from_url(
        clients,
        db,
        url,
        "cboe:vix3m_history:v1",
        "VIX3M",
        force_refresh,
    )
    .await
}

async fn fetch_cboe_index_history_from_url(
    clients: &SourceClients,
    db: &Db,
    url: &str,
    cache_key: &str,
    series_id: &str,
    force_refresh: bool,
) -> Result<Vec<MacroSeriesObservationRecord>> {
    let cutoff = Utc::now().date_naive() - Duration::days(FRED_LOOKBACK_DAYS);
    let now_ts = Utc::now().timestamp();
    let (rows, _) = clients
        .cached_get(
            db,
            &clients.http,
            None,
            FetchSpec::new("cboe", cache_key, url, TTL_FRED_SECS, force_refresh),
            |body| parse_cboe_index_csv(body, series_id, cutoff, now_ts),
        )
        .await?;
    Ok(rows)
}

/// Parses Cboe's `DATE,OPEN,HIGH,LOW,CLOSE` VIX CSV into `VIXCLS` observation records >= `cutoff`.
pub fn parse_cboe_vix_csv(
    body: &str,
    cutoff: NaiveDate,
    fetched_at: i64,
) -> Result<Vec<MacroSeriesObservationRecord>> {
    parse_cboe_index_csv(body, "VIXCLS", cutoff, fetched_at)
}

/// Parses a Cboe `DATE,OPEN,HIGH,LOW,CLOSE` volatility index CSV into observation records >= `cutoff`.
pub fn parse_cboe_index_csv(
    body: &str,
    series_id: &str,
    cutoff: NaiveDate,
    fetched_at: i64,
) -> Result<Vec<MacroSeriesObservationRecord>> {
    let mut by_date = BTreeMap::new();
    let mut saw_header = false;
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !saw_header && trimmed.to_ascii_uppercase().starts_with("DATE,") {
            saw_header = true;
            continue;
        }
        let cols: Vec<&str> = trimmed.split(',').collect();
        if cols.len() < 5 {
            continue;
        }
        let Ok(date) = NaiveDate::parse_from_str(cols[0].trim(), "%m/%d/%Y")
            .or_else(|_| NaiveDate::parse_from_str(cols[0].trim(), "%Y-%m-%d"))
        else {
            continue;
        };
        if date < cutoff {
            continue;
        }
        let Ok(close) = cols[4].trim().parse::<f64>() else {
            continue;
        };
        if !close.is_finite() || close <= 0.0 {
            continue;
        }
        let date_str = date.format("%Y-%m-%d").to_string();
        by_date.insert(
            date_str.clone(),
            MacroSeriesObservationRecord {
                series_id: series_id.to_string(),
                observation_date: date_str,
                value: close,
                fetched_at,
            },
        );
    }
    if by_date.is_empty() {
        return Err(CvcError::source(
            "cboe",
            format!("Cboe {series_id} CSV contained no valid recent close observations"),
        ));
    }
    Ok(by_date.into_values().collect())
}
