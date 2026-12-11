use std::collections::BTreeMap;

use chrono::Utc;
use serde::Deserialize;

use crate::db::Db;
use crate::db::repo::CftcCotRecord;
use crate::error::Result;
use crate::sources::{FetchSpec, SourceClients, deserialize_opt_f64, parse_source_json};

/// CFTC Legacy Combined (Futures + Options) Socrata Open Data endpoint (zero-key public API).
const CFTC_LEGACY_COMBINED_URL: &str = "https://publicreporting.cftc.gov/resource/jun7-fc8e.json";
/// CFTC Traders in Financial Futures (TFF) — Futures & Options Combined Socrata endpoint.
/// Matches Legacy Combined OI basis so `% OI` numerators and denominators align.
const CFTC_TFF_COMBINED_URL: &str = "https://publicreporting.cftc.gov/resource/yw9f-hn96.json";
/// CFTC Disaggregated Commitments of Traders — Futures & Options Combined Socrata endpoint.
/// Matches Legacy Combined OI basis so `% OI` numerators and denominators align.
const CFTC_DISAGGREGATED_COMBINED_URL: &str =
    "https://publicreporting.cftc.gov/resource/kh3c-gbw2.json";
const TTL_CFTC_SECS: i64 = 24 * 3_600;

/// Core macro futures contracts tracked in `macro_regime`.
pub const MACRO_COT_CONTRACTS: &[(&str, &str)] = &[
    ("13874A", "E-MINI S&P 500"),
    ("043602", "UST 10Y NOTE"),
    ("088691", "GOLD"),
    ("067651", "WTI CRUDE OIL"),
    ("098662", "US DOLLAR INDEX"),
    ("097741", "JAPANESE YEN"),
    ("042601", "UST 2Y NOTE"),
    ("1170E1", "VIX FUTURES"),
    ("085692", "COPPER"),
    ("239742", "E-MINI RUSSELL 2000"),
    ("209742", "NASDAQ-100 E-MINI"),
    ("134741", "3-MONTH SOFR"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CftcDetailedKind {
    /// Traders in Financial Futures Combined (`yw9f-hn96`): Leveraged Money vs. Asset Managers.
    Tff,
    /// Disaggregated Commodities Combined (`kh3c-gbw2`): Managed Money vs. Producer/Merchant.
    Disaggregated,
}

impl CftcDetailedKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tff => "tff",
            Self::Disaggregated => "disaggregated",
        }
    }

    #[must_use]
    pub fn from_str_code(raw: &str) -> Option<Self> {
        match raw {
            "tff" => Some(Self::Tff),
            "disaggregated" => Some(Self::Disaggregated),
            _ => None,
        }
    }

    #[must_use]
    pub fn fast_money_label(self) -> &'static str {
        match self {
            Self::Tff => "Leveraged Money",
            Self::Disaggregated => "Managed Money",
        }
    }

    #[must_use]
    pub fn slow_money_label(self) -> &'static str {
        match self {
            Self::Tff => "Asset Managers",
            Self::Disaggregated => "Producer/Merchant",
        }
    }
}

/// Maps each core macro CFTC contract code to either TFF (financials) or Disaggregated (commodities).
#[must_use]
pub fn detailed_report_kind(contract_code: &str) -> CftcDetailedKind {
    match contract_code.trim() {
        "088691" | "067651" | "085692" => CftcDetailedKind::Disaggregated,
        _ => CftcDetailedKind::Tff,
    }
}

