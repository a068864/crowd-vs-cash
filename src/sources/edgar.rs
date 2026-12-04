use std::collections::HashMap;

use chrono::{Duration, Utc};
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::Deserialize;

use crate::db::repo::InsiderTxRecord;
use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::SourceClients;

const SEC_TICKERS_URL: &str = "https://www.sec.gov/files/company_tickers.json";
const TTL_TICKERS_SECS: i64 = 7 * 86_400;
const TTL_SUBMISSIONS_SECS: i64 = 24 * 3_600;
const TTL_FORM4_XML_SECS: i64 = 30 * 86_400;
const MAX_FORM4_FILINGS_PER_SYNC: usize = 20;

#[derive(Debug, Clone, Deserialize)]
struct SecTickerEntry {
    cik_str: u64,
    ticker: String,
    title: String,
}

#[derive(Debug, Deserialize)]
struct SubmissionsResp {
    filings: SubmissionsFilings,
}

#[derive(Debug, Deserialize)]
struct SubmissionsFilings {
    recent: RecentFilings,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecentFilings {
    accession_number: Vec<String>,
    filing_date: Vec<String>,
    form: Vec<String>,
    primary_document: Vec<String>,
}

/// Resolves a US equity ticker to `(10-digit zero-padded CIK, company name)`.
pub async fn resolve_cik_and_name(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
) -> Result<Option<(String, String)>> {
    let (body, _) = clients
        .cached_get(
            db,
            &clients.sec_http,
            Some(&clients.sec_limiter),
            "edgar",
            "sec:company_tickers",
            SEC_TICKERS_URL,
            TTL_TICKERS_SECS,
            false,
        )
        .await?;

    let map: HashMap<String, SecTickerEntry> =
        serde_json::from_str(&body).map_err(|e| CvcError::Source {
            source_name: "edgar".into(),
            message: format!("failed parsing company_tickers.json: {e}"),
        })?;

    let needle = symbol.trim().to_uppercase();
    for entry in map.values() {
        if entry.ticker.to_uppercase() == needle {
            return Ok(Some((format!("{:010}", entry.cik_str), entry.title.clone())));
        }
    }
    Ok(None)
}

/// Syncs Form 4 open-market insider transactions (`P` and `S` codes) from the last 90 days.
pub async fn sync_form4_transactions(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    cik_padded: &str,
    force_refresh: bool,
) -> Result<usize> {
    let url = format!("https://data.sec.gov/submissions/CIK{cik_padded}.json");
    let cache_key = format!("sec:submissions:{cik_padded}");
    let (body, _) = clients
        .cached_get(
            db,
            &clients.sec_http,
            Some(&clients.sec_limiter),
            "edgar",
            &cache_key,
            &url,
            TTL_SUBMISSIONS_SECS,
            force_refresh,
        )
        .await?;

    let subs: SubmissionsResp = serde_json::from_str(&body).map_err(|e| CvcError::Source {
        source_name: "edgar".into(),
        message: format!("failed parsing submissions JSON: {e}"),
    })?;

    let cutoff = (Utc::now() - Duration::days(95))
        .format("%Y-%m-%d")
        .to_string();
    let cik_num: u64 = cik_padded.parse().unwrap_or(0);
    let recent = subs.filings.recent;
    let total = recent
        .form
        .len()
        .min(recent.accession_number.len())
        .min(recent.filing_date.len())
        .min(recent.primary_document.len());

    let mut parsed_all: Vec<InsiderTxRecord> = Vec::new();
    let mut fetched_filings = 0usize;

    for i in 0..total {
        if fetched_filings >= MAX_FORM4_FILINGS_PER_SYNC {
            break;
        }
        let form = recent.form[i].trim();
        if form != "4" && form != "4/A" {
            continue;
        }
        let filing_date = recent.filing_date[i].trim();
        if filing_date < cutoff.as_str() {
            break;
        }

        let acc = recent.accession_number[i].trim();
        let acc_nodashes = acc.replace('-', "");
        let raw_doc = recent.primary_document[i].trim();
        // SEC often prefixes XSLT path like `xslF345X05/form4.xml`; strip directory prefix for raw XML.
        let xml_doc = raw_doc.rsplit('/').next().unwrap_or(raw_doc);
        if !xml_doc.to_lowercase().ends_with(".xml") {
            continue;
        }

        let doc_url = format!(
            "https://www.sec.gov/Archives/edgar/data/{cik_num}/{acc_nodashes}/{xml_doc}"
        );
        let doc_cache_key = format!("sec:form4:{acc}");
        fetched_filings += 1;

        match clients
            .cached_get(
                db,
                &clients.sec_http,
                Some(&clients.sec_limiter),
                "edgar",
                &doc_cache_key,
                &doc_url,
                TTL_FORM4_XML_SECS,
                false,
            )
            .await
        {
            Ok((xml, _)) => {
                let rows = parse_form4_xml(&xml, acc, symbol, filing_date);
                parsed_all.extend(rows);
            }
            Err(e) => {
                tracing::warn!(symbol, accession = acc, error = %e, "skipping unreadable Form 4 XML");
            }
        }
    }

    let count = parsed_all.len();
    db.upsert_insider_transactions(&parsed_all).await?;
    Ok(count)
}

/// Pure XML parser for SEC EDGAR Form 4 filings.
/// Extracts individual open-market purchases (`P`) and sales (`S`) from `<nonDerivativeTransaction>`,
/// preserving owner name, title, `10b5-1` indicator, shares, price, and USD value.
/// Explicitly ignores awards (`A`), exercises (`M`), tax withholdings (`F`), gifts (`G`), etc.
pub fn parse_form4_xml(
    xml: &str,
    accession_no: &str,
    symbol: &str,
    filing_date: &str,
) -> Vec<InsiderTxRecord> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut path: Vec<String> = Vec::new();
    let mut owner_name = String::new();
    let mut officer_title = String::new();
    let mut is_director = false;
    let mut is_officer = false;
    let mut is_ten_pct = false;
    let mut aff_10b5_1 = false;
    let mut footnotes_mention_10b5_1 = false;

