use std::collections::HashMap;

use chrono::{Duration, Utc};
use serde::Deserialize;

use crate::db::Db;
use crate::db::repo::{InsiderSyncMetaRecord, InsiderTxRecord, TextEvidenceRecord};
use crate::error::Result;
use crate::sources::{FetchSpec, SourceClients, clean_snippet, evidence_id, parse_source_json};

use super::filings::{
    extract_8k_one_line_summary, extract_exhibit_99_1_headline,
    extract_material_filings_from_entries, find_exhibit_99_1_href, is_priority_8k_item,
    truncate_utf8_bytes,
};
use super::form4::{dedup_form4_transactions, normalize_cik_10, parse_form4_xml_strict};
use super::xbrl::parse_xbrl_company_facts_json;
use super::{
    FilingIndexEntry, MAX_8K_SUMMARIES_PER_SYNC, MAX_EX99_1_SLICE_BYTES, MAX_FORM4_XML_FETCHES,
    MAX_ISSUER_FORM4_FILINGS, MAX_OVERFLOW_SUBMISSION_FILES, RecentFilings, SEC_TICKERS_URL,
    SubmissionsResp, TTL_8K_DOC_SECS, TTL_FORM4_XML_SECS, TTL_SUBMISSIONS_SECS, TTL_TICKERS_SECS,
    TTL_XBRL_SECS, flatten_recent_filings,
};

#[derive(Debug, Clone, Deserialize)]
struct SecTickerEntry {
    cik_str: u64,
    ticker: String,
    title: String,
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
            FetchSpec::new(
                "edgar",
                "sec:company_tickers",
                SEC_TICKERS_URL,
                TTL_TICKERS_SECS,
                false,
            ),
        )
        .await?;

    let map: HashMap<String, SecTickerEntry> =
        parse_source_json("edgar", "company_tickers.json", &body)?;

    let needle = symbol.trim().to_uppercase();
    let needle_dash = needle.replace('.', "-");
    for entry in map.values() {
        if entry.ticker.eq_ignore_ascii_case(&needle)
            || entry.ticker.eq_ignore_ascii_case(&needle_dash)
        {
            return Ok(Some((
                format!("{:010}", entry.cik_str),
                entry.title.clone(),
            )));
        }
    }
    Ok(None)
}

