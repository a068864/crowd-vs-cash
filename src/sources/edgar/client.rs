use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use chrono::{Duration, Utc};
use futures::stream::{self, StreamExt};
use serde::Deserialize;

use crate::db::Db;
use crate::db::repo::{
    FilingTextDiffRecord, InsiderSyncMetaRecord, InsiderTxRecord, SecAcuteEventRecord,
    SecXbrlQuarterRecord, TextEvidenceRecord,
};
use crate::error::{CvcError, Result};
use crate::sources::{
    FetchSpec, HttpProfile, SourceClients, clean_snippet, evidence_id, parse_source_json,
};
use crate::stats::{
    ANNUAL_REPORT_SECTIONS, FILING_DIFF_EXTRACTOR_VERSION, FilingText, PROXY_SECTIONS,
    QUARTERLY_REPORT_SECTIONS, compute_filing_text_diffs_with_annual_baseline,
    needs_annual_risk_factors_baseline, new_priority_8k_items,
};

use super::filings::{
    extract_8k_one_line_summary, extract_acute_events_from_entries, extract_exhibit_99_1_headline,
    extract_material_filings_from_entries, find_exhibit_99_1_href, html_to_prose_lines,
    is_priority_8k_item, truncate_utf8_bytes,
};
use super::form4::{dedup_form4_transactions, normalize_cik_10, parse_form4_xml_strict};
use super::form144::parse_form144_xml_strict;
use super::xbrl::parse_xbrl_company_facts_json;
use super::{
    FilingIndexEntry, MAX_8K_SUMMARIES_PER_SYNC, MAX_EX99_1_SLICE_BYTES,
    MAX_FILING_TEXT_DOCS_PER_SYNC, MAX_FORM4_XML_FETCHES, MAX_FORM144_XML_FETCHES,
    MAX_ISSUER_FORM4_FILINGS, MAX_OVERFLOW_SUBMISSION_FILES,
    MAX_OVERFLOW_SUBMISSION_FILES_TEXT_DIFFS, RecentFilings, SEC_TICKERS_URL, SubmissionsResp,
    TTL_8K_DOC_SECS, TTL_FORM4_XML_SECS, TTL_FORM144_XML_SECS, TTL_SUBMISSIONS_SECS,
    TTL_TICKERS_SECS, TTL_XBRL_SECS, flatten_recent_filings, sec_path_filename,
};

#[derive(Debug, Clone, Deserialize)]
struct SecTickerEntry {
    cik_str: u64,
    ticker: String,
    title: String,
}

struct SecTickerLookup {
    body_hash: blake3::Hash,
    entries: HashMap<String, (u64, String)>,
}

static SEC_TICKER_LOOKUP: OnceLock<Mutex<Option<SecTickerLookup>>> = OnceLock::new();

fn lookup_sec_ticker(
    entries: &HashMap<String, (u64, String)>,
    symbol: &str,
) -> Option<(String, String)> {
    let needle = symbol.trim().to_uppercase();
    let needle_dash = needle.replace('.', "-");
    entries
        .get(&needle)
        .or_else(|| entries.get(&needle_dash))
        .map(|(cik, title)| (format!("{cik:010}"), title.clone()))
}

/// Resolves a US equity ticker to `(10-digit zero-padded CIK, company name)`.
pub async fn resolve_cik_and_name(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
) -> Result<Option<(String, String)>> {
    let (result, _) = clients
        .cached_get_profile(
            db,
            HttpProfile::Sec,
            Some(&clients.sec_limiter),
            FetchSpec::new(
                "edgar",
                "sec:company_tickers",
                SEC_TICKERS_URL,
                TTL_TICKERS_SECS,
                false,
            ),
            |body| {
                let body_hash = blake3::hash(body.as_bytes());
                let cache = SEC_TICKER_LOOKUP.get_or_init(|| Mutex::new(None));
                if let Ok(guard) = cache.lock()
                    && let Some(cached) = guard.as_ref()
                    && cached.body_hash == body_hash
                {
                    return Ok(lookup_sec_ticker(&cached.entries, symbol));
                }

                let map: HashMap<String, SecTickerEntry> =
                    parse_source_json("edgar", "company_tickers.json", body)?;
                if map.is_empty() {
                    return Err(crate::error::CvcError::source(
                        "edgar",
                        "company_tickers.json is empty",
                    ));
                }
                let entries: HashMap<String, (u64, String)> = map
                    .into_values()
                    .flat_map(|entry| {
                        let ticker = entry.ticker.to_uppercase();
                        let dashed = ticker.replace('.', "-");
                        let value = (entry.cik_str, entry.title);
                        [(ticker, value.clone()), (dashed, value)]
                    })
                    .collect();
                let result = lookup_sec_ticker(&entries, symbol);
                if let Ok(mut guard) = cache.lock() {
                    *guard = Some(SecTickerLookup { body_hash, entries });
                }
                Ok(result)
            },
        )
        .await?;

    Ok(result)
}

#[derive(Debug, Clone)]
pub struct Form4SyncData {
    pub cutoff_date: String,
    pub transactions: Vec<InsiderTxRecord>,
    pub sync_meta: InsiderSyncMetaRecord,
    pub material_filings: Vec<TextEvidenceRecord>,
    pub acute_events: Vec<SecAcuteEventRecord>,
    /// SEC SIC classification code from the submissions metadata.
    pub sic_code: Option<String>,
}

