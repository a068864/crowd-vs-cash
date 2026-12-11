use std::collections::BTreeMap;

use chrono::{Duration, NaiveDate, Utc};
use serde::Deserialize;

use crate::db::Db;
use crate::db::repo::MacroSeriesObservationRecord;
use crate::error::{CvcError, Result};
use crate::sources::fred::FredSeriesSpec;
use crate::sources::{FetchSpec, SourceClients, parse_source_json};

const TREASURY_FISCAL_BASE: &str =
    "https://api.fiscaldata.treasury.gov/services/api/fiscal_service";
const TTL_TREASURY_SECS: i64 = 6 * 3_600;
const TREASURY_LOOKBACK_DAYS: i64 = 400;

pub const TREASURY_DAILY_TGA_SPEC: FredSeriesSpec = FredSeriesSpec {
    id: "TREASURY_DAILY_TGA",
    label: "Daily TGA Balance (Treasury)",
    category: "Liquidity",
    unit: "USD bn",
    scale_divisor: 1_000.0,
};

pub const TREASURY_PUBLIC_DEBT_SPEC: FredSeriesSpec = FredSeriesSpec {
    id: "TREASURY_PUBLIC_DEBT",
    label: "US Public Debt (Daily)",
    category: "Liquidity",
    unit: "USD tn",
    scale_divisor: 1_000_000_000_000.0,
};

#[derive(Debug, Deserialize)]
struct FiscalDataResponse<T> {
    data: Option<Vec<T>>,
}