    let mut in_nd_tx = false;
    let mut cur_date = String::new();
    let mut cur_code = String::new();
    let mut cur_shares: Option<f64> = None;
    let mut cur_price: Option<f64> = None;

    let mut out = Vec::new();
    let mut line_idx: i64 = 0;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if tag == "nonDerivativeTransaction" {
                    in_nd_tx = true;
                    cur_date.clear();
                    cur_code.clear();
                    cur_shares = None;
                    cur_price = None;
                }
                path.push(tag);
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if tag == "nonDerivativeTransaction" && in_nd_tx {
                    in_nd_tx = false;
                    let code = cur_code.trim().to_uppercase();
                    if code == "P" || code == "S" {
                        if let (Some(shares), Some(price)) = (cur_shares, cur_price) {
                            if shares > 0.0 && price > 0.0 {
                                let title = build_insider_title(
                                    &officer_title,
                                    is_officer,
                                    is_director,
                                    is_ten_pct,
                                );
                                let name = if owner_name.trim().is_empty() {
                                    "Unknown Insider".to_string()
                                } else {
                                    owner_name.trim().to_string()
                                };
                                let trade_date = if cur_date.trim().is_empty() {
                                    filing_date.to_string()
                                } else {
                                    cur_date.trim().to_string()
                                };
                                out.push(InsiderTxRecord {
                                    accession_no: accession_no.to_string(),
                                    line_idx,
                                    symbol: symbol.to_uppercase(),
                                    filing_date: filing_date.to_string(),
                                    trade_date,
                                    insider_name: name,
                                    insider_title: title,
                                    tx_code: code,
                                    shares,
                                    price,
                                    usd_value: shares * price,
                                    is_10b5_1: false, // backfilled after parsing full XML/footnotes
                                });
                                line_idx += 1;
                            }
                        }
                    }
                }
                path.pop();
            }
            Ok(Event::Text(e)) => {
                let text = match e.unescape() {
                    Ok(t) => t.trim().to_string(),
                    Err(_) => String::new(),
                };
                if text.is_empty() {
                    buf.clear();
                    continue;
                }

                let tail = path.last().map(|s| s.as_str()).unwrap_or("");
                let parent = if path.len() >= 2 {
                    path[path.len() - 2].as_str()
                } else {
                    ""
                };

                match tail {
                    "rptOwnerName" if owner_name.is_empty() => owner_name = text,
                    "officerTitle" if officer_title.is_empty() => officer_title = text,
                    "isDirector" => is_director = text == "1" || text.eq_ignore_ascii_case("true"),
                    "isOfficer" => is_officer = text == "1" || text.eq_ignore_ascii_case("true"),
                    "isTenPercentOwner" => {
                        is_ten_pct = text == "1" || text.eq_ignore_ascii_case("true")
                    }
                    "aff10b5One" => {
                        if text == "1" || text.eq_ignore_ascii_case("true") {
                            aff_10b5_1 = true;
                        }
                    }
                    "footnote" => {
                        let low = text.to_lowercase();
                        if low.contains("10b5-1") {
                            footnotes_mention_10b5_1 = true;
                        }
                    }
                    "transactionCode" if in_nd_tx => cur_code = text,
                    "value" if in_nd_tx => match parent {
                        "transactionDate" => cur_date = text,
                        "transactionShares" => {
                            cur_shares = text.replace(',', "").parse::<f64>().ok();
                        }
                        "transactionPricePerShare" => {
                            cur_price = text.replace(',', "").parse::<f64>().ok();
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    let is_10b5_1 = aff_10b5_1 || footnotes_mention_10b5_1;
    if is_10b5_1 {
        for r in &mut out {
            r.is_10b5_1 = true;
        }
    }
    out
}

fn build_insider_title(
    officer_title: &str,
    is_officer: bool,
    is_director: bool,
    is_ten_pct: bool,
) -> String {
    let mut parts = Vec::new();
    let ot = officer_title.trim();
    if !ot.is_empty() {
        parts.push(ot.to_string());
    } else if is_officer {
        parts.push("Officer".to_string());
    }
    if is_director {
        parts.push("Director".to_string());
    }
    if is_ten_pct {
        parts.push("10% Owner".to_string());
    }
    if parts.is_empty() {
        "Insider".to_string()
    } else {
        parts.join(", ")
    }
}
