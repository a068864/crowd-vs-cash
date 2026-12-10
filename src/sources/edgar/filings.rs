use std::collections::HashSet;

use chrono::{Duration, NaiveDate, Utc};

use crate::db::repo::{SecAcuteEventKind, SecAcuteEventRecord, TextEvidenceRecord};
use crate::error::Result;
use crate::sources::{clean_snippet, evidence_id, match_html_entity, parse_source_json};

use super::{
    FilingIndexEntry, MAX_MATERIAL_FILINGS_PER_SYNC, SubmissionsResp, flatten_recent_filings,
    sec_path_filename,
};

/// Pure extractor for recent material SEC filings (8-K, SC 13D/13G, 10-Q/10-K) from submissions JSON.
pub fn parse_submissions_material_filings(
    body: &str,
    symbol: &str,
    cik_num: u64,
) -> Result<Vec<TextEvidenceRecord>> {
    let subs: SubmissionsResp = parse_source_json("edgar", "submissions JSON", body)?;
    let entries = flatten_recent_filings(&subs.filings.recent);
    Ok(extract_material_filings_from_entries(
        &entries, symbol, cik_num,
    ))
}

/// Pure zero-extra-call extractor for typed intra-quarter SEC acute events from `submissions/CIK*.json`.
pub fn parse_submissions_acute_events(
    body: &str,
    symbol: &str,
) -> Result<Vec<SecAcuteEventRecord>> {
    let subs: SubmissionsResp = parse_source_json("edgar", "submissions JSON", body)?;
    let entries = flatten_recent_filings(&subs.filings.recent);
    Ok(extract_acute_events_from_entries(&entries, symbol))
}

pub(super) fn extract_acute_events_from_entries(
    entries: &[FilingIndexEntry],
    symbol: &str,
) -> Vec<SecAcuteEventRecord> {
    let sym = symbol.trim().to_uppercase();
    let updated_at = Utc::now().timestamp();
    let mut seen: HashSet<(String, SecAcuteEventKind)> = HashSet::new();
    let mut out = Vec::new();

    for entry in entries {
        let acc = entry.accession_number.trim();
        let filing_date = entry.filing_date.trim();
        if acc.is_empty() || NaiveDate::parse_from_str(filing_date, "%Y-%m-%d").is_err() {
            continue;
        }
        let form = entry.form.trim();
        let mut push_event = |event_kind: SecAcuteEventKind, item_code: Option<&str>| {
            if seen.insert((acc.to_string(), event_kind)) {
                out.push(SecAcuteEventRecord {
                    symbol: sym.clone(),
                    accession_no: acc.to_string(),
                    event_kind,
                    form: form.to_string(),
                    item_code: item_code.map(str::to_string),
                    filing_date: filing_date.to_string(),
                    acceptance_datetime: entry.acceptance_datetime.clone(),
                    updated_at,
                });
            }
        };

        if matches!(form, "8-K" | "8-K/A") {
            for raw_item in &entry.items {
                let code = raw_item.trim();
                let kind = match code {
                    "1.01" => Some(SecAcuteEventKind::Item101MaterialAgreement),
                    "1.02" => Some(SecAcuteEventKind::Item102TerminationAgreement),
                    "2.03" => Some(SecAcuteEventKind::Item203DirectFinancialObligation),
                    "2.04" => Some(SecAcuteEventKind::Item204TriggeringEventAcceleration),
                    "4.01" => Some(SecAcuteEventKind::Item401AuditorChange),
                    "4.02" => Some(SecAcuteEventKind::Item402NonRelianceRestatement),
                    "5.02" => Some(SecAcuteEventKind::Item502OfficerDirectorChange),
                    _ => None,
                };
                if let Some(k) = kind {
                    push_event(k, Some(code));
                }
            }
        } else {
            let kind = match form {
                "NT 10-K" | "NT 10-K/A" => Some(SecAcuteEventKind::LateFilingNt10k),
                "NT 10-Q" | "NT 10-Q/A" => Some(SecAcuteEventKind::LateFilingNt10q),
                "144" | "144/A" => Some(SecAcuteEventKind::Form144PlannedSale),
                "SC 13D" | "SC 13D/A" => Some(SecAcuteEventKind::OwnershipSc13d),
                "SC 13G" | "SC 13G/A" => Some(SecAcuteEventKind::OwnershipSc13g),
                _ => None,
            };
            if let Some(k) = kind {
                push_event(k, None);
            }
        }
    }
    out
}

