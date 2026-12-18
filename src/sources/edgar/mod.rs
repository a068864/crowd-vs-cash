mod client;
mod filings;
mod form144;
mod form4;
mod xbrl;

use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, SeqAccess, Visitor};

pub use client::{
    Form4SyncData, fetch_acute_events_from_submissions, fetch_filing_text_diffs,
    fetch_form4_transactions, fetch_xbrl_company_facts, resolve_cik_and_name,
};
pub use filings::{
    extract_8k_one_line_summary, extract_exhibit_99_1_headline, find_exhibit_99_1_href,
    has_item_203_distress_or_replacement_indicator, html_to_clean_lines, html_to_prose_lines,
    is_priority_8k_item, normalize_8k_item_code, parse_item_203_obligation_principal_usd,
    parse_submissions_material_filings,
};
pub use form4::{Form4ParseResult, dedup_form4_transactions, parse_form4_xml_strict};
pub use form144::{Form144ParseResult, parse_form144_xml_strict};
pub use xbrl::{normalize_xbrl_share_scale, parse_xbrl_company_facts_json};

const SEC_TICKERS_URL: &str = "https://www.sec.gov/files/company_tickers.json";
const TTL_TICKERS_SECS: i64 = 7 * 86_400;
const TTL_SUBMISSIONS_SECS: i64 = 24 * 3_600;
const TTL_FORM4_XML_SECS: i64 = 30 * 86_400;
const TTL_FORM144_XML_SECS: i64 = 30 * 86_400;
const TTL_8K_DOC_SECS: i64 = 30 * 86_400;
const TTL_XBRL_SECS: i64 = 24 * 3_600;

const MAX_ISSUER_FORM4_FILINGS: usize = 80;
const MAX_FORM4_XML_FETCHES: usize = 120;
const MAX_FORM144_XML_FETCHES: usize = 30;
const MAX_OVERFLOW_SUBMISSION_FILES: usize = 3;
const MAX_OVERFLOW_SUBMISSION_FILES_TEXT_DIFFS: usize = 10;
const MAX_MATERIAL_FILINGS_PER_SYNC: usize = 10;
const MAX_FILING_TEXT_DOCS_PER_SYNC: usize = 6;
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
    #[serde(default)]
    report_date: Vec<String>,
    #[serde(default)]
    acceptance_date_time: Vec<String>,
    form: Vec<String>,
    primary_document: Vec<String>,
    #[serde(default)]
    items: Vec<RawItemList>,
    #[serde(default)]
    primary_doc_description: Vec<String>,
}

#[derive(Debug)]
struct RawItemList(Vec<String>);

impl<'de> Deserialize<'de> for RawItemList {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct ItemVisitor;
        impl<'de> Visitor<'de> for ItemVisitor {
            type Value = RawItemList;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("SEC filing item codes array or comma-separated string")
            }

            fn visit_str<E>(self, s: &str) -> std::result::Result<Self::Value, E> {
                Ok(RawItemList(
                    s.split(',')
                        .map(|part| part.trim().to_string())
                        .filter(|part| !part.is_empty())
                        .collect(),
                ))
            }

            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut out = Vec::new();
                while let Some(elem) = seq.next_element::<Option<String>>()? {
                    if let Some(s) = elem {
                        let t = s.trim();
                        if !t.is_empty() {
                            out.push(t.to_string());
                        }
                    }
                }
                Ok(RawItemList(out))
            }

            fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
                Ok(RawItemList(Vec::new()))
            }

            fn visit_bool<E>(self, _: bool) -> std::result::Result<Self::Value, E> {
                Ok(RawItemList(Vec::new()))
            }

            fn visit_i64<E>(self, _: i64) -> std::result::Result<Self::Value, E> {
                Ok(RawItemList(Vec::new()))
            }

            fn visit_u64<E>(self, _: u64) -> std::result::Result<Self::Value, E> {
                Ok(RawItemList(Vec::new()))
            }

            fn visit_f64<E>(self, _: f64) -> std::result::Result<Self::Value, E> {
                Ok(RawItemList(Vec::new()))
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(RawItemList(Vec::new()))
            }
        }
        deserializer.deserialize_any(ItemVisitor)
    }
}

#[derive(Debug, Clone)]
struct FilingIndexEntry {
    accession_number: String,
    filing_date: String,
    report_date: Option<String>,
    acceptance_datetime: Option<String>,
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
            report_date: recent
                .report_date
                .get(i)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            acceptance_datetime: recent
                .acceptance_date_time
                .get(i)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            form: recent.form[i].trim().to_string(),
            primary_document: recent.primary_document[i].trim().to_string(),
            items: recent.items.get(i).map_or_default(|raw| raw.0.clone()),
            primary_doc_description: recent
                .primary_doc_description
                .get(i)
                .map_or_default(|s| s.trim().to_string()),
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
