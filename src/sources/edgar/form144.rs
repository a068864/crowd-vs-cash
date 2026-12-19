use chrono::NaiveDate;
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::sources::clean_snippet;

use super::form4::normalize_cik_10;
use super::parse_edgar_xml_f64;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Form144ParseResult {
    pub issuer_matches: bool,
    pub xml_parsed: bool,
    pub seller_cik: Option<String>,
    pub seller_name: Option<String>,
    pub seller_relationship: Option<String>,
    pub planned_shares: Option<f64>,
    pub planned_value_usd: Option<f64>,
    pub approx_sale_date: Option<String>,
    pub plan_10b5_1_adoption_date: Option<String>,
    pub is_10b5_1: Option<bool>,
}

fn normalize_form144_date(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    for fmt in ["%Y-%m-%d", "%m/%d/%Y", "%m-%d-%Y"] {
        if let Ok(d) = NaiveDate::parse_from_str(s, fmt) {
            return Some(d.format("%Y-%m-%d").to_string());
        }
    }
    None
}

fn parse_positive_num(raw: &str) -> Option<f64> {
    parse_edgar_xml_f64(raw).filter(|v| v.is_finite() && *v > 0.0)
}

/// Strict pure XML parser for SEC EDGAR Form 144 / 144/A submissions.
/// Extracts reporting seller CIK/name/relationship, planned shares/value, approximate sale date,
/// and Rule 10b5-1 adoption date/flag across EDGAR's Form 144 schema variants.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "legacy Form 144 XML parser predating complexity ratchet"
)]
pub fn parse_form144_xml_strict(xml: &str, target_cik_padded: Option<&str>) -> Form144ParseResult {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut path: Vec<String> = Vec::new();
    let mut issuer_cik_raw = String::new();
    let mut seller_cik: Option<String> = None;
    let mut seller_name: Option<String> = None;
    let mut relationship_parts: Vec<String> = Vec::new();
    let mut planned_shares_sum = 0.0_f64;
    let mut has_planned_shares = false;
    let mut planned_value_sum = 0.0_f64;
    let mut has_planned_value = false;
    let mut approx_sale_date: Option<String> = None;
    let mut plan_date: Option<String> = None;
    let mut flag_10b5_1: Option<bool> = None;
    let mut remarks = String::new();
    let mut saw_any_tag = false;
    let mut buf = Vec::new();

    let mut handle_text = |text: &str, path: &[String]| {
        if text.is_empty() {
            return;
        }
        let tail = path.last().map_or("", std::string::String::as_str);
        let in_issuer = path
            .iter()
            .any(|p| p.eq_ignore_ascii_case("issuerInfo") || p.eq_ignore_ascii_case("issuer"));
        let in_owner_or_person = path.iter().any(|p| {
            p.eq_ignore_ascii_case("reportingOwner")
                || p.eq_ignore_ascii_case("personSalesInfo")
                || p.eq_ignore_ascii_case("reportingOwnerId")
                || p.eq_ignore_ascii_case("filerInfo")
        });

        match tail {
            "issuerCik" if issuer_cik_raw.is_empty() => {
                issuer_cik_raw = text.to_string();
            }
            "cik" if in_issuer && issuer_cik_raw.is_empty() => {
                issuer_cik_raw = text.to_string();
            }
            "rptOwnerCik" | "personSalesCik" if seller_cik.is_none() => {
                seller_cik = normalize_cik_10(text);
            }
            "cik" if in_owner_or_person && !in_issuer && seller_cik.is_none() => {
                seller_cik = normalize_cik_10(text);
            }
            "rptOwnerName"
            | "nameOfPersonForWhoseAccountTheSecuritiesAreToBeSold"
            | "personSalesName"
                if seller_name.is_none() =>
            {
                let cleaned = clean_snippet(text, 120);
                if !cleaned.is_empty() {
                    seller_name = Some(cleaned);
                }
            }
            "relationshipToIssuer" | "officerTitle" => {
                let cleaned = clean_snippet(text, 80);
                if !cleaned.is_empty()
                    && !relationship_parts
                        .iter()
                        .any(|r| r.eq_ignore_ascii_case(&cleaned))
                {
                    relationship_parts.push(cleaned);
                }
            }
            "isOfficer" if (text == "1" || text.eq_ignore_ascii_case("true")) => {
                if !relationship_parts
                    .iter()
                    .any(|r| r.eq_ignore_ascii_case("Officer"))
                {
                    relationship_parts.push("Officer".to_string());
                }
            }
            "isDirector" if (text == "1" || text.eq_ignore_ascii_case("true")) => {
                if !relationship_parts
                    .iter()
                    .any(|r| r.eq_ignore_ascii_case("Director"))
                {
                    relationship_parts.push("Director".to_string());
                }
            }
            "isTenPercentOwner" if (text == "1" || text.eq_ignore_ascii_case("true")) => {
                if !relationship_parts
                    .iter()
                    .any(|r| r.eq_ignore_ascii_case("10% Owner"))
                {
                    relationship_parts.push("10% Owner".to_string());
                }
            }
            "noOfUnitsSold" | "sharesToBeSold" => {
                if let Some(sh) = parse_positive_num(text) {
                    planned_shares_sum += sh;
                    has_planned_shares = true;
                }
            }
            "aggregateMarketValue" => {
                if let Some(val) = parse_positive_num(text) {
                    planned_value_sum += val;
                    has_planned_value = true;
                }
            }
            "approxSaleDate" if approx_sale_date.is_none() => {
                approx_sale_date = normalize_form144_date(text);
            }
            "datePlanAdopted" | "planAdoptionDate" | "rule10b51AdoptionDate"
                if plan_date.is_none() =>
            {
                plan_date = normalize_form144_date(text);
            }
            "rule10b51Flag" | "is10b51" | "aff10b5One" => {
                if text == "1"
                    || text.eq_ignore_ascii_case("true")
                    || text.eq_ignore_ascii_case("y")
                {
                    flag_10b5_1 = Some(true);
                } else if text == "0"
                    || text.eq_ignore_ascii_case("false")
                    || text.eq_ignore_ascii_case("n")
                {
                    flag_10b5_1 = Some(false);
                }
            }
            "remarks" | "remarksText" => {
                if !remarks.is_empty() {
                    remarks.push(' ');
                }
                remarks.push_str(text);
            }
            _ => {}
        }
    };

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                saw_any_tag = true;
                path.push(String::from_utf8_lossy(e.local_name().as_ref()).to_string());
            }
            Ok(Event::End(_)) => {
                path.pop();
            }
            Ok(Event::Text(e)) => {
                if let Ok(t) = e.unescape() {
                    handle_text(t.trim(), &path);
                }
            }
            Ok(Event::CData(e)) => {
                let t = String::from_utf8_lossy(e.as_ref());
                handle_text(t.trim(), &path);
            }
            Ok(Event::Eof) => break,
            Err(_) => {
                return Form144ParseResult::default();
            }
            _ => {}
        }
        buf.clear();
    }

    if !saw_any_tag || (seller_cik.is_none() && seller_name.is_none()) {
        return Form144ParseResult::default();
    }

    let issuer_cik_padded = normalize_cik_10(&issuer_cik_raw);
    let issuer_matches = match target_cik_padded.and_then(normalize_cik_10) {
        Some(expected) => issuer_cik_padded.as_deref() == Some(expected.as_str()),
        None => true,
    };

    if plan_date.is_none() && !remarks.is_empty() {
        let low = remarks.to_lowercase().replace("10b-5(1)", "10b5-1");
        if flag_10b5_1.is_none()
            && low.contains("10b5-1")
            && !low.contains("not pursuant to")
            && !low.contains("non-10b5-1")
        {
            flag_10b5_1 = Some(true);
        }
    }
    let is_10b5_1 = flag_10b5_1.or_else(|| plan_date.as_ref().map(|_| true));
    let seller_relationship =
        (!relationship_parts.is_empty()).then(|| relationship_parts.join(", "));

    Form144ParseResult {
        issuer_matches,
        xml_parsed: true,
        seller_cik,
        seller_name,
        seller_relationship,
        planned_shares: has_planned_shares.then_some(planned_shares_sum),
        planned_value_usd: has_planned_value.then_some(planned_value_sum),
        approx_sale_date,
        plan_10b5_1_adoption_date: plan_date,
        is_10b5_1,
    }
}

#[cfg(test)]
mod tests {
    use super::parse_form144_xml_strict;

    #[test]
    fn rejects_missing_or_mismatched_issuer_cik_and_reads_issuer_tag() {
        let missing_issuer = r#"<form><reportingOwner><rptOwnerName>Doe</rptOwnerName></reportingOwner></form>"#;
        let p_missing = parse_form144_xml_strict(missing_issuer, Some("0000320193"));
        assert!(p_missing.xml_parsed);
        assert!(!p_missing.issuer_matches);

        let issuer_tag = r#"<form><issuer><cik>0000320193</cik></issuer><reportingOwner><rptOwnerName>Doe</rptOwnerName></reportingOwner></form>"#;
        let p_match = parse_form144_xml_strict(issuer_tag, Some("0000320193"));
        assert!(p_match.xml_parsed && p_match.issuer_matches);
        let p_mismatch = parse_form144_xml_strict(issuer_tag, Some("0001045810"));
        assert!(p_mismatch.xml_parsed && !p_mismatch.issuer_matches);
    }
}