/// Syncs Form 4 open-market insider transactions (`P` and `S` codes) from the last 90 days
/// with strict `<issuerCik>` gating, `filings.files` overflow pagination, per-transaction
/// `10b5-1` footnote & negation guards, 10%-owner separation, and deterministic 8-K summaries.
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
            FetchSpec::new(
                "edgar",
                &cache_key,
                &url,
                TTL_SUBMISSIONS_SECS,
                force_refresh,
            ),
        )
        .await?;

    let subs: SubmissionsResp = parse_source_json("edgar", "submissions JSON", &body)?;

    let cutoff = (Utc::now() - Duration::days(95))
        .format("%Y-%m-%d")
        .to_string();
    let cik_num: u64 = cik_padded.parse().unwrap_or(0);
    let target_cik = normalize_cik_10(cik_padded);

    let mut entries = flatten_recent_filings(&subs.filings.recent);

    // Overflow pagination: if heavy structured-note filers (e.g. JPM/GS/MS) fill `recent`
    // within the last 95 days, fetch overflow submission files covering the cutoff window.
    let oldest_recent_date = entries.last().map(|e| e.filing_date.as_str()).unwrap_or("");
    if !oldest_recent_date.is_empty() && oldest_recent_date >= cutoff.as_str() {
        let mut overflow_fetched = 0usize;
        for f in &subs.filings.files {
            if overflow_fetched >= MAX_OVERFLOW_SUBMISSION_FILES {
                break;
            }
            if let Some(to_date) = f.filing_to.as_deref()
                && to_date < cutoff.as_str()
            {
                continue;
            }
            let ov_url = format!("https://data.sec.gov/submissions/{}", f.name.trim());
            let ov_key = format!("sec:submissions:ov:{}", f.name.trim());
            overflow_fetched += 1;
            if let Ok((ov_body, _)) = clients
                .cached_get(
                    db,
                    &clients.sec_http,
                    Some(&clients.sec_limiter),
                    FetchSpec::new("edgar", &ov_key, &ov_url, TTL_SUBMISSIONS_SECS, false),
                )
                .await
                && let Ok(ov_recent) = serde_json::from_str::<RecentFilings>(&ov_body)
            {
                entries.extend(flatten_recent_filings(&ov_recent));
            }
        }
    }

    let mut parsed_all: Vec<InsiderTxRecord> = Vec::new();
    let mut xml_fetches = 0usize;
    let mut matched_issuer_filings = 0usize;
    let mut skipped_non_issuer_filings = 0i64;
    let mut truncated_by_fetch_cap = false;

    for (idx, entry) in entries.iter().enumerate() {
        let form = entry.form.as_str();
        if form != "4" && form != "4/A" {
            continue;
        }
        if entry.filing_date.as_str() < cutoff.as_str() {
            break;
        }
        if matched_issuer_filings >= MAX_ISSUER_FORM4_FILINGS
            || xml_fetches >= MAX_FORM4_XML_FETCHES
        {
            // Check whether additional Form 4s remain within the 95-day window
            let has_more_in_window = entries[idx..].iter().any(|e| {
                (e.form == "4" || e.form == "4/A") && e.filing_date.as_str() >= cutoff.as_str()
            });
            if has_more_in_window {
                truncated_by_fetch_cap = true;
            }
            break;
        }

        let acc = entry.accession_number.as_str();
        let acc_nodashes = acc.replace('-', "");
        let raw_doc = entry.primary_document.as_str();
        let xml_doc = raw_doc.rsplit('/').next().unwrap_or(raw_doc);
        if !xml_doc.to_lowercase().ends_with(".xml") {
            continue;
        }

        let doc_url =
            format!("https://www.sec.gov/Archives/edgar/data/{cik_num}/{acc_nodashes}/{xml_doc}");
        let doc_cache_key = format!("sec:form4:{acc}");
        xml_fetches += 1;

        match clients
            .cached_get(
                db,
                &clients.sec_http,
                Some(&clients.sec_limiter),
                FetchSpec::new("edgar", &doc_cache_key, &doc_url, TTL_FORM4_XML_SECS, false),
            )
            .await
        {
            Ok((xml, _)) => {
                let res = parse_form4_xml_strict(
                    &xml,
                    acc,
                    symbol,
                    target_cik.as_deref(),
                    &entry.filing_date,
                    form == "4/A",
                );
                if res.issuer_matches {
                    matched_issuer_filings += 1;
                    parsed_all.extend(res.transactions);
                } else {
                    skipped_non_issuer_filings += 1;
                }
            }
            Err(e) => {
                tracing::warn!(symbol, accession = acc, error = %e, "skipping unreadable Form 4 XML");
            }
        }
    }

    let deduped = dedup_form4_transactions(parsed_all);
    let count = deduped.len();
    db.replace_insider_transactions_for_symbol(symbol, &cutoff, &deduped)
        .await?;
    db.upsert_insider_sync_meta(&InsiderSyncMetaRecord {
        symbol: symbol.to_uppercase(),
        skipped_non_issuer_filings,
        truncated_by_fetch_cap,
        updated_at: Utc::now().timestamp(),
    })
    .await?;

    // Extract recent material SEC filings (8-K with deterministic 1-line summaries, SC 13D/G, 10-Q/K)
    let mut material_items = extract_material_filings_from_entries(&entries, symbol, cik_num);
    enrich_recent_8k_summaries(clients, db, &entries, cik_num, &mut material_items).await;
    if !material_items.is_empty() {
        db.upsert_text_evidence(&material_items).await?;
    }

    Ok(count)
}