#[derive(Debug, Deserialize)]
struct OperatingCashRow {
    record_date: Option<String>,
    account_type: Option<String>,
    #[serde(default, deserialize_with = "crate::sources::deserialize_opt_f64")]
    open_today_bal: Option<f64>,
    #[serde(default, deserialize_with = "crate::sources::deserialize_opt_f64")]
    close_today_bal: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct DebtToPennyRow {
    record_date: Option<String>,
    #[serde(default, deserialize_with = "crate::sources::deserialize_opt_f64")]
    tot_pub_debt_out_amt: Option<f64>,
}

/// Fetches daily Treasury General Account (TGA) closing balances from the key-free
/// U.S. Treasury Fiscal Data API (`v1/accounting/dts/operating_cash_balance`), normalized to USD bn.
pub async fn fetch_daily_tga(
    clients: &SourceClients,
    db: &Db,
    force_refresh: bool,
) -> Result<Vec<MacroSeriesObservationRecord>> {
    let start_date =
        (Utc::now().date_naive() - Duration::days(TREASURY_LOOKBACK_DAYS)).format("%Y-%m-%d");
    let url = format!(
        "{TREASURY_FISCAL_BASE}/v1/accounting/dts/operating_cash_balance?fields=record_date,account_type,open_today_bal,close_today_bal&filter=record_date:gte:{start_date}&sort=-record_date&page[size]=2500",
    );
    let cache_key = "treasury:dts:tga:v1";
    let now_ts = Utc::now().timestamp();
    let (rows, _) = clients
        .cached_get(
            db,
            &clients.http,
            Some(&clients.cftc_limiter),
            FetchSpec::new(
                "treasury",
                cache_key,
                &url,
                TTL_TREASURY_SECS,
                force_refresh,
            ),
            |body| parse_treasury_tga_json(body, now_ts),
        )
        .await?;
    Ok(rows)
}

/// Fetches daily Total Public Debt Outstanding from the key-free
/// U.S. Treasury Fiscal Data API (`v2/accounting/od/debt_to_penny`), normalized to USD tn.
pub async fn fetch_daily_public_debt(
    clients: &SourceClients,
    db: &Db,
    force_refresh: bool,
) -> Result<Vec<MacroSeriesObservationRecord>> {
    let start_date =
        (Utc::now().date_naive() - Duration::days(TREASURY_LOOKBACK_DAYS)).format("%Y-%m-%d");
    let url = format!(
        "{TREASURY_FISCAL_BASE}/v2/accounting/od/debt_to_penny?fields=record_date,tot_pub_debt_out_amt&filter=record_date:gte:{start_date}&sort=-record_date&page[size]=400",
    );
    let cache_key = "treasury:od:debt_to_penny:v1";
    let now_ts = Utc::now().timestamp();
    let (rows, _) = clients
        .cached_get(
            db,
            &clients.http,
            Some(&clients.cftc_limiter),
            FetchSpec::new(
                "treasury",
                cache_key,
                &url,
                TTL_TREASURY_SECS,
                force_refresh,
            ),
            |body| parse_treasury_debt_json(body, now_ts),
        )
        .await?;
    Ok(rows)
}

/// Parses Treasury DTS Operating Cash Balance JSON into USD bn observations.
/// Handles both post-2022 `"Treasury General Account (TGA) Closing Balance"` rows (where the
/// balance is reported in `open_today_bal` in USD millions) and legacy `"Treasury General Account"`
/// rows (where closing balance is in `close_today_bal` in USD millions).
pub fn parse_treasury_tga_json(
    body: &str,
    fetched_at: i64,
) -> Result<Vec<MacroSeriesObservationRecord>> {
    let resp: FiscalDataResponse<OperatingCashRow> =
        parse_source_json("treasury", "Treasury DTS TGA JSON", body)?;
    let data = resp
        .data
        .ok_or_else(|| CvcError::source("treasury", "Treasury DTS response missing data array"))?;

    let mut by_date: BTreeMap<String, MacroSeriesObservationRecord> = BTreeMap::new();
    for row in data {
        let Some(date_raw) = row.record_date else {
            continue;
        };
        let Ok(date) = NaiveDate::parse_from_str(date_raw.trim(), "%Y-%m-%d") else {
            continue;
        };
        let acct = row.account_type.unwrap_or_default();
        let low = acct.to_ascii_lowercase();
        let is_tga_closing = low.contains("tga") && low.contains("closing")
            || low.contains("treasury general account") && low.contains("closing");
        if !is_tga_closing {
            continue;
        }

        let raw_millions = row.close_today_bal.or(row.open_today_bal);
        let Some(millions) = raw_millions.filter(|v| v.is_finite() && *v >= 0.0) else {
            continue;
        };
        let date_str = date.format("%Y-%m-%d").to_string();
        let rec = MacroSeriesObservationRecord {
            series_id: TREASURY_DAILY_TGA_SPEC.id.to_string(),
            observation_date: date_str.clone(),
            value: millions / 1_000.0,
            fetched_at,
        };
        by_date.insert(date_str, rec);
    }
    Ok(by_date.into_values().collect())
}

/// Parses Treasury Debt to the Penny JSON into USD trillion observations.
pub fn parse_treasury_debt_json(
    body: &str,
    fetched_at: i64,
) -> Result<Vec<MacroSeriesObservationRecord>> {
    let resp: FiscalDataResponse<DebtToPennyRow> =
        parse_source_json("treasury", "Treasury Debt to the Penny JSON", body)?;
    let data = resp
        .data
        .ok_or_else(|| CvcError::source("treasury", "Treasury Debt response missing data array"))?;

    let mut by_date: BTreeMap<String, MacroSeriesObservationRecord> = BTreeMap::new();
    for row in data {
        let Some(date_raw) = row.record_date else {
            continue;
        };
        let Ok(date) = NaiveDate::parse_from_str(date_raw.trim(), "%Y-%m-%d") else {
            continue;
        };
        let Some(usd) = row
            .tot_pub_debt_out_amt
            .filter(|v| v.is_finite() && *v > 0.0)
        else {
            continue;
        };
        let date_str = date.format("%Y-%m-%d").to_string();
        by_date.insert(
            date_str.clone(),
            MacroSeriesObservationRecord {
                series_id: TREASURY_PUBLIC_DEBT_SPEC.id.to_string(),
                observation_date: date_str,
                value: usd / 1_000_000_000_000.0,
                fetched_at,
            },
        );
    }
    Ok(by_date.into_values().collect())
}
