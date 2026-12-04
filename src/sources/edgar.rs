use std::collections::HashMap;

use chrono::{Duration, NaiveDate, Utc};
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::Deserialize;

use crate::db::repo::{InsiderTxRecord, SecXbrlQuarterRecord, TextEvidenceRecord};
use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::{evidence_id, SourceClients};

const SEC_TICKERS_URL: &str = "https://www.sec.gov/files/company_tickers.json";
const TTL_TICKERS_SECS: i64 = 7 * 86_400;
const TTL_SUBMISSIONS_SECS: i64 = 24 * 3_600;
const TTL_FORM4_XML_SECS: i64 = 30 * 86_400;
const TTL_XBRL_SECS: i64 = 7 * 86_400;
const MAX_FORM4_FILINGS_PER_SYNC: usize = 20;
const MAX_MATERIAL_FILINGS_PER_SYNC: usize = 10;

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
    #[serde(default)]
    items: Vec<serde_json::Value>,
    #[serde(default)]
    primary_doc_description: Vec<String>,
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

    // Extract recent material SEC filings (8-K, SC 13D/G, 10-Q/K) from the same cached submissions payload
    let material_items = extract_material_filings(&recent, symbol, cik_num);
    if !material_items.is_empty() {
        db.upsert_text_evidence(&material_items).await?;
    }

    Ok(count)
}

/// Pure extractor for recent material SEC filings (8-K, SC 13D/13G, 10-Q/10-K) from submissions JSON.
pub fn parse_submissions_material_filings(
    body: &str,
    symbol: &str,
    cik_num: u64,
) -> Result<Vec<TextEvidenceRecord>> {
    let subs: SubmissionsResp = serde_json::from_str(body).map_err(|e| CvcError::Source {
        source_name: "edgar".into(),
        message: format!("failed parsing submissions JSON: {e}"),
    })?;
    Ok(extract_material_filings(&subs.filings.recent, symbol, cik_num))
}

fn extract_material_filings(
    recent: &RecentFilings,
    symbol: &str,
    cik_num: u64,
) -> Vec<TextEvidenceRecord> {
    let cutoff = (Utc::now() - Duration::days(180))
        .format("%Y-%m-%d")
        .to_string();
    let total = recent
        .form
        .len()
        .min(recent.accession_number.len())
        .min(recent.filing_date.len())
        .min(recent.primary_document.len());

    let mut out = Vec::new();
    for i in 0..total {
        if out.len() >= MAX_MATERIAL_FILINGS_PER_SYNC {
            break;
        }
        let form = recent.form[i].trim();
        let is_material = matches!(
            form,
            "8-K" | "8-K/A" | "SC 13D" | "SC 13D/A" | "SC 13G" | "SC 13G/A" | "10-Q" | "10-K"
        );
        if !is_material {
            continue;
        }
        let filing_date = recent.filing_date[i].trim();
        if filing_date < cutoff.as_str() {
            break;
        }

        let acc = recent.accession_number[i].trim();
        let acc_nodashes = acc.replace('-', "");
        let doc = recent.primary_document[i].trim();
        let url = if !doc.is_empty() && cik_num > 0 {
            Some(format!(
                "https://www.sec.gov/Archives/edgar/data/{cik_num}/{acc_nodashes}/{doc}"
            ))
        } else {
            None
        };

        let items = recent
            .items
            .get(i)
            .map(extract_item_codes)
            .unwrap_or_default();
        let desc = recent
            .primary_doc_description
            .get(i)
            .map(|s| s.trim())
            .unwrap_or("");
        let label = format_material_filing_label(form, &items, desc);

        let published_at = NaiveDate::parse_from_str(filing_date, "%Y-%m-%d")
            .ok()
            .and_then(|d| d.and_hms_opt(16, 0, 0))
            .map(|dt| dt.and_utc().timestamp())
            .unwrap_or_else(|| Utc::now().timestamp());

        out.push(TextEvidenceRecord {
            id: evidence_id("sec_filing", acc),
            symbol: symbol.to_uppercase(),
            source: "sec_filing".to_string(),
            published_at,
            title_or_text: label,
            url,
            raw_tone: None,
        });
    }
    out
}

