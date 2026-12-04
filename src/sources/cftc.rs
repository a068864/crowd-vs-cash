use chrono::Utc;
use serde::Deserialize;

use crate::db::repo::CftcCotRecord;
use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::SourceClients;

/// CFTC Legacy Combined (Futures + Options) Socrata Open Data endpoint (zero-key public API).
const CFTC_LEGACY_COMBINED_URL: &str = "https://publicreporting.cftc.gov/resource/jun7-fc8e.json";
const TTL_CFTC_SECS: i64 = 24 * 3_600;

/// Core macro futures contracts tracked in `macro_regime`.
pub const MACRO_COT_CONTRACTS: &[(&str, &str)] = &[
    ("13874A", "E-MINI S&P 500"),
    ("043602", "UST 10Y NOTE"),
    ("088691", "GOLD"),
    ("067651", "WTI CRUDE OIL"),
];

/// Maps common macro/commodity/crypto ETFs to their corresponding CFTC contract market code.
pub fn cot_contract_for_symbol(symbol: &str) -> Option<(&'static str, &'static str)> {
    match symbol.trim().to_uppercase().as_str() {
        "SPY" | "VOO" | "VTI" => Some(("13874A", "E-MINI S&P 500")),
        "QQQ" => Some(("209742", "NASDAQ MINI")),
        "TLT" => Some(("020601", "UST BOND")),
        "IEF" => Some(("043602", "UST 10Y NOTE")),
        "GLD" => Some(("088691", "GOLD")),
        "SLV" => Some(("084691", "SILVER")),
        "USO" => Some(("067651", "WTI CRUDE OIL")),
        "IBIT" => Some(("133741", "CME BITCOIN")),
        _ => None,
    }
}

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

/// Syncs the last ~60 weekly CFTC Legacy Combined COT reports for a contract code.
pub async fn sync_cftc_cot(
    clients: &SourceClients,
    db: &Db,
    contract_code: &str,
    force_refresh: bool,
) -> Result<usize> {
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
            "cftc_cot",
            &cache_key,
            &url,
            TTL_CFTC_SECS,
            force_refresh,
        )
        .await?;

    let rows = parse_cftc_cot_json(&body)?;
    let n = rows.len();
    db.upsert_cftc_cot_reports(&rows).await?;
    Ok(n)
}

/// Pure JSON parser for CFTC Legacy Combined Socrata rows.
pub fn parse_cftc_cot_json(body: &str) -> Result<Vec<CftcCotRecord>> {
    let raw_rows: Vec<CftcRow> = serde_json::from_str(body).map_err(|e| CvcError::Source {
        source_name: "cftc_cot".into(),
        message: format!("failed parsing CFTC COT JSON: {e}"),
    })?;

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
        let Some(open_interest) = parse_num(&r.open_interest_all) else {
            continue;
        };
        let Some(noncomm_long) = parse_num(&r.noncomm_positions_long_all) else {
            continue;
        };
        let Some(noncomm_short) = parse_num(&r.noncomm_positions_short_all) else {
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
            comm_long: parse_num(&r.comm_positions_long_all),
            comm_short: parse_num(&r.comm_positions_short_all),
            updated_at: now,
        });
    }

    out.sort_by(|a, b| a.report_date.cmp(&b.report_date));
    Ok(out)
}

fn parse_num(val: &Option<serde_json::Value>) -> Option<f64> {
    match val {
        Some(serde_json::Value::Number(n)) => n.as_f64().filter(|v| v.is_finite()),
        Some(serde_json::Value::String(s)) => {
            s.trim().replace(',', "").parse::<f64>().ok().filter(|v| v.is_finite())
        }
        _ => None,
    }
}