/// Fetches and parses Form 4 open-market insider transactions (`P` and `S` codes) from the last 90 days
/// with strict `<issuerCik>` gating, `filings.files` overflow pagination, per-transaction
/// `10b5-1` footnote & negation guards, 10%-owner separation, and deterministic 8-K summaries.
type Form4XmlCandidate = (usize, String, String, bool, String);

fn form4_xml_candidates(
    entries: &[FilingIndexEntry],
    cutoff: &str,
) -> (Vec<Form4XmlCandidate>, bool) {
    let candidates: Vec<_> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            matches!(entry.form.as_str(), "4" | "4/A") && entry.filing_date.as_str() >= cutoff
        })
        .filter_map(|(idx, entry)| {
            let document = sec_path_filename(&entry.primary_document)?;
            document.to_lowercase().ends_with(".xml").then(|| {
                (
                    idx,
                    entry.accession_number.clone(),
                    entry.filing_date.clone(),
                    entry.form == "4/A",
                    document.to_string(),
                )
            })
        })
        .collect();
    let truncated = candidates.len() > MAX_FORM4_XML_FETCHES;
    (
        candidates.into_iter().take(MAX_FORM4_XML_FETCHES).collect(),
        truncated,
    )
}

async fn fetch_submissions(
    clients: &SourceClients,
    db: &Db,
    cik_padded: &str,
    base_url: Option<&str>,
    force_refresh: bool,
) -> Result<(u64, SubmissionsResp)> {
    let cik_num: u64 = cik_padded
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| CvcError::InvalidArg(format!("invalid SEC CIK '{cik_padded}'")))?;
    let padded = format!("{cik_num:010}");
    let base = base_url
        .unwrap_or("https://data.sec.gov")
        .trim_end_matches('/');
    let url = format!("{base}/submissions/CIK{padded}.json");
    let cache_key = format!("sec:submissions:{padded}");
    let (subs, _) = clients
        .cached_get_profile(
            db,
            HttpProfile::Sec,
            Some(&clients.sec_limiter),
            FetchSpec::new(
                "edgar",
                &cache_key,
                &url,
                TTL_SUBMISSIONS_SECS,
                force_refresh,
            ),
            |body| parse_source_json::<SubmissionsResp>("edgar", "submissions JSON", body),
        )
        .await?;
    Ok((cik_num, subs))
}

