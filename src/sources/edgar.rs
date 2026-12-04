use std::collections::{HashMap, HashSet};

use chrono::{Duration, NaiveDate, Utc};
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::Deserialize;

use crate::db::repo::{
    InsiderSyncMetaRecord, InsiderTxRecord, SecXbrlQuarterRecord, TextEvidenceRecord,
};
use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::{clean_snippet, evidence_id, SourceClients};

const SEC_TICKERS_URL: &str = "https://www.sec.gov/files/company_tickers.json";
const TTL_TICKERS_SECS: i64 = 7 * 86_400;
const TTL_SUBMISSIONS_SECS: i64 = 24 * 3_600;
const TTL_FORM4_XML_SECS: i64 = 30 * 86_400;
const TTL_8K_DOC_SECS: i64 = 30 * 86_400;
const TTL_XBRL_SECS: i64 = 7 * 86_400;

const MAX_ISSUER_FORM4_FILINGS: usize = 25;
const MAX_FORM4_XML_FETCHES: usize = 60;
const MAX_OVERFLOW_SUBMISSION_FILES: usize = 3;
const MAX_MATERIAL_FILINGS_PER_SYNC: usize = 10;
const MAX_8K_SUMMARIES_PER_SYNC: usize = 4;
const MAX_EX99_1_SLICE_BYTES: usize = 65_536;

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
    #[serde(default)]
    files: Vec<OverflowFilingFile>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OverflowFilingFile {
    name: String,
    #[serde(default)]
    filing_to: Option<String>,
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

#[derive(Debug, Clone)]
struct FilingIndexEntry {
    accession_number: String,
    filing_date: String,
    form: String,
    primary_document: String,
    items: Vec<String>,
    primary_doc_description: String,
}

#[derive(Debug, Clone)]
pub struct Form4ParseResult {
    pub issuer_cik_padded: Option<String>,
    pub issuer_matches: bool,
    pub transactions: Vec<InsiderTxRecord>,
}

#[derive(Debug, Clone, Default)]
struct ReportingOwner {
    cik: Option<String>,
    name: String,
    officer_title: String,
    is_director: bool,
    is_officer: bool,
    is_ten_pct: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Footnote10b51 {
    None,
    Affirmative,
    Negated,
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

fn flatten_recent_filings(recent: &RecentFilings) -> Vec<FilingIndexEntry> {
    let total = recent
        .form
        .len()
        .min(recent.accession_number.len())
        .min(recent.filing_date.len())
        .min(recent.primary_document.len());
    let mut out = Vec::with_capacity(total);
    for i in 0..total {
        out.push(FilingIndexEntry {
            accession_number: recent.accession_number[i].trim().to_string(),
            filing_date: recent.filing_date[i].trim().to_string(),
            form: recent.form[i].trim().to_string(),
            primary_document: recent.primary_document[i].trim().to_string(),
            items: recent
                .items
                .get(i)
                .map(extract_item_codes)
                .unwrap_or_default(),
            primary_doc_description: recent
                .primary_doc_description
                .get(i)
                .map(|s| s.trim().to_string())
                .unwrap_or_default(),
        });
    }
    out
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
    let target_cik = normalize_cik_10(cik_padded);

    let mut entries = flatten_recent_filings(&subs.filings.recent);

    // Overflow pagination: if heavy structured-note filers (e.g. JPM/GS/MS) fill `recent`
    // within the last 95 days, fetch overflow submission files covering the cutoff window.
    let oldest_recent_date = entries
        .last()
        .map(|e| e.filing_date.as_str())
        .unwrap_or("");
    if !oldest_recent_date.is_empty() && oldest_recent_date >= cutoff.as_str() {
        let mut overflow_fetched = 0usize;
        for f in &subs.filings.files {
            if overflow_fetched >= MAX_OVERFLOW_SUBMISSION_FILES {
                break;
            }
            if let Some(to_date) = f.filing_to.as_deref() {
                if to_date < cutoff.as_str() {
                    continue;
                }
            }
            let ov_url = format!("https://data.sec.gov/submissions/{}", f.name.trim());
            let ov_key = format!("sec:submissions:ov:{}", f.name.trim());
            overflow_fetched += 1;
            if let Ok((ov_body, _)) = clients
                .cached_get(
                    db,
                    &clients.sec_http,
                    Some(&clients.sec_limiter),
                    "edgar",
                    &ov_key,
                    &ov_url,
                    TTL_SUBMISSIONS_SECS,
                    false,
                )
                .await
            {
                if let Ok(ov_recent) = serde_json::from_str::<RecentFilings>(&ov_body) {
                    entries.extend(flatten_recent_filings(&ov_recent));
                }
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
        if matched_issuer_filings >= MAX_ISSUER_FORM4_FILINGS || xml_fetches >= MAX_FORM4_XML_FETCHES
        {
            // Check whether additional Form 4s remain within the 95-day window
            let has_more_in_window = entries[idx..].iter().any(|e| {
                (e.form == "4" || e.form == "4/A") && e.filing_date.as_str() >= cutoff.as_str()
            });
            if has_more_in_window && xml_fetches >= MAX_FORM4_XML_FETCHES {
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

        let doc_url = format!(
            "https://www.sec.gov/Archives/edgar/data/{cik_num}/{acc_nodashes}/{xml_doc}"
        );
        let doc_cache_key = format!("sec:form4:{acc}");
        xml_fetches += 1;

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
    let entries = flatten_recent_filings(&subs.filings.recent);
    Ok(extract_material_filings_from_entries(&entries, symbol, cik_num))
}

fn extract_material_filings_from_entries(
    entries: &[FilingIndexEntry],
    symbol: &str,
    cik_num: u64,
) -> Vec<TextEvidenceRecord> {
    let cutoff = (Utc::now() - Duration::days(180))
        .format("%Y-%m-%d")
        .to_string();

    let mut out = Vec::new();
    for entry in entries {
        if out.len() >= MAX_MATERIAL_FILINGS_PER_SYNC {
            break;
        }
        let form = entry.form.as_str();
        let is_material = matches!(
            form,
            "8-K" | "8-K/A" | "SC 13D" | "SC 13D/A" | "SC 13G" | "SC 13G/A" | "10-Q" | "10-K"
        );
        if !is_material {
            continue;
        }
        let filing_date = entry.filing_date.as_str();
        if filing_date < cutoff.as_str() {
            break;
        }

        let acc = entry.accession_number.as_str();
        let acc_nodashes = acc.replace('-', "");
        let doc = entry.primary_document.as_str();
        let url = if !doc.is_empty() && cik_num > 0 {
            Some(format!(
                "https://www.sec.gov/Archives/edgar/data/{cik_num}/{acc_nodashes}/{doc}"
            ))
        } else {
            None
        };

        let label = format_material_filing_label(form, &entry.items, &entry.primary_doc_description);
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

fn is_priority_8k_item(code: &str) -> bool {
    matches!(
        code.trim(),
        "4.02" | "1.03" | "1.05" | "5.02" | "2.02" | "1.01" | "1.02" | "2.01" | "2.05" | "2.06" | "8.01"
    )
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
                "edgar_8k",
                &cache_key,
                &primary_url,
                TTL_8K_DOC_SECS,
                false,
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

        if needs_exhibit {
            if let Some(ex_href) = find_exhibit_99_1_href(&html) {
                let ex_doc = ex_href.rsplit('/').next().unwrap_or(&ex_href);
                if ex_doc.to_lowercase().ends_with(".htm")
                    || ex_doc.to_lowercase().ends_with(".html")
                {
                    let ex_url = format!(
                        "https://www.sec.gov/Archives/edgar/data/{cik_num}/{acc_nodashes}/{ex_doc}"
                    );
                    let ex_key = format!("sec:8k_ex991:{acc}");
                    if let Ok((ex_html, _)) = clients
                        .cached_get(
                            db,
                            &clients.sec_http,
                            Some(&clients.sec_limiter),
                            "edgar_8k",
                            &ex_key,
                            &ex_url,
                            TTL_8K_DOC_SECS,
                            false,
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
        }

        if final_summary.is_none() {
            if let Some(line) = primary_summary {
                final_summary = Some((line, "primary_html"));
            }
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

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Strips `<script>`, `<style>`, `<ix:header>`, and `<ix:hidden>` blocks, converts block
/// HTML tags to newlines, decodes entities, and returns clean plain text paragraphs.
pub fn html_to_clean_lines(html: &str) -> Vec<String> {
    let mut cleaned = strip_html_blocks(html, &["script", "style", "ix:header", "ix:hidden"]);
    for br in [
        "</p>", "</P>", "</div>", "</DIV>", "</tr>", "</TR>", "</li>", "</LI>", "</h1>", "</H1>",
        "</h2>", "</H2>", "</h3>", "</H3>", "<br>", "<br/>", "<br />", "<BR>", "<BR/>",
    ] {
        cleaned = cleaned.replace(br, "\n");
    }

    let mut plain = String::with_capacity(cleaned.len().min(64_000));
    let mut in_tag = false;
    for ch in cleaned.chars() {
        match ch {
            '<' => {
                in_tag = true;
                plain.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => plain.push(ch),
            _ => {}
        }
    }

    let decoded = decode_basic_entities(&plain);
    decoded
        .lines()
        .map(|line| {
            line.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .trim()
                .to_string()
        })
        .filter(|l| !l.is_empty())
        .collect()
}

fn strip_html_blocks(input: &str, tag_names: &[&str]) -> String {
    let mut out = input.to_string();
    for tag in tag_names {
        let open_pat = format!("<{}", tag);
        let close_pat = format!("</{}>", tag);
        loop {
            let low = out.to_lowercase();
            let Some(start) = low.find(&open_pat) else {
                break;
            };
            if let Some(rel_end) = low[start..].find(&close_pat) {
                let end = start + rel_end + close_pat.len();
                out.replace_range(start..end, " ");
            } else {
                break;
            }
        }
    }
    out
}

fn decode_basic_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&#160;", " ")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&#8217;", "'")
        .replace("&#8216;", "'")
        .replace("&#8220;", "\"")
        .replace("&#8221;", "\"")
        .replace("&#8211;", "-")
        .replace("&#8212;", "-")
        .replace("&mdash;", "-")
        .replace("&ndash;", "-")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn is_8k_boilerplate(line: &str) -> bool {
    let low = line.to_lowercase();
    low.contains("shall not be deemed")
        || low.contains("for purposes of section 18")
        || low.contains("incorporated by reference")
        || low.contains("forward-looking statements")
        || low.contains("safe harbor")
        || low.contains("pursuant to the requirements of the securities exchange act")
        || low.starts_with("signatures")
        || low.starts_with("exhibit no")
        || low.starts_with("exhibit number")
}

/// Deterministically extracts a concise 1-line summary for target 8-K item codes from primary 8-K HTML.
pub fn extract_8k_one_line_summary(html: &str, item_codes: &[String]) -> Option<String> {
    let lines = html_to_clean_lines(html);
    if lines.is_empty() {
        return None;
    }

    let priority_order = [
        "4.02", "1.03", "1.05", "5.02", "2.01", "2.05", "2.06", "1.01", "1.02", "2.02", "8.01",
    ];
    let target_codes: Vec<&str> = priority_order
        .iter()
        .copied()
        .filter(|code| item_codes.iter().any(|c| c == code))
        .collect();

    for code in target_codes {
        let needle_a = format!("item {code}");
        let mut start_idx = None;
        for (i, line) in lines.iter().enumerate() {
            let low = line.to_lowercase();
            if low.starts_with(&needle_a) || low.contains(&format!("item {code}.")) || low.contains(&format!("item {code} ")) {
                start_idx = Some(i);
                break;
            }
        }
        let Some(idx) = start_idx else {
            continue;
        };

        for line in lines.iter().skip(idx + 1).take(12) {
            let low = line.to_lowercase();
            if low.starts_with("item ") && !low.starts_with(&needle_a) {
                break;
            }
            if low.starts_with("signature") {
                break;
            }
            if line.len() < 30 || is_8k_boilerplate(line) {
                continue;
            }
            return Some(first_sentence_snippet(line, 195));
        }
    }

    None
}

/// Finds a relative `.htm` / `.html` Exhibit 99.1 href inside an 8-K HTML document.
pub fn find_exhibit_99_1_href(html: &str) -> Option<String> {
    let low = html.to_lowercase();
    let mut pos = 0usize;
    while let Some(rel) = low[pos..].find("href=") {
        let attr_start = pos + rel + 5;
        let bytes = html.as_bytes();
        if attr_start >= bytes.len() {
            break;
        }
        let quote = bytes[attr_start] as char;
        let (val_start, val_end) = if quote == '"' || quote == '\'' {
            let rest = &html[attr_start + 1..];
            match rest.find(quote) {
                Some(e) => (attr_start + 1, attr_start + 1 + e),
                None => break,
            }
        } else {
            pos = attr_start + 1;
            continue;
        };
        let href = html[val_start..val_end].trim();
        let href_low = href.to_lowercase();
        let is_99_1 = (href_low.contains("99-1")
            || href_low.contains("99_1")
            || href_low.contains("991")
            || href_low.contains("99.1")
            || href_low.contains("ex99"))
            && (href_low.ends_with(".htm") || href_low.ends_with(".html"))
            && !href_low.starts_with("http");
        if is_99_1 {
            return Some(href.to_string());
        }
        pos = val_end + 1;
    }
    None
}

/// Extracts the leading substantive press-release headline from an Exhibit 99.1 HTML slice.
pub fn extract_exhibit_99_1_headline(html_slice: &str) -> Option<String> {
    let lines = html_to_clean_lines(html_slice);
    for line in lines.iter().take(25) {
        let trimmed = line.trim();
        let low = trimmed.to_lowercase();
        if trimmed.len() < 24 || trimmed.len() > 260 {
            continue;
        }
        if low.starts_with("exhibit ")
            || low.starts_with("for immediate release")
            || low.starts_with("news release")
            || low.starts_with("press release")
            || low.starts_with("investor contact")
            || low.starts_with("media contact")
            || low.starts_with("contacts:")
            || is_8k_boilerplate(trimmed)
        {
            continue;
        }
        return Some(first_sentence_snippet(trimmed, 195));
    }
    None
}

fn first_sentence_snippet(text: &str, max_chars: usize) -> String {
    let cleaned = clean_snippet(text, max_chars + 60);
    // Split on sentence boundary `. ` when at least 35 chars in and not a common abbreviation
    let bytes = cleaned.as_bytes();
    for i in 35..bytes.len().saturating_sub(2) {
        if bytes[i] == b'.' && bytes[i + 1] == b' ' {
            let prefix = &cleaned[..=i];
            let lower = prefix.to_lowercase();
            let abbrev = lower.ends_with("inc.")
                || lower.ends_with("corp.")
                || lower.ends_with("co.")
                || lower.ends_with("ltd.")
                || lower.ends_with("mr.")
                || lower.ends_with("ms.")
                || lower.ends_with("dr.")
                || lower.ends_with("u.s.")
                || lower.ends_with("no.");
            if !abbrev && prefix.chars().count() <= max_chars {
                return prefix.to_string();
            }
        }
    }
    clean_snippet(&cleaned, max_chars)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum FlowSpan {
    Q3m,
    Ytd6m,
    Ytd9m,
    Fy12m,
}

#[derive(Debug, Clone)]
struct FlowPoint {
    start: NaiveDate,
    end: NaiveDate,
    end_str: String,
    span: FlowSpan,
    fiscal_period: String,
    form: String,
    filed: String,
    priority: usize,
    val: f64,
}

#[derive(Debug, Clone)]
struct InstantPoint {
    filed: String,
    priority: usize,
    val: f64,
}

const REVENUE_CONCEPTS: &[&str] = &[
    "RevenueFromContractWithCustomerExcludingAssessedTax",
    "Revenues",
    "SalesRevenueNet",
    "RevenueFromContractWithCustomerIncludingAssessedTax",
    "RevenueFromContractWithCustomer",
    "Revenue",
];
const OPINC_CONCEPTS: &[&str] = &[
    "OperatingIncomeLoss",
    "ProfitLossFromOperatingActivities",
];
const NET_INCOME_CONCEPTS: &[&str] = &[
    "NetIncomeLoss",
    "ProfitLossAttributableToOwnersOfParent",
    "ProfitLoss",
];
const EPS_CONCEPTS: &[&str] = &[
    "EarningsPerShareDiluted",
    "DilutedEarningsLossPerShare",
];
const DILUTED_SHARES_CONCEPTS: &[&str] = &[
    "WeightedAverageNumberOfDilutedSharesOutstanding",
    "DilutedWeightedAverageShares",
    "WeightedAverageNumberOfSharesOutstandingBasic",
    "WeightedAverageShares",
];
const DA_COMBINED_CONCEPTS: &[&str] = &[
    "DepreciationDepletionAndAmortization",
    "DepreciationAndAmortization",
    "DepreciationAmortizationAndAccretionNet",
    "AdjustmentsForDepreciationAndAmortisationExpense",
    "DepreciationAndAmortisationExpense",
];
const OCF_CONCEPTS: &[&str] = &[
    "NetCashProvidedByUsedInOperatingActivities",
    "NetCashProvidedByUsedInOperatingActivitiesContinuingOperations",
    "CashFlowsFromUsedInOperatingActivities",
];
const CAPEX_CONCEPTS: &[&str] = &[
    "PaymentsToAcquirePropertyPlantAndEquipment",
    "PaymentsToAcquireProductiveAssets",
    "PaymentsToAcquireOilAndGasPropertyAndEquipment",
    "PaymentsToAcquireMachineryAndEquipment",
    "PurchaseOfPropertyPlantAndEquipmentClassifiedAsInvestingActivities",
    "PurchaseOfPropertyPlantAndEquipment",
];
const BUYBACK_CONCEPTS: &[&str] = &[
    "PaymentsForRepurchaseOfCommonStock",
    "PaymentsForRepurchaseOfEquity",
    "PaymentsToAcquireOrRedeemEntitysShares",
    "PurchaseOfTreasuryShares",
];
const CASH_COMBINED_CONCEPTS: &[&str] = &["CashCashEquivalentsAndShortTermInvestments"];
const CASH_ONLY_CONCEPTS: &[&str] = &[
    "CashAndCashEquivalentsAtCarryingValue",
    "Cash",
    "CashAndCashEquivalents",
];
const ST_INV_CONCEPTS: &[&str] = &[
    "MarketableSecuritiesCurrent",
    "ShortTermInvestments",
    "AvailableForSaleSecuritiesDebtSecuritiesCurrent",
    "OtherShortTermInvestments",
    "ShorttermDepositsNotClassifiedAsCashEquivalents",
];
const LT_DEBT_CONCEPTS: &[&str] = &[
    "LongTermDebtNoncurrent",
    "LongTermDebtAndCapitalLeaseObligations",
    "LongTermDebt",
    "NoncurrentPortionOfNoncurrentBorrowings",
    "LongtermBorrowings",
];
const ST_DEBT_COMBINED_CONCEPTS: &[&str] = &[
    "DebtCurrent",
    "CurrentBorrowingsAndCurrentPortionOfNoncurrentBorrowings",
];
const ST_DEBT_CURR_LT_CONCEPTS: &[&str] = &[
    "LongTermDebtCurrent",
    "LongTermDebtAndCapitalLeaseObligationsCurrent",
    "CurrentPortionOfLongtermBorrowings",
];
const ST_DEBT_BORROWINGS_CONCEPTS: &[&str] = &[
    "ShortTermBorrowings",
    "CommercialPaper",
    "ShorttermBorrowings",
];
const TOTAL_DEBT_FALLBACK_CONCEPTS: &[&str] = &["DebtAndCapitalLeaseObligations", "Borrowings"];
const EQUITY_CONCEPTS: &[&str] = &[
    "StockholdersEquity",
    "EquityAttributableToOwnersOfParent",
    "PartnersCapital",
];

#[derive(Debug, Default)]
struct XbrlPeriodBucket {
    form: String,
    filed_date: String,
    revenue: Option<f64>,
    eps_diluted: Option<f64>,
    operating_income: Option<f64>,
    da: Option<f64>,
    net_income: Option<f64>,
    ocf: Option<f64>,
    capex: Option<f64>,
    buybacks: Option<f64>,
    cash_st_inv: Option<f64>,
    total_debt: Option<f64>,
    equity: Option<f64>,
    diluted_shares: Option<f64>,
}

/// Pure parser for SEC EDGAR XBRL `companyfacts` JSON.
/// Extracts 5 years of quarterly (`Q1`–`Q4`, deriving standalone `Q2`/`Q3`/`Q4` from YTD/FY
/// for both income-statement and cash-flow-statement items) plus annual `FY` actuals and
/// balance-sheet instant snapshots (cash, non-overlapping debt, equity).
pub fn parse_xbrl_company_facts_json(
    body: &str,
    symbol: &str,
) -> Result<Vec<SecXbrlQuarterRecord>> {
    let root: serde_json::Value = serde_json::from_str(body).map_err(|e| CvcError::Source {
        source_name: "edgar_xbrl".into(),
        message: format!("failed parsing XBRL companyfacts JSON: {e}"),
    })?;

    let Some(facts) = root.get("facts") else {
        return Ok(Vec::new());
    };

    let primary_ccy = detect_primary_currency(facts);
    let ccy_slice = [primary_ccy.as_str()];
    let eps_unit = format!("{primary_ccy}/shares");
    let eps_slice = [eps_unit.as_str(), "USD/shares"];

    let rev_flows = collect_flow_points(facts, REVENUE_CONCEPTS, &ccy_slice, false);
    let opinc_flows = collect_flow_points(facts, OPINC_CONCEPTS, &ccy_slice, false);
    let ni_flows = collect_flow_points(facts, NET_INCOME_CONCEPTS, &ccy_slice, false);
    let eps_flows = collect_flow_points(facts, EPS_CONCEPTS, &eps_slice, false);
    let shares_flows = collect_flow_points(facts, DILUTED_SHARES_CONCEPTS, &["shares"], false);
    let da_flows = collect_flow_points(facts, DA_COMBINED_CONCEPTS, &ccy_slice, true);
    let ocf_flows = collect_flow_points(facts, OCF_CONCEPTS, &ccy_slice, false);
    let capex_flows = collect_flow_points(facts, CAPEX_CONCEPTS, &ccy_slice, true);
    let buyback_flows = collect_flow_points(facts, BUYBACK_CONCEPTS, &ccy_slice, true);

    // Resolve standalone quarters (including derived Q2/Q3/Q4 from YTD & FY) + FY
    let rev_resolved = resolve_flow_series(&rev_flows, true);
    let opinc_resolved = resolve_flow_series(&opinc_flows, true);
    let ni_resolved = resolve_flow_series(&ni_flows, true);
    let eps_resolved = resolve_flow_series(&eps_flows, false); // non-additive per-share
    let shares_resolved = resolve_flow_series(&shares_flows, false); // non-additive weighted avg
    let da_resolved = resolve_flow_series(&da_flows, true);
    let ocf_resolved = resolve_flow_series(&ocf_flows, true);
    let capex_resolved = resolve_flow_series(&capex_flows, true);
    let buyback_resolved = resolve_flow_series(&buyback_flows, true);

    // Balance-sheet instant snapshots keyed by `end` date
    let cash_combined = collect_instant_points(facts, CASH_COMBINED_CONCEPTS, &ccy_slice);
    let cash_only = collect_instant_points(facts, CASH_ONLY_CONCEPTS, &ccy_slice);
    let st_inv = collect_instant_points(facts, ST_INV_CONCEPTS, &ccy_slice);
    let lt_debt = collect_instant_points(facts, LT_DEBT_CONCEPTS, &ccy_slice);
    let st_debt_combined = collect_instant_points(facts, ST_DEBT_COMBINED_CONCEPTS, &ccy_slice);
    let st_debt_curr_lt = collect_instant_points(facts, ST_DEBT_CURR_LT_CONCEPTS, &ccy_slice);
    let st_debt_borrow = collect_instant_points(facts, ST_DEBT_BORROWINGS_CONCEPTS, &ccy_slice);
    let debt_fallback = collect_instant_points(facts, TOTAL_DEBT_FALLBACK_CONCEPTS, &ccy_slice);
    let equity_inst = collect_instant_points(facts, EQUITY_CONCEPTS, &ccy_slice);

    let mut buckets: HashMap<(String, String), XbrlPeriodBucket> = HashMap::new();

    macro_rules! merge_series {
        ($series:expr, $field:ident) => {
            for ((end_str, fp), (form, filed, val)) in $series {
                let b = buckets.entry((end_str, fp)).or_default();
                b.$field = Some(val);
                if b.filed_date.is_empty() || filed >= b.filed_date {
                    b.form = form;
                    b.filed_date = filed;
                }
            }
        };
    }

    merge_series!(rev_resolved, revenue);
    merge_series!(opinc_resolved, operating_income);
    merge_series!(ni_resolved, net_income);
    merge_series!(eps_resolved, eps_diluted);
    merge_series!(shares_resolved, diluted_shares);
    merge_series!(da_resolved, da);
    merge_series!(ocf_resolved, ocf);
    merge_series!(capex_resolved, capex);
    merge_series!(buyback_resolved, buybacks);

    // Attach balance-sheet instant snapshots to every bucket matching `period_end`
    for ((end_str, _), b) in buckets.iter_mut() {
        b.cash_st_inv = if let Some(c) = cash_combined.get(end_str) {
            Some(c.val)
        } else if let Some(c) = cash_only.get(end_str) {
            Some(c.val + st_inv.get(end_str).map(|s| s.val.max(0.0)).unwrap_or(0.0))
        } else {
            None
        };

        let st_part = if let Some(d) = st_debt_combined.get(end_str) {
            Some(d.val.max(0.0))
        } else {
            match (st_debt_curr_lt.get(end_str), st_debt_borrow.get(end_str)) {
                (Some(a), Some(b_v)) => Some(a.val.max(0.0) + b_v.val.max(0.0)),
                (Some(a), None) => Some(a.val.max(0.0)),
                (None, Some(b_v)) => Some(b_v.val.max(0.0)),
                (None, None) => None,
            }
        };
        let lt_part = lt_debt.get(end_str).map(|d| d.val.max(0.0));
        b.total_debt = match (lt_part, st_part) {
            (Some(lt), Some(st)) => Some(lt + st),
            (Some(lt), None) => Some(lt),
            (None, Some(st)) => Some(st),
            (None, None) => debt_fallback.get(end_str).map(|d| d.val.max(0.0)),
        };

        b.equity = equity_inst.get(end_str).map(|e| e.val);
    }

    let now = Utc::now().timestamp();
    let sym = symbol.to_uppercase();
    let mut quarterly: Vec<SecXbrlQuarterRecord> = Vec::new();
    let mut annual: Vec<SecXbrlQuarterRecord> = Vec::new();

    for ((period_end, fiscal_period), b) in buckets {
        let rec = SecXbrlQuarterRecord {
            symbol: sym.clone(),
            period_end,
            fiscal_period: fiscal_period.clone(),
            form: b.form,
            revenue_usd: b.revenue,
            eps_diluted: b.eps_diluted,
            operating_income_usd: b.operating_income,
            da_usd: b.da,
            net_income_usd: b.net_income,
            ocf_usd: b.ocf,
            capex_usd: b.capex,
            buybacks_usd: b.buybacks,
            cash_st_inv_usd: b.cash_st_inv,
            total_debt_usd: b.total_debt,
            equity_usd: b.equity,
            diluted_shares: b.diluted_shares,
            currency: Some(primary_ccy.clone()),
            filed_date: if b.filed_date.is_empty() {
                None
            } else {
                Some(b.filed_date)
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
    quarterly.truncate(20); // 5 full years of quarterly history
    annual.sort_by(|a, b| b.period_end.cmp(&a.period_end));
    annual.truncate(5);

    let mut combined = quarterly;
    combined.extend(annual);
    combined.sort_by(|a, b| b.period_end.cmp(&a.period_end));
    Ok(combined)
}

fn detect_primary_currency(facts: &serde_json::Value) -> String {
    for taxonomy in ["us-gaap", "ifrs-full"] {
        let Some(tax_obj) = facts.get(taxonomy).and_then(|v| v.as_object()) else {
            continue;
        };
        for concept in REVENUE_CONCEPTS.iter().chain(NET_INCOME_CONCEPTS.iter()) {
            if let Some(units) = tax_obj
                .get(*concept)
                .and_then(|c| c.get("units"))
                .and_then(|u| u.as_object())
            {
                if units.contains_key("USD") {
                    return "USD".to_string();
                }
                if let Some(k) = units
                    .keys()
                    .find(|k| k.len() == 3 && k.chars().all(|c| c.is_ascii_uppercase()))
                {
                    return k.clone();
                }
            }
        }
    }
    "USD".to_string()
}

fn collect_flow_points(
    facts: &serde_json::Value,
    concepts: &[&str],
    unit_keys: &[&str],
    take_abs: bool,
) -> Vec<FlowPoint> {
    // Deduplicate by (start, end, span): prefer newer `filed` date, and on equal `filed` date prefer lower `priority` index.
    let mut best: HashMap<(NaiveDate, NaiveDate, FlowSpan), FlowPoint> = HashMap::new();

    for taxonomy in ["us-gaap", "ifrs-full"] {
        let Some(tax_obj) = facts.get(taxonomy).and_then(|v| v.as_object()) else {
            continue;
        };
        for (priority, concept) in concepts.iter().enumerate() {
            let Some(entries) = extract_unit_entries(tax_obj.get(*concept), unit_keys) else {
                continue;
            };
            for e in entries {
                let Some(mut pt) = classify_flow_entry(&e, priority) else {
                    continue;
                };
                if take_abs {
                    pt.val = pt.val.abs();
                }
                let key = (pt.start, pt.end, pt.span);
                match best.get(&key) {
                    Some(cur) => {
                        let better = pt.filed > cur.filed
                            || (pt.filed == cur.filed && pt.priority < cur.priority);
                        if better {
                            best.insert(key, pt);
                        }
                    }
                    None => {
                        best.insert(key, pt);
                    }
                }
            }
        }
    }
    best.into_values().collect()
}

fn collect_instant_points(
    facts: &serde_json::Value,
    concepts: &[&str],
    unit_keys: &[&str],
) -> HashMap<String, InstantPoint> {
    let mut best: HashMap<String, InstantPoint> = HashMap::new();
    for taxonomy in ["us-gaap", "ifrs-full"] {
        let Some(tax_obj) = facts.get(taxonomy).and_then(|v| v.as_object()) else {
            continue;
        };
        for (priority, concept) in concepts.iter().enumerate() {
            let Some(entries) = extract_unit_entries(tax_obj.get(*concept), unit_keys) else {
                continue;
            };
            for e in entries {
                if e.start.is_some() {
                    continue; // Balance sheet instant facts have no `start`
                }
                let Some(val) = e.val.filter(|v| v.is_finite()) else {
                    continue;
                };
                let Some(form) = e.form.as_deref().map(str::trim) else {
                    continue;
                };
                if !matches!(form, "10-Q" | "10-K" | "10-Q/A" | "10-K/A" | "20-F") {
                    continue;
                }
                let Some(end_str) = e.end.as_deref().map(str::trim).filter(|s| s.len() == 10) else {
                    continue;
                };
                let filed = e.filed.clone().unwrap_or_default();
                let pt = InstantPoint {
                    filed,
                    priority,
                    val,
                };
                match best.get(end_str) {
                    Some(cur) => {
                        let better = pt.filed > cur.filed
                            || (pt.filed == cur.filed && pt.priority < cur.priority);
                        if better {
                            best.insert(end_str.to_string(), pt);
                        }
                    }
                    None => {
                        best.insert(end_str.to_string(), pt);
                    }
                }
            }
        }
    }
    best
}

/// Resolves standalone `Q1`–`Q4` and `FY` buckets from collected flow points,
/// optionally deriving missing standalone `Q2`/`Q3` (from YTD diffs) and `Q4` (from `FY - 9M YTD`).
fn resolve_flow_series(
    points: &[FlowPoint],
    derive_from_ytd: bool,
) -> HashMap<(String, String), (String, String, f64)> {
    let mut out: HashMap<(String, String), (String, String, f64)> = HashMap::new();
    let mut q3m_list: Vec<&FlowPoint> = Vec::new();
    let mut ytd6_list: Vec<&FlowPoint> = Vec::new();
    let mut ytd9_list: Vec<&FlowPoint> = Vec::new();
    let mut fy_list: Vec<&FlowPoint> = Vec::new();

    for p in points {
        match p.span {
            FlowSpan::Q3m => {
                q3m_list.push(p);
                let key = (p.end_str.clone(), p.fiscal_period.clone());
                let replace = out
                    .get(&key)
                    .map(|(_, f, _)| p.filed >= *f)
                    .unwrap_or(true);
                if replace {
                    out.insert(key, (p.form.clone(), p.filed.clone(), p.val));
                }
            }
            FlowSpan::Ytd6m => ytd6_list.push(p),
            FlowSpan::Ytd9m => ytd9_list.push(p),
            FlowSpan::Fy12m => {
                fy_list.push(p);
                let key = (p.end_str.clone(), "FY".to_string());
                let replace = out
                    .get(&key)
                    .map(|(_, f, _)| p.filed >= *f)
                    .unwrap_or(true);
                if replace {
                    out.insert(key, (p.form.clone(), p.filed.clone(), p.val));
                }
            }
        }
    }

    if !derive_from_ytd {
        return out;
    }

    let same_fy_start = |a: NaiveDate, b: NaiveDate| (a - b).num_days().abs() <= 5;

    // Derive standalone Q2 = YTD_6M - Q1(3M) when missing
    for y6 in &ytd6_list {
        let already = out.keys().any(|(e, fp)| e == &y6.end_str && fp != "FY");
        if already {
            continue;
        }
        if let Some(q1) = q3m_list.iter().find(|q| {
            same_fy_start(q.start, y6.start) && (60..=115).contains(&(y6.end - q.end).num_days())
        }) {
            out.insert(
                (y6.end_str.clone(), "Q2".to_string()),
                (y6.form.clone(), y6.filed.clone(), y6.val - q1.val),
            );
        }
    }

    // Derive standalone Q3 = YTD_9M - YTD_6M when missing
    for y9 in &ytd9_list {
        let already = out.keys().any(|(e, fp)| e == &y9.end_str && fp != "FY");
        if already {
            continue;
        }
        if let Some(y6) = ytd6_list.iter().find(|y| {
            same_fy_start(y.start, y9.start) && (60..=115).contains(&(y9.end - y.end).num_days())
        }) {
            out.insert(
                (y9.end_str.clone(), "Q3".to_string()),
                (y9.form.clone(), y9.filed.clone(), y9.val - y6.val),
            );
        }
    }

    // Derive standalone Q4 = FY_12M - YTD_9M when missing
    for fy in &fy_list {
        let already = out.keys().any(|(e, fp)| e == &fy.end_str && fp != "FY");
        if already {
            continue;
        }
        if let Some(y9) = ytd9_list.iter().find(|y| {
            same_fy_start(y.start, fy.start) && (60..=115).contains(&(fy.end - y.end).num_days())
        }) {
            out.insert(
                (fy.end_str.clone(), "Q4".to_string()),
                (fy.form.clone(), fy.filed.clone(), fy.val - y9.val),
            );
        }
    }

    out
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

fn classify_flow_entry(e: &XbrlFactEntry, priority: usize) -> Option<FlowPoint> {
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

    let (span, fiscal_period) = if (60..=115).contains(&days) {
        let fp = if matches!(raw_fp.as_str(), "Q1" | "Q2" | "Q3" | "Q4") {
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
        };
        (FlowSpan::Q3m, fp)
    } else if (155..=205).contains(&days) {
        (FlowSpan::Ytd6m, "YTD6".to_string())
    } else if (245..=295).contains(&days) {
        (FlowSpan::Ytd9m, "YTD9".to_string())
    } else if (330..=400).contains(&days) && (form.starts_with("10-K") || form == "20-F") {
        (FlowSpan::Fy12m, "FY".to_string())
    } else {
        return None;
    };

    Some(FlowPoint {
        start,
        end,
        end_str: end_str.to_string(),
        span,
        fiscal_period,
        form: form.to_string(),
        filed: e.filed.clone().unwrap_or_default(),
        priority,
        val,
    })
}

fn normalize_cik_10(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    let num: u64 = digits.parse().ok()?;
    if num == 0 {
        None
    } else {
        Some(format!("{num:010}"))
    }
}

/// Pure XML parser for SEC EDGAR Form 4 filings (backward-compatible helper without CIK gating).
pub fn parse_form4_xml(
    xml: &str,
    accession_no: &str,
    symbol: &str,
    filing_date: &str,
) -> Vec<InsiderTxRecord> {
    parse_form4_xml_strict(xml, accession_no, symbol, None, filing_date, false).transactions
}

/// Strict pure XML parser for SEC EDGAR Form 4 filings:
/// - Enforces `<issuerCik>` equality when `target_cik_padded` is provided
/// - Parses all `<reportingOwner>` blocks without overwriting CEO/director flags
/// - Links per-transaction `<footnoteId id="..."/>` (handling `Event::Empty` & `Event::Start`) to `<footnote id="...">`
/// - Guards against negated 10b5-1 disclaimers ("not pursuant to a 10b5-1 plan") and mixed-filing smearing
/// - Rejects `equitySwapInvolved` and direction mismatches (`P`↔`A`, `S`↔`D`)
/// - Captures direct/indirect ownership, `natureOfOwnership`, and `sharesOwnedFollowingTransaction`
pub fn parse_form4_xml_strict(
    xml: &str,
    accession_no: &str,
    symbol: &str,
    target_cik_padded: Option<&str>,
    filing_date: &str,
    is_amendment: bool,
) -> Form4ParseResult {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut path: Vec<String> = Vec::new();
    let mut issuer_cik_raw = String::new();
    let mut aff_10b5_1 = false;

    let mut owners: Vec<ReportingOwner> = Vec::new();
    let mut cur_owner: Option<ReportingOwner> = None;

    let mut footnotes: HashMap<String, String> = HashMap::new();
    let mut cur_footnote_id: Option<String> = None;
    let mut cur_footnote_text = String::new();

    #[derive(Default)]
    struct RawTx {
        date: String,
        code: String,
        ad_code: String,
        equity_swap: bool,
        shares: Option<f64>,
        price: Option<f64>,
        post_tx_shares: Option<f64>,
        ownership_type: String,
        nature: Option<String>,
        footnote_ids: Vec<String>,
    }

    let mut raw_txs: Vec<RawTx> = Vec::new();
    let mut cur_tx: Option<RawTx> = None;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if tag == "reportingOwner" {
                    cur_owner = Some(ReportingOwner::default());
                } else if tag == "nonDerivativeTransaction" {
                    cur_tx = Some(RawTx {
                        ownership_type: "D".to_string(),
                        ..Default::default()
                    });
                } else if tag == "footnote" {
                    cur_footnote_id = extract_xml_attr(&e, "id");
                    cur_footnote_text.clear();
                } else if tag == "footnoteId" {
                    if let Some(tx) = cur_tx.as_mut() {
                        if let Some(fid) = extract_xml_attr(&e, "id") {
                            if !tx.footnote_ids.contains(&fid) {
                                tx.footnote_ids.push(fid);
                            }
                        }
                    }
                }
                path.push(tag);
            }
            Ok(Event::Empty(e)) => {
                // `quick-xml` emits self-closing `<footnoteId id="F1"/>` as Event::Empty!
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if tag == "footnoteId" {
                    if let Some(tx) = cur_tx.as_mut() {
                        if let Some(fid) = extract_xml_attr(&e, "id") {
                            if !tx.footnote_ids.contains(&fid) {
                                tx.footnote_ids.push(fid);
                            }
                        }
                    }
                }
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if tag == "reportingOwner" {
                    if let Some(owner) = cur_owner.take() {
                        owners.push(owner);
                    }
                } else if tag == "nonDerivativeTransaction" {
                    if let Some(tx) = cur_tx.take() {
                        raw_txs.push(tx);
                    }
                } else if tag == "footnote" {
                    if let Some(fid) = cur_footnote_id.take() {
                        footnotes.insert(fid, cur_footnote_text.trim().to_string());
                    }
                    cur_footnote_text.clear();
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

                if cur_footnote_id.is_some() && tail == "footnote" {
                    if !cur_footnote_text.is_empty() {
                        cur_footnote_text.push(' ');
                    }
                    cur_footnote_text.push_str(&text);
                } else if tail == "issuerCik" && issuer_cik_raw.is_empty() {
                    issuer_cik_raw = text;
                } else if tail == "aff10b5One" {
                    if text == "1" || text.eq_ignore_ascii_case("true") {
                        aff_10b5_1 = true;
                    }
                } else if let Some(owner) = cur_owner.as_mut() {
                    match tail {
                        "rptOwnerCik" if owner.cik.is_none() => owner.cik = normalize_cik_10(&text),
                        "rptOwnerName" if owner.name.is_empty() => owner.name = text,
                        "officerTitle" if owner.officer_title.is_empty() => {
                            owner.officer_title = text
                        }
                        "isDirector" => {
                            owner.is_director = text == "1" || text.eq_ignore_ascii_case("true")
                        }
                        "isOfficer" => {
                            owner.is_officer = text == "1" || text.eq_ignore_ascii_case("true")
                        }
                        "isTenPercentOwner" => {
                            owner.is_ten_pct = text == "1" || text.eq_ignore_ascii_case("true")
                        }
                        _ => {}
                    }
                } else if let Some(tx) = cur_tx.as_mut() {
                    match tail {
                        "transactionCode" => tx.code = text,
                        "equitySwapInvolved" => {
                            tx.equity_swap = text == "1" || text.eq_ignore_ascii_case("true")
                        }
                        "value" => match parent {
                            "transactionDate" => tx.date = text,
                            "transactionShares" => {
                                tx.shares = text.replace(',', "").parse::<f64>().ok();
                            }
                            "transactionPricePerShare" => {
                                tx.price = text.replace(',', "").parse::<f64>().ok();
                            }
                            "transactionAcquiredDisposedCode" => {
                                tx.ad_code = text.to_uppercase();
                            }
                            "sharesOwnedFollowingTransaction" => {
                                tx.post_tx_shares = text.replace(',', "").parse::<f64>().ok();
                            }
                            "directOrIndirectOwnership" => {
                                let up = text.to_uppercase();
                                if up == "D" || up == "I" {
                                    tx.ownership_type = up;
                                }
                            }
                            "natureOfOwnership" => {
                                tx.nature = Some(clean_snippet(&text, 120));
                            }
                            _ => {}
                        },
                        _ => {}
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    let issuer_cik_padded = normalize_cik_10(&issuer_cik_raw);
    let issuer_matches = match target_cik_padded.and_then(normalize_cik_10) {
        Some(expected) => issuer_cik_padded.as_deref() == Some(expected.as_str()),
        None => true,
    };
    if !issuer_matches {
        return Form4ParseResult {
            issuer_cik_padded,
            issuer_matches: false,
            transactions: Vec::new(),
        };
    }

    // Aggregate reporting owners without letting trailing trusts/LPs overwrite CEO/director flags
    let any_officer = owners.iter().any(|o| o.is_officer);
    let any_director = owners.iter().any(|o| o.is_director);
    let any_ten_pct = owners.iter().any(|o| o.is_ten_pct);
    let is_corporate_insider = any_officer || any_director;

    let primary_owner = owners
        .iter()
        .find(|o| o.is_officer)
        .or_else(|| owners.iter().find(|o| o.is_director))
        .or_else(|| owners.first());

    let owner_name = primary_owner
        .map(|o| o.name.trim())
        .filter(|n| !n.is_empty())
        .unwrap_or("Unknown Insider")
        .to_string();
    let officer_title = owners
        .iter()
        .map(|o| o.officer_title.trim())
        .find(|t| !t.is_empty())
        .unwrap_or("");
    let insider_title = build_insider_title(officer_title, any_officer, any_director, any_ten_pct);
    let rpt_owner_cik = primary_owner.and_then(|o| o.cik.clone());

    // Pre-classify each footnote id once
    let fn_classes: HashMap<&str, Footnote10b51> = footnotes
        .iter()
        .map(|(id, txt)| (id.as_str(), classify_footnote_10b5_1(txt)))
        .collect();

    // Determine whether ANY transaction explicitly linked an affirmative 10b5-1 footnote
    // (if so, document-level `aff10b5One` should NOT smear onto unlinked discretionary lines!)
    let any_tx_explicit_10b5_1 = raw_txs.iter().any(|tx| {
        tx.footnote_ids
            .iter()
            .any(|fid| fn_classes.get(fid.as_str()) == Some(&Footnote10b51::Affirmative))
    });

    let mut out = Vec::new();
    let mut line_idx: i64 = 0;
    for tx in raw_txs {
        if tx.equity_swap {
            continue;
        }
        let code = tx.code.trim().to_uppercase();
        if code != "P" && code != "S" {
            continue;
        }
        // Cross-check Acquired/Disposed direction when present
        if (code == "P" && tx.ad_code == "D") || (code == "S" && tx.ad_code == "A") {
            continue;
        }
        let (Some(shares), Some(price)) = (tx.shares, tx.price) else {
            continue;
        };
        if !shares.is_finite() || !price.is_finite() || shares <= 0.0 || price <= 0.0 {
            continue;
        }

        let has_negated_fn = tx
            .footnote_ids
            .iter()
            .any(|fid| fn_classes.get(fid.as_str()) == Some(&Footnote10b51::Negated));
        let has_affirm_fn = tx
            .footnote_ids
            .iter()
            .any(|fid| fn_classes.get(fid.as_str()) == Some(&Footnote10b51::Affirmative));

        let is_10b5_1 = if has_negated_fn {
            false
        } else if has_affirm_fn {
            true
        } else if aff_10b5_1 && !any_tx_explicit_10b5_1 {
            true
        } else {
            false
        };

        let trade_date = if tx.date.trim().is_empty() {
            filing_date.to_string()
        } else {
            tx.date.trim().to_string()
        };

        out.push(InsiderTxRecord {
            accession_no: accession_no.to_string(),
            line_idx,
            symbol: symbol.to_uppercase(),
            filing_date: filing_date.to_string(),
            trade_date,
            insider_name: owner_name.clone(),
            insider_title: insider_title.clone(),
            tx_code: code,
            shares,
            price,
            usd_value: shares * price,
            is_10b5_1,
            is_corporate_insider,
            is_ten_pct_owner: any_ten_pct,
            ownership_type: tx.ownership_type,
            nature_of_ownership: tx.nature,
            post_tx_shares: tx.post_tx_shares.filter(|v| v.is_finite() && *v >= 0.0),
            rpt_owner_cik: rpt_owner_cik.clone(),
            is_amendment,
        });
        line_idx += 1;
    }

    Form4ParseResult {
        issuer_cik_padded,
        issuer_matches: true,
        transactions: out,
    }
}

fn extract_xml_attr(e: &quick_xml::events::BytesStart<'_>, attr_name: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        let k = String::from_utf8_lossy(attr.key.as_ref());
        if k.eq_ignore_ascii_case(attr_name) {
            let v = String::from_utf8_lossy(attr.value.as_ref()).trim().to_string();
            if !v.is_empty() {
                return Some(v);
            }
        }
    }
    None
}

fn classify_footnote_10b5_1(text: &str) -> Footnote10b51 {
    let low = text.to_lowercase();
    let Some(idx) = low.find("10b5-1") else {
        return Footnote10b51::None;
    };
    // Inspect up to 55 bytes preceding `10b5-1` for explicit negation clauses
    let mut win_start = idx.saturating_sub(55);
    while win_start > 0 && !low.is_char_boundary(win_start) {
        win_start -= 1;
    }
    let window = &low[win_start..idx];
    let negation_markers = [
        "not ",
        "not\t",
        "no ",
        "never ",
        "without ",
        "outside ",
        "does not ",
        "did not ",
        "was not ",
        "were not ",
        "non-10b5-1",
    ];
    if negation_markers.iter().any(|m| window.contains(m))
        || low.contains("non-10b5-1")
        || low.contains("not a rule 10b5-1")
        || low.contains("not pursuant to a rule 10b5-1")
        || low.contains("not pursuant to a 10b5-1")
    {
        Footnote10b51::Negated
    } else {
        Footnote10b51::Affirmative
    }
}

/// Deduplicates Form `4/A` amendments (superseding older Form `4` rows by same owner)
/// and joint indirect filings (`ownership_type == "I"` sharing trade/shares/price/nature).
pub fn dedup_form4_transactions(mut txs: Vec<InsiderTxRecord>) -> Vec<InsiderTxRecord> {
    if txs.len() <= 1 {
        return txs;
    }

    // Pass 1: Sort amendments and latest filing dates first so 4/A supersedes original 4
    txs.sort_by(|a, b| {
        b.is_amendment
            .cmp(&a.is_amendment)
            .then_with(|| b.filing_date.cmp(&a.filing_date))
            .then_with(|| b.is_corporate_insider.cmp(&a.is_corporate_insider))
            .then_with(|| a.accession_no.cmp(&b.accession_no))
            .then_with(|| a.line_idx.cmp(&b.line_idx))
    });

    // Drop originals superseded by a 4/A for the same (owner_key, trade_date, tx_code, shares_rounded)
    let mut amended_keys: HashSet<(String, String, String, i64)> = HashSet::new();
    let mut after_amend = Vec::with_capacity(txs.len());
    for tx in txs {
        let owner_key = tx
            .rpt_owner_cik
            .clone()
            .unwrap_or_else(|| tx.insider_name.trim().to_uppercase());
        let akey = (
            owner_key,
            tx.trade_date.clone(),
            tx.tx_code.clone(),
            tx.shares.round() as i64,
        );
        if tx.is_amendment {
            amended_keys.insert(akey);
            after_amend.push(tx);
        } else if !amended_keys.contains(&akey) {
            after_amend.push(tx);
        }
    }

    // Pass 2: Deduplicate joint indirect filings across distinct accessions, keeping highest-rank insider
    after_amend.sort_by(|a, b| {
        b.is_corporate_insider
            .cmp(&a.is_corporate_insider)
            .then_with(|| {
                let a_off = !a.insider_title.eq_ignore_ascii_case("Director")
                    && !a.insider_title.contains("10% Owner");
                let b_off = !b.insider_title.eq_ignore_ascii_case("Director")
                    && !b.insider_title.contains("10% Owner");
                b_off.cmp(&a_off)
            })
            .then_with(|| b.filing_date.cmp(&a.filing_date))
            .then_with(|| a.accession_no.cmp(&b.accession_no))
    });

    let mut seen_indirect: HashMap<(String, String, i64, i64, String), String> = HashMap::new();
    let mut out = Vec::with_capacity(after_amend.len());
    for tx in after_amend {
        if tx.ownership_type == "I" {
            let norm_nature = tx
                .nature_of_ownership
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let ikey = (
                tx.trade_date.clone(),
                tx.tx_code.clone(),
                tx.shares.round() as i64,
                (tx.price * 10_000.0).round() as i64,
                norm_nature,
            );
            if let Some(prev_acc) = seen_indirect.get(&ikey) {
                if prev_acc != &tx.accession_no {
                    continue; // duplicate joint-filer indirect line from another accession
                }
            } else {
                seen_indirect.insert(ikey, tx.accession_no.clone());
            }
        }
        out.push(tx);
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