pub(super) fn extract_material_filings_from_entries(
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
            "8-K"
                | "8-K/A"
                | "SC 13D"
                | "SC 13D/A"
                | "SC 13G"
                | "SC 13G/A"
                | "144"
                | "144/A"
                | "10-Q"
                | "10-Q/A"
                | "10-K"
                | "10-K/A"
                | "20-F"
                | "20-F/A"
                | "NT 10-Q"
                | "NT 10-Q/A"
                | "NT 10-K"
                | "NT 10-K/A"
                | "NT 20-F"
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
        let url = sec_path_filename(&entry.primary_document)
            .filter(|_| cik_num > 0)
            .map(|doc| {
                format!("https://www.sec.gov/Archives/edgar/data/{cik_num}/{acc_nodashes}/{doc}")
            });

        let label =
            format_material_filing_label(form, &entry.items, &entry.primary_doc_description);
        let published_at = NaiveDate::parse_from_str(filing_date, "%Y-%m-%d")
            .ok()
            .and_then(|d| d.and_hms_opt(16, 0, 0))
            .map_or_else(|| Utc::now().timestamp(), |dt| dt.and_utc().timestamp());

        out.push(TextEvidenceRecord {
            id: evidence_id("sec_filing", acc),
            symbol: symbol.to_uppercase(),
            source: "sec_filing".to_string(),
            published_at,
            title_or_text: label,
            url,
        });
    }
    out
}

#[must_use]
pub fn is_priority_8k_item(code: &str) -> bool {
    matches!(
        code.trim(),
        "4.02"
            | "4.01"
            | "2.04"
            | "2.03"
            | "1.03"
            | "1.05"
            | "5.02"
            | "2.02"
            | "1.01"
            | "1.02"
            | "2.01"
            | "2.05"
            | "2.06"
            | "8.01"
    )
}

pub(super) fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Strips `<head>`, `<title>`, `<script>`, `<style>`, `<ix:header>`, and `<ix:hidden>` blocks,
/// converts block HTML tags to newlines, decodes entities, and returns clean plain text paragraphs.
#[must_use]
pub fn html_to_clean_lines(html: &str) -> Vec<String> {
    html_to_lines_inner(html, false)
}

/// Like `html_to_clean_lines`, but excludes HTML `<table>` data/financial/TOC blocks from
/// 10-K/10-Q/DEF 14A prose extraction while preserving genuine non-nested prose bullet cells.
#[must_use]
pub fn html_to_prose_lines(html: &str) -> Vec<String> {
    html_to_lines_inner(html, true)
}

fn find_balanced_table_end(html_after_open_lt: &str) -> Option<(usize, usize)> {
    let mut depth = 1usize;
    let mut pos = 0usize;
    while let Some(rel) = html_after_open_lt[pos..].find('<') {
        let lt = pos + rel;
        let rest = &html_after_open_lt[lt + 1..];
        let rest_bytes = rest.as_bytes();
        if rest_bytes.len() >= 6
            && rest_bytes[..6].eq_ignore_ascii_case(b"/table")
            && (rest_bytes.len() == 6
                || rest_bytes[6].is_ascii_whitespace()
                || rest_bytes[6] == b'>')
        {
            depth -= 1;
            let gt = rest.find('>')?;
            let after_close = lt + 1 + gt + 1;
            if depth == 0 {
                return Some((lt, after_close));
            }
            pos = after_close;
            continue;
        }
        if rest_bytes.len() >= 5
            && rest_bytes[..5].eq_ignore_ascii_case(b"table")
            && (rest_bytes.len() == 5
                || rest_bytes[5].is_ascii_whitespace()
                || rest_bytes[5] == b'>')
        {
            depth += 1;
        }
        pos = lt + 1;
    }
    None
}

fn is_prose_layout_table_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.chars().count() < 80 {
        return false;
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens.len() < 12 {
        return false;
    }
    let alpha_words = tokens
        .iter()
        .filter(|t| t.chars().any(|c| c.is_ascii_alphabetic()))
        .count();
    let numeric_tokens = tokens
        .iter()
        .filter(|t| {
            let s = t.trim_matches(|c: char| matches!(c, '(' | ')' | ',' | '.' | '$' | '%' | ';'));
            !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ','))
        })
        .count();
    if numeric_tokens >= 3 && alpha_words < 10 {
        return false;
    }
    // Reject trailing TOC page numbers like "... 28"
    if tokens.last().is_some_and(|last| {
        !last.is_empty()
            && last.len() <= 4
            && last.chars().all(|c| c.is_ascii_digit())
    }) && !trimmed.ends_with('.')
    {
        return false;
    }
    alpha_words * 2 >= tokens.len()
}