async fn enrich_recent_8k_summaries(
    clients: &SourceClients,
    db: &Db,
    entries: &[FilingIndexEntry],
    cik_num: u64,
    material_items: &mut [TextEvidenceRecord],
) {
    if cik_num == 0 || material_items.is_empty() {
        return;
    }

    let entry_by_id: HashMap<String, &FilingIndexEntry> = entries
        .iter()
        .map(|e| (evidence_id("sec_filing", &e.accession_number), e))
        .collect();

    let mut summarized = 0usize;
    for item in material_items.iter_mut() {
        if summarized >= MAX_8K_SUMMARIES_PER_SYNC {
            break;
        }
        let Some(entry) = entry_by_id.get(&item.id) else {
            continue;
        };
        if !entry.form.starts_with("8-K") || entry.primary_document.is_empty() {
            continue;
        }
        if !entry.items.iter().any(|c| is_priority_8k_item(c)) {
            continue;
        }

        let acc = entry.accession_number.as_str();
        let acc_nodashes = acc.replace('-', "");
        let primary_url = format!(
            "https://www.sec.gov/Archives/edgar/data/{cik_num}/{acc_nodashes}/{}",
            entry.primary_document
        );
        let cache_key = format!("sec:8k_primary:{acc}");
        summarized += 1;

        let Ok((html, _)) = clients
            .cached_get(
                db,
                &clients.sec_http,
                Some(&clients.sec_limiter),
                FetchSpec::new("edgar_8k", &cache_key, &primary_url, TTL_8K_DOC_SECS, false),
            )
            .await
        else {
            continue;
        };

        let has_202 = entry.items.iter().any(|c| c == "2.02");
        let primary_summary = extract_8k_one_line_summary(&html, &entry.items);
        let needs_exhibit = has_202
            || primary_summary
                .as_deref()
                .map(|s| {
                    let low = s.to_lowercase();
                    low.contains("exhibit 99.1")
                        && (low.contains("attached hereto")
                            || low.contains("furnished herewith")
                            || low.contains("incorporated herein"))
                })
                .unwrap_or(true);

        let mut final_summary: Option<(String, &'static str)> = None;

        if needs_exhibit && let Some(ex_href) = find_exhibit_99_1_href(&html) {
            let ex_doc = ex_href.rsplit('/').next().unwrap_or(&ex_href);
            if ex_doc.to_lowercase().ends_with(".htm") || ex_doc.to_lowercase().ends_with(".html") {
                let ex_url = format!(
                    "https://www.sec.gov/Archives/edgar/data/{cik_num}/{acc_nodashes}/{ex_doc}"
                );
                let ex_key = format!("sec:8k_ex991:{acc}");
                if let Ok((ex_html, _)) = clients
                    .cached_get(
                        db,
                        &clients.sec_http,
                        Some(&clients.sec_limiter),
                        FetchSpec::new("edgar_8k", &ex_key, &ex_url, TTL_8K_DOC_SECS, false),
                    )
                    .await
                {
                    let slice = truncate_utf8_bytes(&ex_html, MAX_EX99_1_SLICE_BYTES);
                    if let Some(ex_line) = extract_exhibit_99_1_headline(slice) {
                        final_summary = Some((ex_line, "exhibit_99_1"));
                    }
                }
            }
        }

        if final_summary.is_none()
            && let Some(line) = primary_summary
        {
            final_summary = Some((line, "primary_html"));
        }

        if let Some((summary, doc_kind)) = final_summary {
            let item_list = entry.items.join(",");
            item.title_or_text = clean_snippet(
                &format!("{} [{} | {}]: {}", entry.form, item_list, doc_kind, summary),
                220,
            );
        }
    }
}

/// Syncs official GAAP/IFRS quarterly & annual fundamentals (Revenue, OpInc, D&A, Net Income,
/// EPS, OCF, CapEx, Share Repurchases, Cash+ST Inv, Total Debt, Equity, Diluted Shares) from SEC XBRL.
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
            FetchSpec::new("edgar_xbrl", &cache_key, &url, TTL_XBRL_SECS, force_refresh),
        )
        .await?;

    let rows = parse_xbrl_company_facts_json(&body, symbol)?;
    let n = rows.len();
    db.upsert_sec_xbrl_quarters(&rows).await?;
    Ok(n)
}
