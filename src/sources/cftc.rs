use chrono::Utc;
use serde::Deserialize;

use crate::db::Db;
use crate::db::repo::CftcCotRecord;
use crate::error::Result;
use crate::sources::{FetchSpec, SourceClients, parse_json_f64, parse_source_json};

/// CFTC Legacy Combined (Futures + Options) Socrata Open Data endpoint (zero-key public API).
const CFTC_LEGACY_COMBINED_URL: &str = "https://publicreporting.cftc.gov/resource/jun7-fc8e.json";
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
];

#[derive(Debug, Deserialize)]
struct CftcRow {
    cftc_contract_market_code: Option<String>,
    contract_market_name: Option<String>,
    market_and_exchange_names: Option<String>,
    report_date_as_yyyy_mm_dd: Option<String>,
    open_interest_all: Option<serde_json::Value>,
    noncomm_positions_long_all: Option<serde_json::Value>,
    noncomm_positions_short_all: Option<serde_json::Value>,
    comm_positions_long_all: Option<serde_json::Value>,
    comm_positions_short_all: Option<serde_json::Value>,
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

    let (body, _) = clients
        .cached_get(
            db,
            &clients.default_http,
            Some(&clients.cftc_limiter),
            FetchSpec::new("cftc_cot", &cache_key, &url, TTL_CFTC_SECS, force_refresh),
            |body| parse_cftc_cot_json(body).map(|_| ()),
        )
        .await?;

    parse_cftc_cot_json(&body)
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
        let report_date = if raw_date.len() >= 10 {
            raw_date[..10].to_string()
        } else {
            continue;
        };
        let Some(open_interest) = parse_json_f64(r.open_interest_all.as_ref()) else {
            continue;
        };
        let Some(noncomm_long) = parse_json_f64(r.noncomm_positions_long_all.as_ref()) else {
            continue;
        };
        let Some(noncomm_short) = parse_json_f64(r.noncomm_positions_short_all.as_ref()) else {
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
            comm_long: parse_json_f64(r.comm_positions_long_all.as_ref()),
            comm_short: parse_json_f64(r.comm_positions_short_all.as_ref()),
            updated_at: now,
        });
    }

    out.sort_by(|a, b| a.report_date.cmp(&b.report_date));
    Ok(out)
}