fn extract_item_codes(val: &serde_json::Value) -> Vec<String> {
    match val {
        serde_json::Value::Array(arr) => arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect(),
        serde_json::Value::String(s) => s
            .split(',')
            .map(|part| part.trim().to_string())
            .filter(|part| !part.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn format_material_filing_label(form: &str, items: &[String], desc: &str) -> String {
    if form.starts_with("8-K") && !items.is_empty() {
        let decoded: Vec<String> = items
            .iter()
            .filter_map(|code| {
                let c = code.trim();
                if c.is_empty() {
                    return None;
                }
                let meaning = match c {
                    "1.01" => "Material Agreement",
                    "1.02" => "Termination of Material Agreement",
                    "1.03" => "Bankruptcy/Receivership",
                    "1.05" => "Cybersecurity Incident",
                    "2.01" => "Acquisition/Disposition",
                    "2.02" => "Earnings / Results of Operations",
                    "2.05" => "Restructuring / Exit Costs",
                    "2.06" => "Material Impairment",
                    "3.02" => "Unregistered Equity Sales",
                    "4.01" => "Auditor Change",
                    "4.02" => "Non-Reliance on Financials",
                    "5.02" => "Officer/Director Change",
                    "5.07" => "Shareholder Vote",
                    "7.01" => "Reg FD Disclosure",
                    "8.01" => "Other Material Events",
                    "9.01" => "Financial Exhibits",
                    _ => "",
                };
                if meaning.is_empty() {
                    Some(c.to_string())
                } else {
                    Some(format!("{c} {meaning}"))
                }
            })
            .collect();
        if !decoded.is_empty() {
            return format!("{form}: {}", decoded.join(", "));
        }
    }

    match form {
        "SC 13D" | "SC 13D/A" => format!("{form}: Activist / >5% Beneficial Ownership Filing"),
        "SC 13G" | "SC 13G/A" => format!("{form}: Passive >5% Beneficial Ownership Filing"),
        "10-Q" => "10-Q: Quarterly Financial Report".to_string(),
        "10-K" => "10-K: Annual Financial Report".to_string(),
        _ if !desc.is_empty() && !desc.eq_ignore_ascii_case(form) => format!("{form}: {desc}"),
        _ => format!("{form} SEC Filing"),
    }
}

/// Syncs official GAAP/IFRS actual quarterly & annual revenue and diluted EPS from SEC EDGAR XBRL Company Facts.
pub async fn sync_xbrl_company_facts(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    cik_padded: &str,
    force_refresh: bool,
) -> Result<usize> {
    let url = format!("https://data.sec.gov/api/xbrl/companyfacts/CIK{cik_padded}.json");
    let cache_key = format!("sec:xbrl:{cik_padded}");
    let (body, _) = clients
        .cached_get(
            db,
            &clients.sec_http,
            Some(&clients.sec_limiter),
            "edgar_xbrl",
            &cache_key,
            &url,
            TTL_XBRL_SECS,
            force_refresh,
        )
        .await?;

    let rows = parse_xbrl_company_facts_json(&body, symbol)?;
    let n = rows.len();
    db.upsert_sec_xbrl_quarters(&rows).await?;
    Ok(n)
}

#[derive(Debug, Deserialize)]
struct XbrlFactEntry {
    start: Option<String>,
    end: Option<String>,
    val: Option<f64>,
    fp: Option<String>,
    form: Option<String>,
    filed: Option<String>,
    frame: Option<String>,
}

const REVENUE_CONCEPTS: &[&str] = &[
    "Revenues",
    "RevenueFromContractWithCustomerExcludingAssessedTax",
    "RevenueFromContractWithCustomerIncludingAssessedTax",
    "SalesRevenueNet",
    "RevenueFromContractWithCustomer",
    "Revenue",
];

const EPS_CONCEPTS: &[&str] = &[
    "EarningsPerShareDiluted",
    "DilutedEarningsLossPerShare",
];

/// Pure parser for SEC EDGAR XBRL `companyfacts` JSON.
/// Extracts single-quarter (`Q1`–`Q4`, 60–115d duration) and annual (`FY`, 330–400d duration)
/// actual GAAP/IFRS revenue and diluted EPS, deduplicating by `(period_end, fiscal_period)`
/// and keeping the most recently filed values.
pub fn parse_xbrl_company_facts_json(
    body: &str,
    symbol: &str,
) -> Result<Vec<SecXbrlQuarterRecord>> {
    let root: serde_json::Value = serde_json::from_str(body).map_err(|e| CvcError::Source {
        source_name: "edgar_xbrl".into(),
        message: format!("failed parsing XBRL companyfacts JSON: {e}"),
    })?;

    let facts = match root.get("facts") {
        Some(f) => f,
        None => return Ok(Vec::new()),
    };

    // Map (period_end, fiscal_period) -> (form, filed_date, revenue_usd, revenue_filed, eps_diluted, eps_filed)
    let mut buckets: HashMap<(String, String), (String, String, Option<f64>, String, Option<f64>, String)> =
        HashMap::new();

    for taxonomy in ["us-gaap", "ifrs-full"] {
        let Some(tax_obj) = facts.get(taxonomy).and_then(|v| v.as_object()) else {
            continue;
        };

        for concept in REVENUE_CONCEPTS {
            if let Some(entries) = extract_unit_entries(tax_obj.get(*concept), &["USD"]) {
                for e in entries {
                    let Some((end, fp, form, filed, val)) = classify_xbrl_entry(&e) else {
                        continue;
                    };
                    let entry = buckets.entry((end, fp)).or_insert_with(|| {
                        (form.clone(), filed.clone(), None, String::new(), None, String::new())
                    });
                    if entry.2.is_none() || filed >= entry.3 {
                        entry.2 = Some(val);
                        entry.3 = filed.clone();
                        if filed >= entry.1 {
                            entry.0 = form;
                            entry.1 = filed;
                        }
                    }
                }
            }
        }

        for concept in EPS_CONCEPTS {
            if let Some(entries) = extract_unit_entries(tax_obj.get(*concept), &["USD/shares"]) {
                for e in entries {
                    let Some((end, fp, form, filed, val)) = classify_xbrl_entry(&e) else {
                        continue;
                    };
                    let entry = buckets.entry((end, fp)).or_insert_with(|| {
                        (form.clone(), filed.clone(), None, String::new(), None, String::new())
                    });
                    if entry.4.is_none() || filed >= entry.5 {
                        entry.4 = Some(val);
                        entry.5 = filed.clone();
                        if filed >= entry.1 {
                            entry.0 = form;
                            entry.1 = filed;
                        }
                    }
                }
            }
        }
    }

    let now = Utc::now().timestamp();
    let sym = symbol.to_uppercase();
    let mut quarterly: Vec<SecXbrlQuarterRecord> = Vec::new();
    let mut annual: Vec<SecXbrlQuarterRecord> = Vec::new();

    for ((period_end, fiscal_period), (form, filed_date, revenue_usd, _, eps_diluted, _)) in buckets {
        let rec = SecXbrlQuarterRecord {
            symbol: sym.clone(),
            period_end,
            fiscal_period: fiscal_period.clone(),
            form,
            revenue_usd,
            eps_diluted,
            filed_date: if filed_date.is_empty() {
                None
            } else {
                Some(filed_date)
            },
            updated_at: now,
        };
        if fiscal_period == "FY" {
            annual.push(rec);
        } else {
            quarterly.push(rec);
        }
    }

    quarterly.sort_by(|a, b| b.period_end.cmp(&a.period_end));
    quarterly.truncate(12);
    annual.sort_by(|a, b| b.period_end.cmp(&a.period_end));
    annual.truncate(3);

    let mut combined = quarterly;
    combined.extend(annual);
    combined.sort_by(|a, b| b.period_end.cmp(&a.period_end));
    Ok(combined)
}

fn extract_unit_entries(
    concept_val: Option<&serde_json::Value>,
    unit_keys: &[&str],
) -> Option<Vec<XbrlFactEntry>> {
    let units = concept_val?.get("units")?.as_object()?;
    for key in unit_keys {
        if let Some(arr) = units.get(*key) {
            if let Ok(entries) = serde_json::from_value::<Vec<XbrlFactEntry>>(arr.clone()) {
                return Some(entries);
            }
        }
    }
    None
}

fn classify_xbrl_entry(e: &XbrlFactEntry) -> Option<(String, String, String, String, f64)> {
    let val = e.val.filter(|v| v.is_finite())?;
    let form = e.form.as_deref()?.trim();
    if !matches!(form, "10-Q" | "10-K" | "10-Q/A" | "10-K/A" | "20-F") {
        return None;
    }
    let start_str = e.start.as_deref()?.trim();
    let end_str = e.end.as_deref()?.trim();
    let start = NaiveDate::parse_from_str(start_str, "%Y-%m-%d").ok()?;
    let end = NaiveDate::parse_from_str(end_str, "%Y-%m-%d").ok()?;
    let days = (end - start).num_days();

    let raw_fp = e.fp.as_deref().unwrap_or("").trim().to_uppercase();
    let frame = e.frame.as_deref().unwrap_or("").trim().to_uppercase();

    let fiscal_period = if (60..=115).contains(&days) {
        if matches!(raw_fp.as_str(), "Q1" | "Q2" | "Q3" | "Q4") {
            raw_fp
        } else if frame.ends_with("Q4") || raw_fp == "FY" {
            "Q4".to_string()
        } else if frame.ends_with("Q1") {
            "Q1".to_string()
        } else if frame.ends_with("Q2") {
            "Q2".to_string()
        } else if frame.ends_with("Q3") {
            "Q3".to_string()
        } else {
            "Q".to_string()
        }
    } else if (330..=400).contains(&days) && (form.starts_with("10-K") || form == "20-F") {
        "FY".to_string()
    } else {
        // Skip 6-month / 9-month YTD cumulative figures
        return None;
    };

    let filed = e.filed.clone().unwrap_or_default();
    Some((end_str.to_string(), fiscal_period, form.to_string(), filed, val))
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