pub async fn fetch_form4_transactions(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    cik_padded: &str,
    force_refresh: bool,
) -> Result<Form4SyncData> {
    let (cik_num, subs) = fetch_submissions(clients, db, cik_padded, None, force_refresh).await?;

    let cutoff = (Utc::now() - Duration::days(95))
        .format("%Y-%m-%d")
        .to_string();
    let target_cik = normalize_cik_10(cik_padded);

    let mut entries = Vec::new();
    let mut seen_accessions = HashSet::new();
    extend_entries_dedup(
        &mut entries,
        &mut seen_accessions,
        flatten_recent_filings(&subs.filings.recent),
    );

    // Overflow pagination: if heavy structured-note filers (e.g. JPM/GS/MS) fill `recent`
    // within the last 95 days, fetch overflow submission files covering the cutoff window.
    let oldest_recent_date = entries.last().map_or("", |e| e.filing_date.as_str());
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
            let Some(file_name) = sec_path_filename(&f.name) else {
                tracing::warn!(name = %f.name, "skipping unsafe SEC overflow filename");
                continue;
            };
            let ov_url = format!("https://data.sec.gov/submissions/{file_name}");
            let ov_key = format!("sec:submissions:ov:{file_name}");
            overflow_fetched += 1;
            match clients
                .cached_get_profile(
                    db,
                    HttpProfile::Sec,
                    Some(&clients.sec_limiter),
                    FetchSpec::new("edgar", &ov_key, &ov_url, TTL_SUBMISSIONS_SECS, false),
                    |body| {
                        parse_source_json::<RecentFilings>(
                            "edgar",
                            "overflow submissions JSON",
                            body,
                        )
                    },
                )
                .await
            {
                Ok((ov_recent, _)) => {
                    extend_entries_dedup(
                        &mut entries,
                        &mut seen_accessions,
                        flatten_recent_filings(&ov_recent),
                    );
                }
                Err(e) => {
                    tracing::debug!(file = %file_name, error = %e, "SEC overflow submissions fetch failed");
                }
            }
        }
    }

    let mut parsed_all: Vec<InsiderTxRecord> = Vec::new();
    let mut matched_issuer_filings = 0usize;
    let mut skipped_non_issuer_filings = 0i64;
    let (xml_entries, mut truncated_by_fetch_cap) = form4_xml_candidates(&entries, &cutoff);
    let requests = stream::iter(xml_entries.into_iter().map(
        |(idx, acc, filing_date, is_amendment, xml_doc)| {
            let acc_nodashes = acc.replace('-', "");
            let doc_url = format!(
                "https://www.sec.gov/Archives/edgar/data/{cik_num}/{acc_nodashes}/{xml_doc}"
            );
            let doc_cache_key = format!("sec:form4:{acc}");
            async move {
                let result = clients
                    .cached_get_text(
                        db,
                        HttpProfile::Sec,
                        Some(&clients.sec_limiter),
                        FetchSpec::new(
                            "edgar",
                            &doc_cache_key,
                            &doc_url,
                            TTL_FORM4_XML_SECS,
                            false,
                        ),
                    )
                    .await;
                (idx, acc, filing_date, is_amendment, result)
            }
        },
    ));
    let mut responses = requests.buffered(4);
    let mut earliest_cutoff_clamp: Option<String> = None;
    let mut oldest_fetched_form4_date: Option<String> = None;

    while let Some((idx, acc, filing_date, is_amendment, result)) = responses.next().await {
        if oldest_fetched_form4_date
            .as_ref()
            .is_none_or(|d| filing_date < *d)
        {
            oldest_fetched_form4_date = Some(filing_date.clone());
        }
        match result {
            Ok((xml, _)) => {
                let res = parse_form4_xml_strict(
                    &xml,
                    &acc,
                    symbol,
                    target_cik.as_deref(),
                    &filing_date,
                    is_amendment,
                );
                if res.issuer_matches {
                    matched_issuer_filings += 1;
                    parsed_all.extend(res.transactions);
                } else {
                    skipped_non_issuer_filings += 1;
                }
            }
            Err(e) => {
                tracing::warn!(symbol, accession = %acc, error = %e, "skipping unreadable Form 4 XML");
                // Do not delete persisted rows on/before an unreadable filing's date.
                if let Ok(d) = chrono::NaiveDate::parse_from_str(&filing_date, "%Y-%m-%d") {
                    let next = (d + Duration::days(1)).format("%Y-%m-%d").to_string();
                    if earliest_cutoff_clamp.as_ref().is_none_or(|cur| next > *cur) {
                        earliest_cutoff_clamp = Some(next);
                    }
                }
            }
        }
        if matched_issuer_filings >= MAX_ISSUER_FORM4_FILINGS {
            let has_more_in_window = entries[idx + 1..].iter().any(|entry| {
                matches!(entry.form.as_str(), "4" | "4/A")
                    && entry.filing_date.as_str() >= cutoff.as_str()
            });
            truncated_by_fetch_cap |= has_more_in_window;
            if has_more_in_window
                && let Ok(d) = chrono::NaiveDate::parse_from_str(&filing_date, "%Y-%m-%d")
            {
                let next = (d + Duration::days(1)).format("%Y-%m-%d").to_string();
                if earliest_cutoff_clamp.as_ref().is_none_or(|cur| next > *cur) {
                    earliest_cutoff_clamp = Some(next);
                }
            }
            break;
        }
    }

    if truncated_by_fetch_cap
        && let Some(ref oldest_date) = oldest_fetched_form4_date
        && let Ok(d) = chrono::NaiveDate::parse_from_str(oldest_date, "%Y-%m-%d")
    {
        let next = (d + Duration::days(1)).format("%Y-%m-%d").to_string();
        if earliest_cutoff_clamp.as_ref().is_none_or(|cur| next > *cur) {
            earliest_cutoff_clamp = Some(next);
        }
    }

    let effective_cutoff = match earliest_cutoff_clamp {
        Some(clamped) if clamped > cutoff => clamped,
        _ => cutoff.clone(),
    };

    let deduped = dedup_form4_transactions(parsed_all);
    let sync_meta = InsiderSyncMetaRecord {
        symbol: symbol.to_uppercase(),
        skipped_non_issuer_filings,
        truncated_by_fetch_cap,
        updated_at: Utc::now().timestamp(),
    };

    // Extract recent material SEC filings (8-K with deterministic 1-line summaries, SC 13D/G, 10-Q/K)
    // and structured acute events directly from the already-fetched submissions JSON, plus enrich
    // Form 144 planned-sale events with seller CIK/name and 10b5-1 metadata from Form 144 XMLs.
    let mut acute_events = extract_acute_events_from_entries(&entries, symbol);
    enrich_form144_acute_events(
        clients,
        db,
        &entries,
        cik_num,
        target_cik.as_deref(),
        &cutoff,
        &mut acute_events,
    )
    .await;
    let mut material_filings = extract_material_filings_from_entries(&entries, symbol, cik_num);
    enrich_recent_8k_summaries(clients, db, &entries, cik_num, &mut material_filings).await;
    enrich_item203_acute_events(clients, db, &entries, cik_num, &cutoff, &mut acute_events).await;

    Ok(Form4SyncData {
        cutoff_date: effective_cutoff,
        transactions: deduped,
        sync_meta,
        material_filings,
        acute_events,
        sic_code: subs.sic,
    })
}

/// Extracts typed acute SEC events from `submissions/CIK##########.json` with 0 extra HTTP requests
/// beyond the cached `submissions` fetch itself (`base_url` defaults to `https://data.sec.gov`).
pub async fn fetch_acute_events_from_submissions(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    cik_padded: &str,
    base_url: Option<&str>,
    force_refresh: bool,
) -> Result<Vec<SecAcuteEventRecord>> {
    let (_, subs) = fetch_submissions(clients, db, cik_padded, base_url, force_refresh).await?;
    let entries = flatten_recent_filings(&subs.filings.recent);
    Ok(extract_acute_events_from_entries(&entries, symbol))
}