fn extract_prose_from_table(table_inner: &str, out: &mut Vec<String>) {
    // Any table with explicit headers (`<th`) or nested tables is treated as structured data.
    let low = table_inner.to_ascii_lowercase();
    if low.contains("<th") || low.contains("<table") {
        return;
    }
    let table_lines = html_to_lines_inner(table_inner, false);
    if table_lines.is_empty() {
        return;
    }
    let numeric_line_count = table_lines
        .iter()
        .filter(|l| {
            let trimmed = l.trim();
            !trimmed.is_empty()
                && trimmed.chars().filter(|c| c.is_ascii_digit()).count()
                    >= trimmed.chars().filter(|c| c.is_ascii_alphabetic()).count()
        })
        .count();
    if numeric_line_count * 3 >= table_lines.len().max(1) {
        return;
    }
    for line in table_lines {
        if is_prose_layout_table_line(&line) {
            out.push(line);
        }
    }
}

fn html_to_lines_inner(html: &str, skip_tables: bool) -> Vec<String> {
    const SKIP_BLOCKS: &[&str] = &["head", "title", "script", "style", "ix:header", "ix:hidden"];
    let mut lines: Vec<String> = Vec::new();
    let mut cur_line = String::with_capacity(256);
    let mut pending_space = false;
    let mut rest = html;

    let flush_line = |lines: &mut Vec<String>, cur_line: &mut String, pending_space: &mut bool| {
        if !cur_line.is_empty() {
            lines.push(std::mem::take(cur_line));
        }
        *pending_space = false;
    };

    while let Some(lt_pos) = rest.find('<') {
        if lt_pos > 0 {
            push_clean_segment(
                &rest[..lt_pos],
                &mut lines,
                &mut cur_line,
                &mut pending_space,
            );
        }
        let after_lt = &rest[lt_pos + 1..];
        let looks_like_tag = after_lt
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_alphabetic() || matches!(b, b'/' | b'!' | b'?'));
        if !looks_like_tag {
            if pending_space {
                cur_line.push(' ');
                pending_space = false;
            }
            cur_line.push('<');
            rest = after_lt;
            continue;
        }
        let Some(gt_rel) = after_lt.find('>') else {
            push_clean_segment(
                &rest[lt_pos..],
                &mut lines,
                &mut cur_line,
                &mut pending_space,
            );
            rest = "";
            break;
        };
        let full_tag = &rest[lt_pos..=lt_pos + 1 + gt_rel];
        let after_tag = &after_lt[gt_rel + 1..];

        if let Some(tag) = match_skip_block_tag(after_lt, SKIP_BLOCKS)
            && let Some(after_close) = skip_closing_tag_ci(after_lt, tag)
        {
            pending_space = !cur_line.is_empty();
            rest = after_close;
            continue;
        }

        if skip_tables
            && match_skip_block_tag(after_lt, &["table"]).is_some()
            && let Some((inner_end, table_end)) = find_balanced_table_end(after_tag)
        {
            flush_line(&mut lines, &mut cur_line, &mut pending_space);
            extract_prose_from_table(&after_tag[..inner_end], &mut lines);
            rest = &after_tag[table_end..];
            continue;
        }

        if matches!(
            full_tag,
            "</p>"
                | "</P>"
                | "</div>"
                | "</DIV>"
                | "</tr>"
                | "</TR>"
                | "</li>"
                | "</LI>"
                | "</h1>"
                | "</H1>"
                | "</h2>"
                | "</H2>"
                | "</h3>"
                | "</H3>"
                | "<br>"
                | "<br/>"
                | "<br />"
                | "<BR>"
                | "<BR/>"
        ) {
            flush_line(&mut lines, &mut cur_line, &mut pending_space);
        } else if !cur_line.is_empty() {
            pending_space = true;
        }
        rest = after_tag;
    }
    if !rest.is_empty() {
        push_clean_segment(rest, &mut lines, &mut cur_line, &mut pending_space);
    }
    flush_line(&mut lines, &mut cur_line, &mut pending_space);
    lines
}

fn push_clean_segment(
    seg: &str,
    lines: &mut Vec<String>,
    cur_line: &mut String,
    pending_space: &mut bool,
) {
    let mut push_ch = |ch: char| {
        if ch == '\n' {
            if !cur_line.is_empty() {
                lines.push(std::mem::take(cur_line));
            }
            *pending_space = false;
        } else if ch.is_whitespace() {
            if !cur_line.is_empty() {
                *pending_space = true;
            }
        } else {
            if *pending_space {
                cur_line.push(' ');
                *pending_space = false;
            }
            cur_line.push(ch);
        }
    };

    let mut rest = seg;
    while let Some(amp) = rest.find('&') {
        for ch in rest[..amp].chars() {
            push_ch(ch);
        }
        let after = &rest[amp..];
        if let Some((len, decoded)) = match_html_entity(after) {
            push_ch(decoded);
            rest = &after[len..];
        } else {
            push_ch('&');
            rest = &after[1..];
        }
    }
    for ch in rest.chars() {
        push_ch(ch);
    }
}