#[derive(Debug, Deserialize)]
struct CftcRow {
    cftc_contract_market_code: Option<String>,
    contract_market_name: Option<String>,
    market_and_exchange_names: Option<String>,
    report_date_as_yyyy_mm_dd: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    open_interest_all: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    noncomm_positions_long_all: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    noncomm_positions_short_all: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    comm_positions_long_all: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    comm_positions_short_all: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct CftcTffRow {
    cftc_contract_market_code: Option<String>,
    contract_market_name: Option<String>,
    market_and_exchange_names: Option<String>,
    report_date_as_yyyy_mm_dd: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    open_interest_all: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    lev_money_positions_long: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    lev_money_positions_short: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    lev_money_positions_long_all: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    lev_money_positions_short_all: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    asset_mgr_positions_long: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    asset_mgr_positions_short: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    asset_mgr_positions_long_all: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    asset_mgr_positions_short_all: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct CftcDisaggRow {
    cftc_contract_market_code: Option<String>,
    contract_market_name: Option<String>,
    market_and_exchange_names: Option<String>,
    report_date_as_yyyy_mm_dd: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    open_interest_all: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    m_money_positions_long_all: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    m_money_positions_short_all: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    m_money_positions_long: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    m_money_positions_short: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    prod_merc_positions_long: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    prod_merc_positions_short: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    prod_merc_positions_long_all: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    prod_merc_positions_short_all: Option<f64>,
}

/// Fetches the last ~60 weekly CFTC Legacy Combined COT reports for a contract code.
pub async fn fetch_cftc_cot(
    clients: &SourceClients,
    db: &Db,
    contract_code: &str,
    force_refresh: bool,
) -> Result<Vec<CftcCotRecord>> {
    let code = contract_code.trim();
    let where_raw = format!("cftc_contract_market_code='{code}'");
    let where_clause = urlencoding::encode(&where_raw);
    let url = format!(
        "{CFTC_LEGACY_COMBINED_URL}?$where={where_clause}&$order=report_date_as_yyyy_mm_dd%20DESC&$limit=60"
    );
    let cache_key = format!("cftc:cot:{code}");

    let (rows, _) = clients
        .cached_get(
            db,
            &clients.http,
            Some(&clients.cftc_limiter),
            FetchSpec::new("cftc_cot", &cache_key, &url, TTL_CFTC_SECS, force_refresh),
            parse_cftc_cot_json,
        )
        .await?;

    Ok(rows)
}

/// Fetches the last ~60 weekly CFTC TFF (financials) or Disaggregated (commodities) COT reports
/// for a contract code to split fast money (Leveraged/Managed) vs. slow money (Asset Mgr/Prod-Merc).
pub async fn fetch_cftc_detailed_cot(
    clients: &SourceClients,
    db: &Db,
    contract_code: &str,
    force_refresh: bool,
) -> Result<Vec<CftcCotRecord>> {
    let code = contract_code.trim();
    let kind = detailed_report_kind(code);
    let base_url = match kind {
        CftcDetailedKind::Tff => CFTC_TFF_COMBINED_URL,
        CftcDetailedKind::Disaggregated => CFTC_DISAGGREGATED_COMBINED_URL,
    };
    let where_raw = format!("cftc_contract_market_code='{code}'");
    let where_clause = urlencoding::encode(&where_raw);
    let url = format!(
        "{base_url}?$where={where_clause}&$order=report_date_as_yyyy_mm_dd%20DESC&$limit=60"
    );
    let kind_str = kind.as_str();
    let cache_key = format!("cftc:{kind_str}_comb:{code}");

    let (rows, _) = clients
        .cached_get(
            db,
            &clients.http,
            Some(&clients.cftc_limiter),
            FetchSpec::new(
                "cftc_detailed",
                &cache_key,
                &url,
                TTL_CFTC_SECS,
                force_refresh,
            ),
            |body| match kind {
                CftcDetailedKind::Tff => parse_cftc_tff_json(body),
                CftcDetailedKind::Disaggregated => parse_cftc_disaggregated_json(body),
            },
        )
        .await?;

    Ok(rows)
}

/// Enriches Legacy Combined COT rows with matching TFF/Disaggregated positioning by `report_date`.
/// Detailed-only dates are omitted because their non-commercial fields are not legacy positioning.
#[must_use]
pub fn merge_legacy_and_detailed_cot(
    legacy_rows: Vec<CftcCotRecord>,
    detailed_rows: Vec<CftcCotRecord>,
) -> Vec<CftcCotRecord> {
    let mut by_date: BTreeMap<String, CftcCotRecord> = BTreeMap::new();
    for row in legacy_rows {
        by_date.insert(row.report_date.clone(), row);
    }
    for det in detailed_rows {
        if let Some(existing) = by_date.get_mut(&det.report_date) {
            existing.report_type = det.report_type.clone();
            existing.fast_money_long = det.fast_money_long;
            existing.fast_money_short = det.fast_money_short;
            existing.fast_money_net = det.fast_money_net;
            existing.slow_money_long = det.slow_money_long;
            existing.slow_money_short = det.slow_money_short;
            existing.slow_money_net = det.slow_money_net;
        }
    }
    by_date.into_values().collect()
}

/// Pure JSON parser for CFTC Legacy Combined Socrata rows.
pub fn parse_cftc_cot_json(body: &str) -> Result<Vec<CftcCotRecord>> {
    let raw_rows: Vec<CftcRow> = parse_source_json("cftc_cot", "CFTC COT JSON", body)?;

    let now = Utc::now().timestamp();
    let mut out = Vec::with_capacity(raw_rows.len());

    for r in raw_rows {
        let Some(code) = r.cftc_contract_market_code.map(|s| s.trim().to_string()) else {
            continue;
        };
        let Some(raw_date) = r.report_date_as_yyyy_mm_dd else {
            continue;
        };
        let report_date = match raw_date
            .is_ascii()
            .then(|| raw_date.get(..10))
            .flatten()
            .and_then(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        {
            Some(d) => d.format("%Y-%m-%d").to_string(),
            None => continue,
        };
        let Some(open_interest) = r.open_interest_all else {
            continue;
        };
        let Some(noncomm_long) = r.noncomm_positions_long_all.filter(|v| *v >= 0.0) else {
            continue;
        };
        let Some(noncomm_short) = r.noncomm_positions_short_all.filter(|v| *v >= 0.0) else {
            continue;
        };
        if open_interest <= 0.0 {
            continue;
        }
        let market_name = r
            .contract_market_name
            .filter(|s| !s.trim().is_empty())
            .or(r.market_and_exchange_names)
            .unwrap_or_else(|| code.clone());

        out.push(CftcCotRecord {
            contract_code: code,
            report_date,
            market_name: market_name.trim().to_string(),
            open_interest,
            noncomm_long,
            noncomm_short,
            noncomm_net: noncomm_long - noncomm_short,
            comm_long: r.comm_positions_long_all,
            comm_short: r.comm_positions_short_all,
            report_type: None,
            fast_money_long: None,
            fast_money_short: None,
            fast_money_net: None,
            slow_money_long: None,
            slow_money_short: None,
            slow_money_net: None,
            updated_at: now,
        });
    }

    out.sort_by(|a, b| a.report_date.cmp(&b.report_date));
    Ok(out)
}

/// Pure JSON parser for CFTC Traders in Financial Futures (TFF) Socrata rows (`yw9f-hn96`).
pub fn parse_cftc_tff_json(body: &str) -> Result<Vec<CftcCotRecord>> {
    let raw_rows: Vec<CftcTffRow> = parse_source_json("cftc_tff", "CFTC TFF JSON", body)?;

    let now = Utc::now().timestamp();
    let mut out = Vec::with_capacity(raw_rows.len());

    for r in raw_rows {
        let Some(code) = r.cftc_contract_market_code.map(|s| s.trim().to_string()) else {
            continue;
        };
        let Some(raw_date) = r.report_date_as_yyyy_mm_dd else {
            continue;
        };
        let report_date = match raw_date
            .is_ascii()
            .then(|| raw_date.get(..10))
            .flatten()
            .and_then(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        {
            Some(d) => d.format("%Y-%m-%d").to_string(),
            None => continue,
        };
        let Some(open_interest) = r.open_interest_all else {
            continue;
        };
        if open_interest <= 0.0 {
            continue;
        }
        let lev_long = r
            .lev_money_positions_long
            .or(r.lev_money_positions_long_all)
            .filter(|v| *v >= 0.0);
        let lev_short = r
            .lev_money_positions_short
            .or(r.lev_money_positions_short_all)
            .filter(|v| *v >= 0.0);
        let asset_long = r
            .asset_mgr_positions_long
            .or(r.asset_mgr_positions_long_all)
            .filter(|v| *v >= 0.0);
        let asset_short = r
            .asset_mgr_positions_short
            .or(r.asset_mgr_positions_short_all)
            .filter(|v| *v >= 0.0);

        let (Some(fl), Some(fs)) = (lev_long, lev_short) else {
            continue;
        };
        let slow_net = match (asset_long, asset_short) {
            (Some(sl), Some(ss)) => Some(sl - ss),
            _ => None,
        };
        let market_name = r
            .contract_market_name
            .filter(|s| !s.trim().is_empty())
            .or(r.market_and_exchange_names)
            .unwrap_or_else(|| code.clone());

        out.push(CftcCotRecord {
            contract_code: code,
            report_date,
            market_name: market_name.trim().to_string(),
            open_interest,
            noncomm_long: fl,
            noncomm_short: fs,
            noncomm_net: fl - fs,
            comm_long: asset_long,
            comm_short: asset_short,
            report_type: Some(CftcDetailedKind::Tff.as_str().to_string()),
            fast_money_long: Some(fl),
            fast_money_short: Some(fs),
            fast_money_net: Some(fl - fs),
            slow_money_long: asset_long,
            slow_money_short: asset_short,
            slow_money_net: slow_net,
            updated_at: now,
        });
    }

    out.sort_by(|a, b| a.report_date.cmp(&b.report_date));
    Ok(out)
}

/// Pure JSON parser for CFTC Disaggregated COT Socrata rows (`kh3c-gbw2`).
pub fn parse_cftc_disaggregated_json(body: &str) -> Result<Vec<CftcCotRecord>> {
    let raw_rows: Vec<CftcDisaggRow> =
        parse_source_json("cftc_disagg", "CFTC Disaggregated JSON", body)?;

    let now = Utc::now().timestamp();
    let mut out = Vec::with_capacity(raw_rows.len());

    for r in raw_rows {
        let Some(code) = r.cftc_contract_market_code.map(|s| s.trim().to_string()) else {
            continue;
        };
        let Some(raw_date) = r.report_date_as_yyyy_mm_dd else {
            continue;
        };
        let report_date = match raw_date
            .is_ascii()
            .then(|| raw_date.get(..10))
            .flatten()
            .and_then(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        {
            Some(d) => d.format("%Y-%m-%d").to_string(),
            None => continue,
        };
        let Some(open_interest) = r.open_interest_all else {
            continue;
        };
        if open_interest <= 0.0 {
            continue;
        }
        let mm_long = r
            .m_money_positions_long_all
            .or(r.m_money_positions_long)
            .filter(|v| *v >= 0.0);
        let mm_short = r
            .m_money_positions_short_all
            .or(r.m_money_positions_short)
            .filter(|v| *v >= 0.0);
        let pm_long = r
            .prod_merc_positions_long
            .or(r.prod_merc_positions_long_all)
            .filter(|v| *v >= 0.0);
        let pm_short = r
            .prod_merc_positions_short
            .or(r.prod_merc_positions_short_all)
            .filter(|v| *v >= 0.0);

        let (Some(fl), Some(fs)) = (mm_long, mm_short) else {
            continue;
        };
        let slow_net = match (pm_long, pm_short) {
            (Some(sl), Some(ss)) => Some(sl - ss),
            _ => None,
        };
        let market_name = r
            .contract_market_name
            .filter(|s| !s.trim().is_empty())
            .or(r.market_and_exchange_names)
            .unwrap_or_else(|| code.clone());

        out.push(CftcCotRecord {
            contract_code: code,
            report_date,
            market_name: market_name.trim().to_string(),
            open_interest,
            noncomm_long: fl,
            noncomm_short: fs,
            noncomm_net: fl - fs,
            comm_long: pm_long,
            comm_short: pm_short,
            report_type: Some(CftcDetailedKind::Disaggregated.as_str().to_string()),
            fast_money_long: Some(fl),
            fast_money_short: Some(fs),
            fast_money_net: Some(fl - fs),
            slow_money_long: pm_long,
            slow_money_short: pm_short,
            slow_money_net: slow_net,
            updated_at: now,
        });
    }

    out.sort_by(|a, b| a.report_date.cmp(&b.report_date));
    Ok(out)
}
