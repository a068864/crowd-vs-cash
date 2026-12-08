mod client;
mod filings;
mod form4;
mod xbrl;

use serde::Deserialize;

use self::filings::extract_item_codes;

pub use client::{
    Form4SyncData, fetch_filing_text_diffs, fetch_form4_transactions, fetch_xbrl_company_facts,
    resolve_cik_and_name,
};
pub use filings::{
    extract_8k_one_line_summary, extract_exhibit_99_1_headline, find_exhibit_99_1_href,
    html_to_clean_lines, is_priority_8k_item, parse_submissions_material_filings,
};
pub use form4::{
    Form4ParseResult, dedup_form4_transactions, parse_form4_xml, parse_form4_xml_strict,
};
pub use xbrl::parse_xbrl_company_facts_json;

const SEC_TICKERS_URL: &str = "https://www.sec.gov/files/company_tickers.json";
const TTL_TICKERS_SECS: i64 = 7 * 86_400;
const TTL_SUBMISSIONS_SECS: i64 = 24 * 3_600;
const TTL_FORM4_XML_SECS: i64 = 30 * 86_400;
const TTL_8K_DOC_SECS: i64 = 30 * 86_400;
const TTL_XBRL_SECS: i64 = 24 * 3_600;

const MAX_ISSUER_FORM4_FILINGS: usize = 80;
const MAX_FORM4_XML_FETCHES: usize = 120;
const MAX_OVERFLOW_SUBMISSION_FILES: usize = 3;
const MAX_MATERIAL_FILINGS_PER_SYNC: usize = 10;
const MAX_FILING_TEXT_DOCS_PER_SYNC: usize = 4;
const MAX_8K_SUMMARIES_PER_SYNC: usize = 4;
const MAX_EX99_1_SLICE_BYTES: usize = 65_536;

#[derive(Debug, Deserialize)]
struct SubmissionsResp {
    filings: SubmissionsFilings,
    #[serde(default)]
    sic: Option<String>,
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

fn sec_path_filename(raw: &str) -> Option<&str> {
    let name = raw.trim().rsplit(['/', '\\']).next()?;
    (!name.is_empty()
        && !matches!(name, "." | "..")
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '?' | '#')))
    .then_some(name)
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

#[cfg(test)]
mod path_tests {
    use super::sec_path_filename;

    #[test]
    fn sec_filenames_are_reduced_to_safe_path_components() {
        assert_eq!(sec_path_filename("folder/form4.xml"), Some("form4.xml"));
        assert_eq!(sec_path_filename("..\\form8k.htm"), Some("form8k.htm"));
        for unsafe_name in ["..", ".", "", "report.htm?x=1", "report.htm#x"] {
            assert_eq!(sec_path_filename(unsafe_name), None);
        }
    }
}