fn match_skip_block_tag<'a>(after_lt: &str, tag_names: &[&'a str]) -> Option<&'a str> {
    let bytes = after_lt.as_bytes();
    for &tag in tag_names {
        let len = tag.len();
        if bytes.len() > len
            && after_lt
                .get(..len)
                .is_some_and(|p| p.eq_ignore_ascii_case(tag))
            && (bytes[len].is_ascii_whitespace() || bytes[len] == b'>')
        {
            return Some(tag);
        }
    }
    None
}

fn skip_closing_tag_ci<'a>(haystack: &'a str, tag: &str) -> Option<&'a str> {
    let bytes = haystack.as_bytes();
    let tag_bytes = tag.as_bytes();
    let needle_len = tag_bytes.len() + 3; // "</" + tag + ">"
    let mut pos = 0;
    while let Some(rel) = haystack[pos..].find("</") {
        let start = pos + rel;
        if start + needle_len <= bytes.len()
            && bytes[start + 2..start + 2 + tag_bytes.len()].eq_ignore_ascii_case(tag_bytes)
            && bytes[start + 2 + tag_bytes.len()] == b'>'
        {
            return Some(&haystack[start + needle_len..]);
        }
        pos = start + 2;
    }
    None
}

#[cfg(test)]
fn strip_html_blocks(input: &str, tag_names: &[&str]) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let after_lt = &rest[lt + 1..];
        if let Some(tag) = match_skip_block_tag(after_lt, tag_names)
            && let Some(after_close) = skip_closing_tag_ci(&after_lt[tag.len()..], tag)
        {
            out.push(' ');
            rest = after_close;
            continue;
        }
        out.push('<');
        rest = after_lt;
    }
    out.push_str(rest);
    out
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
        || low.starts_with("departure of directors or certain officers")
        || low.starts_with("results of operations and financial condition")
        || low.starts_with("entry into a material definitive agreement")
        || low.starts_with("termination of a material definitive agreement")
        || low.starts_with("other events")
        || low.starts_with("financial statements and exhibits")
}

/// Deterministically extracts a concise 1-line summary for target 8-K item codes from primary 8-K HTML.
#[must_use]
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
            if low.starts_with(&needle_a)
                || low.contains(&format!("item {code}."))
                || low.contains(&format!("item {code} "))
            {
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
#[must_use]
pub fn find_exhibit_99_1_href(html: &str) -> Option<String> {
    let low = html.to_ascii_lowercase();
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
#[must_use]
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
            || !trimmed.contains(' ')
            || low.ends_with(".htm")
            || low.ends_with(".html")
            || low.ends_with(".xml")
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
                    "2.03" => "Direct Financial Obligation",
                    "2.04" => "Triggering Event / Acceleration",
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
        "10-Q/A" => "10-Q/A: Amended Quarterly Financial Report".to_string(),
        "10-K" => "10-K: Annual Financial Report".to_string(),
        "10-K/A" => "10-K/A: Amended Annual Financial Report".to_string(),
        "20-F" => "20-F: Annual Report (Foreign Private Issuer)".to_string(),
        "20-F/A" => "20-F/A: Amended Annual Report (Foreign Private Issuer)".to_string(),
        "144" | "144/A" => format!("{form}: Notice of Proposed Insider Sale"),
        "NT 10-Q" | "NT 10-Q/A" => format!("{form}: Notification of Late Quarterly Filing"),
        "NT 10-K" | "NT 10-K/A" => format!("{form}: Notification of Late Annual Filing"),
        "NT 20-F" => "NT 20-F: Notification of Late Annual Filing (20-F)".to_string(),
        _ if !desc.is_empty() && !desc.eq_ignore_ascii_case(form) => format!("{form}: {desc}"),
        _ => format!("{form} SEC Filing"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_html_blocks_preserves_header_tags_and_removes_head_and_script() {
        let html = "<html><HEAD><title>Drop</title></head><body><header>Keep header</header><script type=\"text/javascript\">bad()</script><p>Body</p><script>more()</script></body></html>";
        let stripped = strip_html_blocks(html, &["head", "script"]);
        assert!(!stripped.contains("Drop"));
        assert!(!stripped.contains("bad()"));
        assert!(!stripped.contains("more()"));
        assert!(stripped.contains("<header>Keep header</header>"));
        assert!(stripped.contains("<p>Body</p>"));
    }

    #[test]
    fn html_to_prose_lines_handles_utf8_whitespace_closing_and_nested_tables() {
        let html = "<html><body>\
            <table><tr><td><abcd\u{2014}123</td><td><table><tr><td>Inner</td></tr></table></td></tr></table   >\
            <p>Substantive liquidity prose after the table.</p>\
            </body></html>";
        let lines = html_to_prose_lines(html);
        assert_eq!(lines, vec!["Substantive liquidity prose after the table."]);
    }
}