async fn enrich_form144_acute_events(
    clients: &SourceClients,
    db: &Db,
    entries: &[FilingIndexEntry],
    cik_num: u64,
    target_cik: Option<&str>,
    cutoff: &str,
    acute_events: &mut Vec<SecAcuteEventRecord>,
) {
    if cik_num == 0 || acute_events.is_empty() {
        return;
    }
    let xml_by_acc: HashMap<&str, &str> = entries
        .iter()
        .filter(|e| matches!(e.form.as_str(), "144" | "144/A") && e.filing_date.as_str() >= cutoff)
        .filter_map(|e| {
            let doc = sec_path_filename(&e.primary_document)?;
            doc.to_ascii_lowercase()
                .ends_with(".xml")
                .then_some((e.accession_number.as_str(), doc))
        })
        .collect();

    let targets: Vec<(String, String)> = acute_events
        .iter()
        .filter(|ev| {
            ev.event_kind == crate::db::repo::SecAcuteEventKind::Form144PlannedSale
                && ev.filing_date.as_str() >= cutoff
        })
        .filter_map(|ev| {
            xml_by_acc
                .get(ev.accession_no.as_str())
                .map(|doc| (ev.accession_no.clone(), (*doc).to_string()))
        })
        .take(MAX_FORM144_XML_FETCHES)
        .collect();

    if targets.is_empty() {
        return;
    }

    let requests = stream::iter(targets.into_iter().map(|(acc, xml_doc)| {
        let acc_nodashes = acc.replace('-', "");
        let doc_url =
            format!("https://www.sec.gov/Archives/edgar/data/{cik_num}/{acc_nodashes}/{xml_doc}");
        let doc_cache_key = format!("sec:form144:{acc}");
        async move {
            let result = clients
                .cached_get_text(
                    db,
                    HttpProfile::Sec,
                    Some(&clients.sec_limiter),
                    FetchSpec::new(
                        "edgar",
                        &doc_cache_key,
                        &doc_url,
                        TTL_FORM144_XML_SECS,
                        false,
                    ),
                )
                .await;
            (acc, result)
        }
    }));
    let mut responses = requests.buffered(4);
    let mut parsed_by_acc: HashMap<String, super::form144::Form144ParseResult> = HashMap::new();
    while let Some((acc, res)) = responses.next().await {
        if let Ok((xml, _)) = res {
            let parsed = parse_form144_xml_strict(&xml, target_cik);
            if parsed.xml_parsed {
                parsed_by_acc.insert(acc, parsed);
            }
        }
    }

    acute_events.retain(|ev| {
        if ev.event_kind != crate::db::repo::SecAcuteEventKind::Form144PlannedSale {
            return true;
        }
        parsed_by_acc
            .get(&ev.accession_no)
            .is_none_or(|p| p.issuer_matches)
    });

    for ev in acute_events.iter_mut() {
        if ev.event_kind == crate::db::repo::SecAcuteEventKind::Form144PlannedSale
            && let Some(parsed) = parsed_by_acc.get(&ev.accession_no)
        {
            ev.seller_cik = parsed.seller_cik.clone();
            ev.seller_name = parsed.seller_name.clone();
            ev.seller_relationship = parsed.seller_relationship.clone();
            ev.planned_shares = parsed.planned_shares;
            ev.planned_value_usd = parsed.planned_value_usd;
            ev.approx_sale_date = parsed.approx_sale_date.clone();
            ev.plan_10b5_1_adoption_date = parsed.plan_10b5_1_adoption_date.clone();
            ev.is_10b5_1 = parsed.is_10b5_1;
            ev.xml_parsed = true;
        }
    }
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
        let Some(primary_doc) = sec_path_filename(&entry.primary_document) else {
            continue;
        };
        let primary_url = format!(
            "https://www.sec.gov/Archives/edgar/data/{cik_num}/{acc_nodashes}/{primary_doc}"
        );
        let cache_key = format!("sec:8k_primary:{acc}");
        summarized += 1;

        let Ok((html, _)) = clients
            .cached_get_text(
                db,
                HttpProfile::Sec,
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
            || primary_summary.as_deref().is_none_or(|s| {
                let low = s.to_lowercase();
                low.contains("exhibit 99.1")
                    && (low.contains("attached hereto")
                        || low.contains("furnished herewith")
                        || low.contains("incorporated herein"))
            });

        let mut final_summary: Option<(String, &'static str)> = None;

        if needs_exhibit && let Some(ex_href) = find_exhibit_99_1_href(&html) {
            let Some(ex_doc) = sec_path_filename(&ex_href) else {
                continue;
            };
            if ex_doc.to_lowercase().ends_with(".htm") || ex_doc.to_lowercase().ends_with(".html") {
                let ex_url = format!(
                    "https://www.sec.gov/Archives/edgar/data/{cik_num}/{acc_nodashes}/{ex_doc}"
                );
                let ex_key = format!("sec:8k_ex991:{acc}");
                if let Ok((ex_html, _)) = clients
                    .cached_get_text(
                        db,
                        HttpProfile::Sec,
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

        if let Some((summary, _)) = final_summary {
            let item_list = entry.items.join(", ");
            item.title_or_text = clean_snippet(
                &format!("{} (Items {}): {}", entry.form, item_list, summary),
                220,
            );
        }
    }
}

async fn enrich_item203_acute_events(
    clients: &SourceClients,
    db: &Db,
    entries: &[FilingIndexEntry],
    cik_num: u64,
    cutoff: &str,
    acute_events: &mut [SecAcuteEventRecord],
) {
    if cik_num == 0 || acute_events.is_empty() {
        return;
    }
    let entry_by_acc: HashMap<&str, &FilingIndexEntry> = entries
        .iter()
        .map(|e| (e.accession_number.as_str(), e))
        .collect();

    for ev in acute_events.iter_mut() {
        if ev.event_kind != crate::db::repo::SecAcuteEventKind::Item203DirectFinancialObligation
            || ev.filing_date.as_str() < cutoff
            || ev.obligation_principal_usd.is_some()
        {
            continue;
        }
        let Some(entry) = entry_by_acc.get(ev.accession_no.as_str()) else {
            continue;
        };
        let Some(primary_doc) = sec_path_filename(&entry.primary_document) else {
            continue;
        };
        let acc = ev.accession_no.as_str();
        let acc_nodashes = acc.replace('-', "");
        let primary_url = format!(
            "https://www.sec.gov/Archives/edgar/data/{cik_num}/{acc_nodashes}/{primary_doc}"
        );
        let cache_key = format!("sec:8k_primary:{acc}");
        let Ok((html, _)) = clients
            .cached_get_text(
                db,
                HttpProfile::Sec,
                Some(&clients.sec_limiter),
                FetchSpec::new("edgar_8k", &cache_key, &primary_url, TTL_8K_DOC_SECS, false),
            )
            .await
        else {
            continue;
        };
        ev.obligation_principal_usd = super::parse_item_203_obligation_principal_usd(&html);
        ev.obligation_distress_indicator =
            Some(super::has_item_203_distress_or_replacement_indicator(&html));
    }
}

/// Fetches and parses official GAAP/IFRS quarterly & annual fundamentals (Revenue, `OpInc`, D&A, Net Income,
/// EPS, OCF, `CapEx`, Share Repurchases, Cash+ST Inv, Total Debt, Equity, Diluted Shares) from SEC XBRL.
pub async fn fetch_xbrl_company_facts(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    cik_padded: &str,
    force_refresh: bool,
) -> Result<Vec<SecXbrlQuarterRecord>> {
    let url = format!("https://data.sec.gov/api/xbrl/companyfacts/CIK{cik_padded}.json");
    let cache_key = format!("sec:xbrl:{cik_padded}");
    let (records, _) = clients
        .cached_get_profile(
            db,
            HttpProfile::Sec,
            Some(&clients.sec_limiter),
            FetchSpec::new("edgar_xbrl", &cache_key, &url, TTL_XBRL_SECS, force_refresh),
            |body| {
                let records = parse_xbrl_company_facts_json(body, symbol)?;
                if records.is_empty() && !body.contains("\"facts\"") {
                    return Err(crate::error::CvcError::source(
                        "edgar_xbrl",
                        "companyfacts response has no facts object",
                    ));
                }
                Ok(records)
            },
        )
        .await?;

    Ok(records)
}

/// Fetches the primary documents needed for filing text forensics and computes
/// deterministic `YoY` section diffs (10-K, DEF 14A) plus 8-K priority-item watcher rows.
/// Rows are ready to persist into `edgar_filing_text_diffs`. Empty when a form has
/// fewer than two filings in the submissions window or docs are unreadable.
pub async fn fetch_filing_text_diffs(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    cik_padded: &str,
    force_refresh: bool,
) -> Result<Vec<FilingTextDiffRecord>> {
    let (cik_num, subs) = fetch_submissions(clients, db, cik_padded, None, force_refresh).await?;
    let diff_horizon = (Utc::now() - Duration::days(365 * 4))
        .format("%Y-%m-%d")
        .to_string();
    let entries = collect_filing_diff_entries(clients, db, &subs, &diff_horizon).await;

    let now = Utc::now().timestamp();
    let existing_diffs = if force_refresh {
        Vec::new()
    } else {
        db.list_filing_text_diffs(symbol, 30).await?
    };
    let mut rows = Vec::new();
    let mut doc_budget = MAX_FILING_TEXT_DOCS_PER_SYNC;
    let mut last_fetch_err: Option<CvcError> = None;
    let mut fetched_10ks: Vec<FilingText> = Vec::new();
    let extractor_ver_marker = format!("\"extractor_version\":{FILING_DIFF_EXTRACTOR_VERSION}");

    for (form, specs) in [
        ("10-K", ANNUAL_REPORT_SECTIONS),
        ("10-Q", QUARTERLY_REPORT_SECTIONS),
        ("DEF 14A", PROXY_SECTIONS),
    ] {
        let mut filings: Vec<&FilingIndexEntry> =
            entries.iter().filter(|e| e.form == form).collect();
        filings.sort_by(|a, b| {
            b.filing_date
                .cmp(&a.filing_date)
                .then_with(|| b.accession_number.cmp(&a.accession_number))
        });
        if filings.len() < 2 {
            continue;
        }
        if !force_refresh
            && existing_diffs.iter().any(|r| {
                r.form == form
                    && r.accession_no == filings[0].accession_number
                    && r.prev_accession.as_deref() == Some(filings[1].accession_number.as_str())
                    && r.provenance_json.contains(&extractor_ver_marker)
            })
        {
            continue;
        }
        let empty_key = format!(
            "sec:diff_empty:{form}:{}:{}",
            filings[0].accession_number, filings[1].accession_number
        );
        if !force_refresh && db.cache_get(&empty_key, false).await?.is_some() {
            continue;
        }
        if doc_budget < 2 {
            break;
        }
        let (cur_res, prev_res) = tokio::join!(
            fetch_filing_lines(clients, cik_num, filings[0]),
            fetch_filing_lines(clients, cik_num, filings[1]),
        );
        let (cur_text, prev_text) = match (cur_res, prev_res) {
            (Ok(Some(c)), Ok(Some(p))) => (c, p),
            (Err(e), _) | (_, Err(e)) => {
                if e.to_string().contains("HTTP 403") {
                    return Err(e);
                }
                tracing::warn!(symbol, form, error = %e, "skipping filing text diff; fetch error");
                last_fetch_err = Some(e);
                continue;
            }
            (Ok(None), _) | (_, Ok(None)) => {
                tracing::warn!(symbol, form, "skipping filing text diff; docs unreadable");
                continue;
            }
        };
        doc_budget -= 2;

        if form == "10-K" {
            fetched_10ks.push(cur_text.clone());
            fetched_10ks.push(prev_text.clone());
        }

        let prior_annual = if form == "10-Q" {
            if let Some(annual_entry) = select_prior_annual_entry(&entries, &cur_text.filing_date) {
                if needs_annual_risk_factors_baseline(
                    &cur_text,
                    &prev_text,
                    Some(annual_entry.filing_date.as_str()),
                ) {
                    if let Some(cached) = fetched_10ks
                        .iter()
                        .find(|t| t.accession_no == annual_entry.accession_number)
                    {
                        Some(cached.clone())
                    } else if doc_budget >= 1 {
                        match fetch_filing_lines(clients, cik_num, annual_entry).await {
                            Ok(Some(annual_text)) => {
                                doc_budget -= 1;
                                fetched_10ks.push(annual_text.clone());
                                Some(annual_text)
                            }
                            Ok(None) => None,
                            Err(e) => {
                                if e.to_string().contains("HTTP 403") {
                                    return Err(e);
                                }
                                tracing::warn!(
                                    symbol,
                                    accession = %annual_entry.accession_number,
                                    error = %e,
                                    "prior 10-K fallback fetch failed; continuing with 10-Q pair only"
                                );
                                None
                            }
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let form_rows = compute_filing_text_diffs_with_annual_baseline(
            symbol,
            form,
            specs,
            &cur_text,
            Some(&prev_text),
            prior_annual.as_ref(),
        );
        if form_rows.is_empty() {
            if let Err(e) = db
                .cache_put(&empty_key, "__EMPTY__", TTL_SUBMISSIONS_SECS)
                .await
            {
                tracing::warn!(empty_key, error = %e, "failed caching empty filing text diff");
            }
        } else {
            rows.extend(form_rows);
        }
    }

    // 8-K watcher: priority items on the latest 8-K (including 8-K/A) that no older 8-K reported.
    let mut eight_ks: Vec<&FilingIndexEntry> = entries
        .iter()
        .filter(|e| matches!(e.form.as_str(), "8-K" | "8-K/A"))
        .collect();
    eight_ks.sort_by(|a, b| {
        b.filing_date
            .cmp(&a.filing_date)
            .then_with(|| b.accession_number.cmp(&a.accession_number))
    });
    if let (Some(latest), Some(rest)) = (eight_ks.first(), eight_ks.get(1..)) {
        let historical: Vec<&[String]> = rest.iter().map(|e| e.items.as_slice()).collect();
        for code in new_priority_8k_items(&latest.items, &historical) {
            let priority_score = match code.as_str() {
                "4.01" | "4.02" | "2.04" | "1.03" => 120.0,
                "2.03" | "1.02" | "5.02" | "1.05" => 60.0,
                _ => 30.0,
            };
            rows.push(FilingTextDiffRecord {
                symbol: symbol.to_uppercase(),
                form: "8-K".to_string(),
                period_key: latest.filing_date.clone(),
                item_code: code.clone(),
                accession_no: latest.accession_number.clone(),
                prev_accession: None,
                filing_date: latest.filing_date.clone(),
                added_paragraphs: 1,
                removed_paragraphs: 0,
                jaccard_churn: None,
                risk_keywords: None,
                excerpt: None,
                extraction_confidence: "items_only".to_string(),
                provenance_json: serde_json::json!({
                    "accession_no": latest.accession_number,
                    "form": "8-K",
                    "filed_date": latest.filing_date,
                    "new_item": code,
                })
                .to_string(),
                modal_hardening_count: 0,
                priority_score,
                thesis_drift_excerpt: None,
                updated_at: now,
            });
        }
    }

    if rows.is_empty()
        && let Some(err) = last_fetch_err
    {
        return Err(err);
    }

    Ok(rows)
}

fn select_prior_annual_entry<'a>(
    entries: &'a [FilingIndexEntry],
    current_filing_date: &str,
) -> Option<&'a FilingIndexEntry> {
    entries
        .iter()
        .filter(|e| e.form == "10-K" && e.filing_date.as_str() < current_filing_date)
        .max_by(|a, b| {
            a.filing_date
                .cmp(&b.filing_date)
                .then_with(|| a.accession_number.cmp(&b.accession_number))
        })
}

fn extend_entries_dedup(
    entries: &mut Vec<FilingIndexEntry>,
    seen_accessions: &mut HashSet<String>,
    incoming: Vec<FilingIndexEntry>,
) {
    for entry in incoming {
        if entry.accession_number.is_empty()
            || seen_accessions.insert(entry.accession_number.clone())
        {
            entries.push(entry);
        }
    }
}

fn has_sufficient_diff_pairs(entries: &[FilingIndexEntry]) -> bool {
    let ten_ks = entries.iter().filter(|e| e.form == "10-K").count();
    let proxies = entries.iter().filter(|e| e.form == "DEF 14A").count();
    ten_ks >= 2 && proxies >= 2
}

async fn collect_filing_diff_entries(
    clients: &SourceClients,
    db: &Db,
    subs: &SubmissionsResp,
    horizon_cutoff: &str,
) -> Vec<FilingIndexEntry> {
    let mut entries = Vec::new();
    let mut seen_accessions = HashSet::new();
    extend_entries_dedup(
        &mut entries,
        &mut seen_accessions,
        flatten_recent_filings(&subs.filings.recent),
    );

    if has_sufficient_diff_pairs(&entries) {
        return entries;
    }

    let mut overflow_fetched = 0usize;
    for f in &subs.filings.files {
        if has_sufficient_diff_pairs(&entries)
            || overflow_fetched >= MAX_OVERFLOW_SUBMISSION_FILES_TEXT_DIFFS
        {
            break;
        }
        if let Some(to_date) = f.filing_to.as_deref()
            && to_date < horizon_cutoff
        {
            continue;
        }
        let Some(file_name) = sec_path_filename(&f.name) else {
            tracing::warn!(name = %f.name, "skipping unsafe SEC overflow filename");
            continue;
        };
        let ov_url = format!("https://data.sec.gov/submissions/{file_name}");
        let ov_key = format!("sec:submissions:ov:{file_name}");
        overflow_fetched += 1;
        match clients
            .cached_get_profile(
                db,
                HttpProfile::Sec,
                Some(&clients.sec_limiter),
                FetchSpec::new("edgar", &ov_key, &ov_url, TTL_SUBMISSIONS_SECS, false),
                |body| {
                    parse_source_json::<RecentFilings>("edgar", "overflow submissions JSON", body)
                },
            )
            .await
        {
            Ok((ov_recent, _)) => {
                extend_entries_dedup(
                    &mut entries,
                    &mut seen_accessions,
                    flatten_recent_filings(&ov_recent),
                );
            }
            Err(e) => {
                tracing::debug!(file = %file_name, error = %e, "SEC overflow submissions fetch failed");
            }
        }
    }

    entries
}

async fn fetch_filing_lines(
    clients: &SourceClients,
    cik_num: u64,
    entry: &FilingIndexEntry,
) -> Result<Option<FilingText>> {
    let acc_nodashes = entry.accession_number.replace('-', "");
    let Some(doc) = sec_path_filename(&entry.primary_document) else {
        return Ok(None);
    };
    let url = format!("https://www.sec.gov/Archives/edgar/data/{cik_num}/{acc_nodashes}/{doc}");
    let retry_key = format!("sec:filing_text:{}", entry.accession_number);
    // Fetch uncached: 10-K/DEF 14A iXBRL documents can be 10-25 MB each and the
    // computed diffs are already persisted in `edgar_filing_text_diffs`.
    let Some(html) = clients
        .fetch_optional_text_with_retry(
            HttpProfile::Sec,
            Some(&clients.sec_limiter),
            "edgar_filing_text",
            &retry_key,
            &url,
        )
        .await?
    else {
        return Ok(None);
    };
    Ok(Some(FilingText {
        accession_no: entry.accession_number.clone(),
        filing_date: entry.filing_date.clone(),
        report_date: entry.report_date.clone(),
        lines: html_to_prose_lines(&html),
    }))
}

#[cfg(test)]
mod ticker_lookup_tests {
    use std::collections::HashMap;

    use super::{FilingIndexEntry, MAX_FORM4_XML_FETCHES, form4_xml_candidates, lookup_sec_ticker};

    #[test]
    fn sec_lookup_supports_dot_and_dash_share_classes() {
        let entries = HashMap::from([
            (
                "BRK.B".to_string(),
                (123_u64, "Berkshire Hathaway".to_string()),
            ),
            (
                "BRK-B".to_string(),
                (123_u64, "Berkshire Hathaway".to_string()),
            ),
        ]);
        for symbol in ["BRK.B", "BRK-B", "brk.b"] {
            assert_eq!(
                lookup_sec_ticker(&entries, symbol),
                Some(("0000000123".to_string(), "Berkshire Hathaway".to_string()))
            );
        }
        assert_eq!(lookup_sec_ticker(&entries, "MISSING"), None);
    }

    #[test]
    fn form4_candidates_stop_at_cutoff_and_request_cap() {
        let entry = |date: &str, form: &str| FilingIndexEntry {
            accession_number: "0001-26-000001".to_string(),
            filing_date: date.to_string(),
            report_date: None,
            acceptance_datetime: None,
            form: form.to_string(),
            primary_document: "form4.xml".to_string(),
            items: Vec::new(),
            primary_doc_description: String::new(),
        };
        let mut entries = vec![entry("2026-01-01", "8-K")];
        entries.extend((0..=MAX_FORM4_XML_FETCHES).map(|_| entry("2025-12-01", "4")));
        entries.push(entry("2025-09-01", "4"));

        let (candidates, truncated) = form4_xml_candidates(&entries, "2025-10-01");
        assert_eq!(candidates.len(), MAX_FORM4_XML_FETCHES);
        assert!(truncated);
        assert!(candidates.iter().all(|entry| !entry.3));
    }

    #[tokio::test]
    async fn collect_filing_diff_entries_pages_overflow_dedups_and_stops_early() {
        use crate::config::AppConfig;
        use crate::db::Db;
        use crate::sources::SourceClients;
        use crate::sources::edgar::SubmissionsResp;

        let db = Db::open_in_memory().await.unwrap();
        let clients = SourceClients::new(&AppConfig::default()).unwrap();

        let subs: SubmissionsResp = serde_json::from_value(serde_json::json!({
            "filings": {
                "recent": {
                    "accessionNumber": ["0001-26-0001", "0001-26-0002"],
                    "filingDate": ["2026-02-20", "2026-04-01"],
                    "form": ["10-K", "DEF 14A"],
                    "primaryDocument": ["10k26.htm", "def26.htm"],
                    "items": [[], []],
                    "primaryDocDescription": ["10-K", "DEF 14A"]
                },
                "files": [
                    { "name": "CIK0000019617-submissions-001.json", "filingTo": "2025-12-31" },
                    { "name": "CIK0000019617-submissions-002.json", "filingTo": "2018-12-31" }
                ]
            }
        }))
        .unwrap();
        // Overflow 001 duplicates 0001-26-0001 and supplies prior-year 10-K + DEF 14A.
        let ov1 = serde_json::json!({
            "accessionNumber": ["0001-26-0001", "0001-25-0001", "0001-25-0002"],
            "filingDate": ["2026-02-20", "2025-02-20", "2025-04-01"],
            "form": ["10-K", "10-K", "DEF 14A"],
            "primaryDocument": ["10k26.htm", "10k25.htm", "def25.htm"],
            "items": [[], [], []],
            "primaryDocDescription": ["10-K", "10-K", "DEF 14A"]
        });
        db.cache_put(
            "sec:submissions:ov:CIK0000019617-submissions-001.json",
            &ov1.to_string(),
            3_600,
        )
        .await
        .unwrap();

        let entries = super::collect_filing_diff_entries(&clients, &db, &subs, "2022-05-01").await;
        let ten_ks: Vec<_> = entries.iter().filter(|e| e.form == "10-K").collect();
        let proxies: Vec<_> = entries.iter().filter(|e| e.form == "DEF 14A").collect();
        assert_eq!(
            ten_ks.len(),
            2,
            "duplicate accession across recent/overflow must be deduped while finding prior 10-K"
        );
        assert_eq!(
            proxies.len(),
            2,
            "must discover prior DEF 14A from overflow"
        );
    }

    #[test]
    fn select_prior_annual_entry_picks_latest_preexisting_10k() {
        let mk = |acc: &str, date: &str, form: &str| FilingIndexEntry {
            accession_number: acc.to_string(),
            filing_date: date.to_string(),
            report_date: None,
            acceptance_datetime: None,
            form: form.to_string(),
            primary_document: "doc.htm".to_string(),
            items: Vec::new(),
            primary_doc_description: form.to_string(),
        };
        let entries = vec![
            mk("0001-27-0001", "2027-02-25", "10-K"),
            mk("0001-26-0003", "2026-08-27", "10-Q"),
            mk("0001-26-0002", "2026-05-28", "10-Q"),
            mk("0001-26-0001", "2026-02-26", "10-K"),
            mk("0001-25-0001", "2025-02-26", "10-K"),
        ];
        let picked = super::select_prior_annual_entry(&entries, "2026-08-27")
            .expect("must find pre-existing 10-K");
        assert_eq!(
            picked.accession_number, "0001-26-0001",
            "must select the latest 10-K strictly predating the current 10-Q"
        );
        assert!(
            super::select_prior_annual_entry(&entries, "2025-02-26").is_none(),
            "must not select a 10-K filed on or after the current filing date"
        );
    }
}
