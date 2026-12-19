use std::collections::BTreeMap;

use chrono::Utc;
use serde::de::DeserializeOwned;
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
struct CftcCommonFields {
    cftc_contract_market_code: Option<String>,
    contract_market_name: Option<String>,
    market_and_exchange_names: Option<String>,
    report_date_as_yyyy_mm_dd: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    open_interest_all: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct CftcRow {
    #[serde(flatten)]
    common: CftcCommonFields,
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
    #[serde(flatten)]
    common: CftcCommonFields,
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
    #[serde(flatten)]
    common: CftcCommonFields,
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

fn cftc_socrata_url(base_url: &str, code: &str) -> String {
    let where_raw = format!("cftc_contract_market_code='{code}'");
    let where_clause = urlencoding::encode(&where_raw);
    format!(
        "{base_url}?$where={where_clause}&$order=report_date_as_yyyy_mm_dd%20DESC&$limit=60"
    )
}

fn extract_cftc_header(common: CftcCommonFields) -> Option<(String, String, String, f64)> {
    let code = common.cftc_contract_market_code?.trim().to_string();
    let raw_date = common.report_date_as_yyyy_mm_dd?;
    let report_date = raw_date
        .is_ascii()
        .then(|| raw_date.get(..10))
        .flatten()
        .and_then(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())?
        .format("%Y-%m-%d")
        .to_string();
    let open_interest = common.open_interest_all.filter(|v| *v > 0.0)?;
    let market_name = common
        .contract_market_name
        .filter(|s| !s.trim().is_empty())
        .or(common.market_and_exchange_names)
        .unwrap_or_else(|| code.clone())
        .trim()
        .to_string();
    Some((code, report_date, market_name, open_interest))
}

/// Fetches the last ~60 weekly CFTC Legacy Combined COT reports for a contract code.
pub async fn fetch_cftc_cot(
    clients: &SourceClients,
    db: &Db,
    contract_code: &str,
    force_refresh: bool,
) -> Result<Vec<CftcCotRecord>> {
    let code = contract_code.trim();
    let url = cftc_socrata_url(CFTC_LEGACY_COMBINED_URL, code);
    let cache_key = format!("cftc:cot:{code}");

    clients
        .get_cached_default(
            db,
            Some(&clients.cftc_limiter),
            FetchSpec::new("cftc_cot", &cache_key, &url, TTL_CFTC_SECS, force_refresh),
            parse_cftc_cot_json,
        )
        .await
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
    let url = cftc_socrata_url(base_url, code);
    let kind_str = kind.as_str();
    let cache_key = format!("cftc:{kind_str}_comb:{code}");

    clients
        .get_cached_default(
            db,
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
        .await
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
        let Some((contract_code, report_date, market_name, open_interest)) =
            extract_cftc_header(r.common)
        else {
            continue;
        };
        let Some(noncomm_long) = r.noncomm_positions_long_all.filter(|v| *v >= 0.0) else {
            continue;
        };
        let Some(noncomm_short) = r.noncomm_positions_short_all.filter(|v| *v >= 0.0) else {
            continue;
        };

        out.push(CftcCotRecord {
            contract_code,
            report_date,
            market_name,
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

type DetailedLegParts = (
    CftcCommonFields,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
);

fn parse_cftc_detailed_rows<R: DeserializeOwned>(
    source: &str,
    ctx: &str,
    kind: CftcDetailedKind,
    body: &str,
    extract: impl Fn(R) -> DetailedLegParts,
) -> Result<Vec<CftcCotRecord>> {
    let raw_rows: Vec<R> = parse_source_json(source, ctx, body)?;
    let now = Utc::now().timestamp();
    let mut out = Vec::with_capacity(raw_rows.len());

    for r in raw_rows {
        let (common, fast_long, fast_short, slow_long, slow_short) = extract(r);
        let Some((contract_code, report_date, market_name, open_interest)) =
            extract_cftc_header(common)
        else {
            continue;
        };
        let (Some(fl), Some(fs)) = (
            fast_long.filter(|v| *v >= 0.0),
            fast_short.filter(|v| *v >= 0.0),
        ) else {
            continue;
        };
        let sl = slow_long.filter(|v| *v >= 0.0);
        let ss = slow_short.filter(|v| *v >= 0.0);
        let slow_net = sl.zip(ss).map(|(l, s)| l - s);

        out.push(CftcCotRecord {
            contract_code,
            report_date,
            market_name,
            open_interest,
            noncomm_long: fl,
            noncomm_short: fs,
            noncomm_net: fl - fs,
            comm_long: sl,
            comm_short: ss,
            report_type: Some(kind.as_str().to_string()),
            fast_money_long: Some(fl),
            fast_money_short: Some(fs),
            fast_money_net: Some(fl - fs),
            slow_money_long: sl,
            slow_money_short: ss,
            slow_money_net: slow_net,
            updated_at: now,
        });
    }

    out.sort_by(|a, b| a.report_date.cmp(&b.report_date));
    Ok(out)
}

/// Pure JSON parser for CFTC Traders in Financial Futures (TFF) Socrata rows (`yw9f-hn96`).
pub fn parse_cftc_tff_json(body: &str) -> Result<Vec<CftcCotRecord>> {
    parse_cftc_detailed_rows(
        "cftc_tff",
        "CFTC TFF JSON",
        CftcDetailedKind::Tff,
        body,
        |r: CftcTffRow| {
            (
                r.common,
                r.lev_money_positions_long.or(r.lev_money_positions_long_all),
                r.lev_money_positions_short
                    .or(r.lev_money_positions_short_all),
                r.asset_mgr_positions_long.or(r.asset_mgr_positions_long_all),
                r.asset_mgr_positions_short
                    .or(r.asset_mgr_positions_short_all),
            )
        },
    )
}

/// Pure JSON parser for CFTC Disaggregated COT Socrata rows (`kh3c-gbw2`).
pub fn parse_cftc_disaggregated_json(body: &str) -> Result<Vec<CftcCotRecord>> {
    parse_cftc_detailed_rows(
        "cftc_disagg",
        "CFTC Disaggregated JSON",
        CftcDetailedKind::Disaggregated,
        body,
        |r: CftcDisaggRow| {
            (
                r.common,
                r.m_money_positions_long_all.or(r.m_money_positions_long),
                r.m_money_positions_short_all.or(r.m_money_positions_short),
                r.prod_merc_positions_long.or(r.prod_merc_positions_long_all),
                r.prod_merc_positions_short
                    .or(r.prod_merc_positions_short_all),
            )
        },
    )
}
