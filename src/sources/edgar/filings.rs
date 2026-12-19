use std::collections::HashSet;

use chrono::{Duration, NaiveDate, Utc};

use crate::db::repo::{SecAcuteEventKind, SecAcuteEventRecord, TextEvidenceRecord};
use crate::error::Result;
use crate::sources::{clean_snippet, evidence_id, match_html_entity, parse_source_json};

use super::{
    FilingIndexEntry, MAX_MATERIAL_FILINGS_PER_SYNC, SubmissionsResp, flatten_recent_filings,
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
                    ..Default::default()
                });
            }
        };

        if matches!(form, "8-K" | "8-K/A") {
            for raw_item in &entry.items {
                let code = normalize_8k_item_code(raw_item);
                let kind = match code {
                    "1.01" => Some(SecAcuteEventKind::Item101MaterialAgreement),
                    "1.02" => Some(SecAcuteEventKind::Item102TerminationAgreement),
                    "1.03" => Some(SecAcuteEventKind::Item103BankruptcyReceivership),
                    "1.05" => Some(SecAcuteEventKind::Item105CybersecurityIncident),
                    "2.03" => Some(SecAcuteEventKind::Item203DirectFinancialObligation),
                    "2.04" => Some(SecAcuteEventKind::Item204TriggeringEventAcceleration),
                    "2.06" => Some(SecAcuteEventKind::Item206MaterialImpairments),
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
            continue;
        }

        let acc = entry.accession_number.as_str();
        let url = super::sec_archive_url(cik_num, acc, &entry.primary_document);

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

/// Normalizes a Form 8-K item code by trimming whitespace, stripping an optional
/// case-insensitive `"Item "` prefix, and removing trailing punctuation (e.g. `"Item 4.02."` -> `"4.02"`).
#[must_use]
pub fn normalize_8k_item_code(raw: &str) -> &str {
    let trimmed = raw.trim();
    let without_prefix = if trimmed.len() >= 5 && trimmed[..5].eq_ignore_ascii_case("item ") {
        trimmed[5..].trim_start()
    } else {
        trimmed
    };
    without_prefix.trim_end_matches(['.', ':', ';'])
}

#[must_use]
pub fn is_priority_8k_item(code: &str) -> bool {
    matches!(
        normalize_8k_item_code(code),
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
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, '.' | ','))
        })
        .count();
    if numeric_tokens >= 3 && alpha_words < 10 {
        return false;
    }
    // Reject trailing TOC page numbers like "... 28"
    if tokens.last().is_some_and(|last| {
        !last.is_empty() && last.len() <= 4 && last.chars().all(|c| c.is_ascii_digit())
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

        if is_block_break_tag(full_tag) {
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

fn is_block_break_tag(full_tag: &str) -> bool {
    let inner = full_tag
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .map(str::trim)
        .unwrap_or("");
    if let Some(after_slash) = inner.strip_prefix('/') {
        let name = after_slash
            .trim_start()
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        return ["p", "div", "tr", "li", "h1", "h2", "h3"]
            .iter()
            .any(|t| name.eq_ignore_ascii_case(t));
    }
    let name = inner
        .split(|c: char| c.is_ascii_whitespace() || c == '/')
        .next()
        .unwrap_or("");
    name.eq_ignore_ascii_case("br")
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
        || low.starts_with("bankruptcy or receivership")
        || low.starts_with("material cybersecurity incidents")
        || low.starts_with("completion of acquisition or disposition of assets")
        || low.starts_with("creation of a direct financial obligation")
        || low.starts_with("triggering events that accelerate or increase")
        || low.starts_with("costs associated with exit or disposal activities")
        || low.starts_with("material impairments")
        || low.starts_with("changes in registrant's certifying accountant")
        || low.starts_with("changes in registrant\u{2019}s certifying accountant")
        || low.starts_with("non-reliance on previously issued financial statements")
        || low.starts_with("other events")
        || low.starts_with("financial statements and exhibits")
}

/// Returns `true` when `line` is a genuine Form 8-K heading for `item_code` (not a prose
/// cross-reference like "The information set forth in Item 1.01 above is incorporated..."
/// and not a TOC line ending with a page number).
fn is_8k_item_heading_line(line: &str, item_code: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.len() > 160 {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    if low.contains("...") || low.contains("…") {
        return false;
    }
    let needle = format!("item {item_code}");
    let Some(pos) = low.find(&needle) else {
        return false;
    };
    let end = pos + needle.len();
    let left_ok = pos == 0 || !low.as_bytes()[pos - 1].is_ascii_alphanumeric();
    let right_ok = end == low.len() || !low.as_bytes()[end].is_ascii_alphanumeric();
    if !left_ok || !right_ok {
        return false;
    }
    // Reject prose cross-references mentioning "Item X.XX" mid-sentence.
    let before = low[..pos].trim();
    if !before.is_empty() {
        let is_section_prefix = before.starts_with("section ")
            || before.starts_with("part ")
            || before.ends_with('-')
            || before.ends_with('—')
            || before.ends_with('–')
            || before.ends_with(':');
        if !is_section_prefix {
            return false;
        }
    }
    if low.contains("incorporated herein by reference")
        || low.contains("incorporated by reference")
        || low.contains("set forth in item ")
        || low.contains("see item ")
        || low.contains("refer to item ")
    {
        return false;
    }
    // Reject TOC line ending with bare page number (e.g. "Item 2.03 Creation... 2").
    if !low.ends_with('.') {
        let tokens: Vec<&str> = low.split_whitespace().collect();
        if tokens.len() >= 3
            && tokens.last().is_some_and(|last| {
                (1..=3).contains(&last.len()) && last.chars().all(|c| c.is_ascii_digit())
            })
        {
            return false;
        }
    }
    true
}

/// Deterministically extracts a concise 1-line summary for target 8-K item codes from primary 8-K HTML.
#[must_use]
pub fn extract_8k_one_line_summary(html: &str, item_codes: &[String]) -> Option<String> {
    let lines = html_to_clean_lines(html);
    if lines.is_empty() {
        return None;
    }

    let priority_order = [
        "4.02", "4.01", "1.03", "1.05", "2.04", "2.03", "5.02", "2.01", "2.05", "2.06", "1.01",
        "1.02", "2.02", "8.01",
    ];
    let target_codes: Vec<&str> = priority_order
        .iter()
        .copied()
        .filter(|code| {
            item_codes
                .iter()
                .any(|c| normalize_8k_item_code(c) == *code)
        })
        .collect();

    for code in target_codes {
        let needle_a = format!("item {code}");
        let start_idx = lines
            .iter()
            .position(|line| is_8k_item_heading_line(line, code));
        let Some(idx) = start_idx else {
            continue;
        };

        for line in lines.iter().skip(idx + 1).take(12) {
            let low = line.trim().to_lowercase();
            if is_other_item_heading(&low, &needle_a) {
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

fn extract_item_section_lines(lines: &[String], item_code: &str) -> Vec<String> {
    let needle = format!("item {item_code}");
    let Some(start) = lines
        .iter()
        .position(|line| is_8k_item_heading_line(line, item_code))
    else {
        return Vec::new();
    };
    let mut section = Vec::new();
    for line in lines.iter().skip(start) {
        let low = line.trim().to_ascii_lowercase();
        if !section.is_empty()
            && (is_other_item_heading(&low, &needle) || low.starts_with("signature"))
        {
            break;
        }
        section.push(line.clone());
    }
    section
}

fn is_other_item_heading(low_trimmed: &str, current_needle: &str) -> bool {
    let Some(rest) = low_trimmed.strip_prefix("item ") else {
        return false;
    };
    let starts_with_digit = rest.as_bytes().first().is_some_and(u8::is_ascii_digit);
    starts_with_digit && !low_trimmed.starts_with(current_needle)
}

fn line_has_obligation_context(low: &str) -> bool {
    const KEYWORDS: &[&str] = &[
        "principal",
        "facility",
        "credit",
        "loan",
        "note",
        "debenture",
        "bond",
        "borrowing",
        "debt",
        "obligation",
        "commitment",
        "lease",
        "indenture",
        "financing",
        "revolving",
        "aggregate",
        "tranche",
        "bridge",
        "draw",
        "commercial paper",
        "term loan",
        "senior",
    ];
    KEYWORDS.iter().any(|k| low.contains(k))
}

fn local_context_window(line_low: &str, start_byte: usize, end_byte: usize) -> String {
    let lo = line_low[..start_byte]
        .char_indices()
        .rev()
        .nth(48)
        .map_or(0, |(idx, _)| idx);
    let hi = line_low[end_byte..]
        .char_indices()
        .nth(48)
        .map_or(line_low.len(), |(idx, _)| end_byte + idx);
    line_low[lo..hi].to_string()
}

fn extract_max_principal_usd(lines: &[String]) -> Option<f64> {
    let section_has_context = lines
        .iter()
        .any(|l| line_has_obligation_context(&l.to_ascii_lowercase()));
    let mut best: Option<f64> = None;

    for line in lines {
        let low = line.to_ascii_lowercase();
        let line_ctx = line_has_obligation_context(&low);
        if !line_ctx && !section_has_context {
            continue;
        }
        let bytes = low.as_bytes();
        let mut idx = 0usize;
        while let Some(rel) = low[idx..].find('$') {
            let dollar_pos = idx + rel;
            let before_dollar = low[..dollar_pos].trim_end();
            let mut cursor = dollar_pos + 1;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            let num_start = cursor;
            let mut saw_digit = false;
            let mut saw_dot = false;
            while cursor < bytes.len() {
                let b = bytes[cursor];
                if b.is_ascii_digit() {
                    saw_digit = true;
                    cursor += 1;
                } else if b == b',' && saw_digit {
                    cursor += 1;
                } else if b == b'.' && !saw_dot && saw_digit {
                    saw_dot = true;
                    cursor += 1;
                } else {
                    break;
                }
            }
            if !saw_digit {
                idx = dollar_pos + 1;
                continue;
            }
            let num_clean = low[num_start..cursor].replace(',', "");
            let Ok(base) = num_clean.parse::<f64>() else {
                idx = cursor;
                continue;
            };

            let mut unit_start = cursor;
            while unit_start < bytes.len()
                && (bytes[unit_start].is_ascii_whitespace() || bytes[unit_start] == b'-')
            {
                unit_start += 1;
            }
            let mut unit_end = unit_start;
            while unit_end < bytes.len() && bytes[unit_end].is_ascii_alphabetic() {
                unit_end += 1;
            }
            let unit = &low[unit_start..unit_end];
            let attached_unit = unit_start == cursor && bytes.get(unit_end) != Some(&b'-');
            let mult = match unit {
                "trillion" => 1_000_000_000_000.0,
                "billion" | "bn" => 1_000_000_000.0,
                "b" if attached_unit => 1_000_000_000.0,
                "million" | "mm" | "mn" => 1_000_000.0,
                "m" if attached_unit => 1_000_000.0,
                "thousand" => 1_000.0,
                "k" if attached_unit => 1_000.0,
                _ => 1.0,
            };
            let end_byte = if mult > 1.0 { unit_end } else { cursor };
            let win = local_context_window(&low, dollar_pos, end_byte);
            let is_denomination_noise = before_dollar
                .rsplit_once(|c: char| !c.is_ascii_alphabetic())
                .map_or(before_dollar, |(_, tail)| tail)
                == "per"
                || win.contains("par value")
                || win.contains("per share")
                || win.contains("minimum denomination")
                || win.contains("integral multiple")
                || win.contains("increments of")
                || win.contains("per $1,000")
                || win.contains("per $1000");

            let usd = base * mult;
            if !is_denomination_noise && usd.is_finite() && usd >= 10_000.0 {
                best = Some(best.map_or(usd, |cur| cur.max(usd)));
            }
            idx = end_byte.max(dollar_pos + 1);
        }
    }
    best
}

/// Deterministically parses the largest direct financial obligation or facility principal (USD)
/// disclosed under Form 8-K Item 2.03 (following Item 1.01 incorporation-by-reference when needed).
/// Returns `None` when no concrete dollar obligation principal >= $10,000 can be extracted.
#[must_use]
pub fn parse_item_203_obligation_principal_usd(text_or_html: &str) -> Option<f64> {
    let lines: Vec<String> = if text_or_html.contains('<') && text_or_html.contains('>') {
        html_to_clean_lines(text_or_html)
    } else {
        text_or_html
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect()
    };
    if lines.is_empty() {
        return None;
    }

    let item_203 = extract_item_section_lines(&lines, "2.03");
    if !item_203.is_empty() {
        if let Some(v) = extract_max_principal_usd(&item_203) {
            return Some(v);
        }
        let incorporates_101 = item_203.iter().any(|l| {
            let low = l.to_ascii_lowercase();
            low.contains("1.01") || low.contains("incorporated herein by reference")
        });
        if incorporates_101 {
            let item_101 = extract_item_section_lines(&lines, "1.01");
            if let Some(v) = extract_max_principal_usd(&item_101) {
                return Some(v);
            }
        }
        return None;
    }

    let has_any_item_header = lines.iter().any(|l| {
        let low = l.trim().to_ascii_lowercase();
        low.strip_prefix("item ")
            .is_some_and(|rest| rest.as_bytes().first().is_some_and(u8::is_ascii_digit))
    });
    if has_any_item_header {
        return None;
    }

    extract_max_principal_usd(&lines)
}

/// Detects Item 2.03 distress, default, acceleration, or full credit-agreement replacement
/// indicators (excluding routine equipment leases or minor revolvers) for balance-sheet fallback.
#[must_use]
pub fn has_item_203_distress_or_replacement_indicator(text_or_html: &str) -> bool {
    let lines: Vec<String> = if text_or_html.contains('<') {
        html_to_clean_lines(text_or_html)
    } else {
        text_or_html
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect()
    };
    if lines.is_empty() {
        return false;
    }

    let item_203 = extract_item_section_lines(&lines, "2.03");
    let scoped_lines: Vec<String> = if !item_203.is_empty() {
        let incorporates_101 = item_203.iter().any(|l| {
            let low = l.to_ascii_lowercase();
            low.contains("1.01") || low.contains("incorporated herein by reference")
        });
        let mut combined = item_203;
        if incorporates_101 {
            combined.extend(extract_item_section_lines(&lines, "1.01"));
        }
        combined
    } else {
        let has_any_item_header = lines.iter().any(|l| {
            let low = l.trim().to_ascii_lowercase();
            low.strip_prefix("item ")
                .is_some_and(|rest| rest.as_bytes().first().is_some_and(u8::is_ascii_digit))
        });
        if has_any_item_header {
            return false;
        }
        lines
    };

    let normalized = scoped_lines
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();

    // Credit-agreement replacement / restructuring statements are factual transaction descriptors.
    const REPLACEMENT_MARKERS: &[&str] = &[
        "amended and restated credit agreement",
        "credit agreement replacement",
        "replaces its existing credit facility",
        "replaced its existing credit facility",
        "refinancing credit facility",
        "debt restructuring",
    ];
    // Distress / default / acceleration markers require non-hypothetical, non-negated,
    // non-customary-boilerplate sentence context so standard indenture/facility terms
    // ("contains customary events of default, upon which lenders may declare acceleration")
    // do not fire false positives.
    const DISTRESS_MARKERS: &[&str] = &[
        "event of default",
        "notice of default",
        "acceleration",
        "forbearance",
        "covenant breach",
        "covenant default",
        "covenant violation",
        "covenant waiver",
        "going concern",
    ];
    const CUSTOMARY_OR_HYPOTHETICAL_CUES: &[&str] = &[
        "customary",
        "contains events of default",
        "contains customary",
        "includes customary",
        "provides for acceleration",
        "subject to acceleration",
        "upon an event of default",
        "upon the occurrence of an event of default",
        "upon the occurrence of a default",
        "if an event of default",
        "in the event of a default",
        "in the event of default",
        "may accelerate",
        "may declare",
        "could accelerate",
        "would accelerate",
        "may result in",
        "could result in",
        "would result in",
        "no event of default",
        "no default has occurred",
        "not in default",
        "without default",
        "no covenant breach",
        "no covenant violation",
        "not raise substantial doubt",
        "no substantial doubt",
    ];

    for sentence in normalized.split(['.', ';', '!', '?']) {
        let sent = sentence.trim();
        if sent.is_empty() {
            continue;
        }
        if REPLACEMENT_MARKERS.iter().any(|m| sent.contains(m)) {
            return true;
        }
        if DISTRESS_MARKERS.iter().any(|m| sent.contains(m))
            && !CUSTOMARY_OR_HYPOTHETICAL_CUES
                .iter()
                .any(|cue| sent.contains(cue))
        {
            return true;
        }
    }
    false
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
            // `attr_start` sits right after ASCII `"href="`, so it is always a UTF-8 char
            // boundary and strictly advances past the current match.
            pos = attr_start;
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
                let c = normalize_8k_item_code(code);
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
    fn html_to_prose_lines_handles_utf8_whitespace_closing_and_nested_tables() {
        let html = "<html><body>\
            <table><tr><td><abcd\u{2014}123</td><td><table><tr><td>Inner</td></tr></table></td></tr></table   >\
            <p>Substantive liquidity prose after the table.</p>\
            </body></html>";
        let lines = html_to_prose_lines(html);
        assert_eq!(lines, vec!["Substantive liquidity prose after the table."]);
    }

    #[test]
    fn find_exhibit_99_1_href_skips_multibyte_char_after_href_without_panicking() {
        let html = "<a href=\u{201c}bad.htm\u{201d}>Curly</a><a href=\"ex99-1.htm\">99.1</a>";
        assert_eq!(
            find_exhibit_99_1_href(html).as_deref(),
            Some("ex99-1.htm"),
            "must find Exhibit 99.1 href cleanly"
        );
    }

    #[test]
    fn parse_item_203_obligation_principal_usd_extracts_facilities_and_skips_par_value() {
        let html_8k = r#"<html><body>
            <p>Common stock, $0.001 par value, issued at $25.00 per share.</p>
            <p><b>Item 2.03 Creation of a Direct Financial Obligation or an Obligation under an Off-Balance Sheet Arrangement of a Registrant.</b></p>
            <p>On December 1, 2026, the Company entered into a $5.0 billion revolving credit facility and issued $750 million of senior notes in minimum denominations of $2,000.</p>
            <p>Item 9.01 Financial Statements and Exhibits.</p>
        </body></html>"#;
        let parsed = parse_item_203_obligation_principal_usd(html_8k);
        assert!(
            parsed.is_some_and(|v| (v - 5_000_000_000.0).abs() < 1.0),
            "expected largest Item 2.03 principal ($5.0B), got {parsed:?}"
        );

        let incorp_101 = r#"
Item 1.01 Entry into a Material Definitive Agreement.
The Company entered into an indenture governing $1,500,000,000 aggregate principal amount of 5.25% senior unsecured notes due 2031, in denominations of $1,000.

Item 2.03 Creation of a Direct Financial Obligation.
The information set forth in Item 1.01 above is incorporated herein by reference.

SIGNATURE
"#;
        let parsed_101 = parse_item_203_obligation_principal_usd(incorp_101);
        assert!(
            parsed_101.is_some_and(|v| (v - 1_500_000_000.0).abs() < 1.0),
            "expected incorporated Item 1.01 principal ($1.5B), got {parsed_101:?}"
        );

        let par_only = r#"
Item 2.03 Creation of a Direct Financial Obligation.
The notes carry a par value of $0.001 per share and minimum denominations of $2,000.
"#;
        assert_eq!(
            parse_item_203_obligation_principal_usd(par_only),
            None,
            "par value / minimum denomination noise must never count as facility principal"
        );

        let unrelated = r#"
Item 5.02 Departure of Directors or Certain Officers.
Approved a $20 million executive equity retention grant.
"#;
        assert_eq!(
            parse_item_203_obligation_principal_usd(unrelated),
            None,
            "8-K without Item 2.03 must return None"
        );

        let compact_m = "Item 2.03 Creation of a Direct Financial Obligation.\nEntered into a $500M revolving credit facility.";
        assert_eq!(
            parse_item_203_obligation_principal_usd(compact_m),
            Some(500_000_000.0)
        );
        let compact_b = "Item 2.03 Creation of a Direct Financial Obligation.\nIssued $1.5B of senior notes.";
        assert_eq!(
            parse_item_203_obligation_principal_usd(compact_b),
            Some(1_500_000_000.0)
        );
        let compact_k = "Item 2.03 Creation of a Direct Financial Obligation.\nAssumed a $250K equipment loan.";
        assert_eq!(
            parse_item_203_obligation_principal_usd(compact_k),
            Some(250_000.0)
        );
        let non_suffix_word = "Item 2.03 Creation of a Direct Financial Obligation.\nAssumed a $500 mortgage fee.";
        assert_eq!(
            parse_item_203_obligation_principal_usd(non_suffix_word),
            None,
            "full-token match must not treat 'mortgage' as 'm'"
        );
        let tranche_b = "Item 2.03 Creation of a Direct Financial Obligation.\nEntered into a $500,000,000 B-1 term loan facility.";
        assert_eq!(
            parse_item_203_obligation_principal_usd(tranche_b),
            Some(500_000_000.0),
            "spaced 'B-1' tranche label must not scale by 1e9"
        );
        let series_b = "Item 2.03 Creation of a Direct Financial Obligation.\nBorrowed $250,000,000 B. Interest accrues at SOFR + 250 bps.";
        assert_eq!(
            parse_item_203_obligation_principal_usd(series_b),
            Some(250_000_000.0),
            "spaced 'B.' label must not scale by 1e9"
        );
    }

    #[test]
    fn has_item_203_distress_or_replacement_indicator_scopes_to_item_203() {
        let item203_distress = r#"
Item 2.03 Creation of a Direct Financial Obligation.
On December 1, 2026, the Company received a notice of default and acceleration.
Item 9.01 Financial Statements and Exhibits.
"#;
        assert!(has_item_203_distress_or_replacement_indicator(
            item203_distress
        ));

        let incorp_101 = r#"
Item 1.01 Entry into a Material Definitive Agreement.
The Company entered into an amended and restated credit agreement.
Item 2.03 Creation of a Direct Financial Obligation.
The information set forth in Item 1.01 above is incorporated herein by reference.
"#;
        assert!(has_item_203_distress_or_replacement_indicator(incorp_101));

        let item801_only = r#"
Item 2.03 Creation of a Direct Financial Obligation.
The Company entered into a routine equipment lease.
Item 8.01 Other Events.
The Company discussed market acceleration in Europe.
"#;
        assert!(!has_item_203_distress_or_replacement_indicator(
            item801_only
        ));

        let multiline_excerpt = "The lender issued an event of\ndefault notice.";
        assert!(has_item_203_distress_or_replacement_indicator(
            multiline_excerpt
        ));
    }

    #[test]
    fn item_203_distress_indicator_rejects_customary_indenture_boilerplate_and_keeps_realized() {
        let routine_revolver = r#"
Item 1.01 Entry into a Material Definitive Agreement.
On June 10, 2026, the Company entered into a $3.0 billion revolving credit facility. The Credit Agreement contains customary affirmative and negative covenants and customary events of default, upon the occurrence of which the lenders may accelerate the maturity of the loans. No event of default has occurred under the facility.

Item 2.03 Creation of a Direct Financial Obligation.
The information set forth in Item 1.01 above is incorporated herein by reference.
"#;
        assert!(
            !has_item_203_distress_or_replacement_indicator(routine_revolver),
            "routine Item 2.03 credit facility describing customary events of default / may accelerate must not flag distress"
        );

        let realized_forbearance = r#"
Item 2.03 Creation of a Direct Financial Obligation.
On June 10, 2026, following a covenant breach, the Company entered into a forbearance agreement with its senior lenders.
"#;
        assert!(
            has_item_203_distress_or_replacement_indicator(realized_forbearance),
            "realized covenant breach / forbearance under Item 2.03 must flag distress"
        );
    }

    #[test]
    fn extract_8k_items_skips_cross_references_titles_and_per_dollar_denominations() {
        // Two-line headings for Items 4.02, 4.01, 2.04, 2.03 must skip SEC item titles.
        let html_402 = r#"<html><body>
            <p>See Item 4.02 below for additional accounting disclosures.</p>
            <p>Item 4.02</p>
            <p>Non-Reliance on Previously Issued Financial Statements or a Related Audit Report or Completed Interim Review.</p>
            <p>On October 5, 2026, the Audit Committee concluded that previously issued FY2025 financial statements should no longer be relied upon.</p>
            <p>SIGNATURES</p>
        </body></html>"#;
        let summary_402 =
            extract_8k_one_line_summary(html_402, &["Item 4.02.".to_string()]).expect("4.02");
        assert!(
            summary_402.starts_with("On October 5, 2026, the Audit Committee concluded"),
            "Item 4.02 summary must skip cross-reference and SEC item title: {summary_402}"
        );

        let html_204 = r#"<html><body>
            <p>Item 2.04</p>
            <p>Triggering Events That Accelerate or Increase a Direct Financial Obligation or an Obligation under an Off-Balance Sheet Arrangement.</p>
            <p>On November 2, 2026, the administrative agent delivered an acceleration notice demanding immediate repayment of $450 million.</p>
        </body></html>"#;
        let summary_204 =
            extract_8k_one_line_summary(html_204, &["2.04".to_string()]).expect("2.04");
        assert!(
            summary_204.starts_with("On November 2, 2026, the administrative agent delivered"),
            "Item 2.04 summary must skip official SEC title line: {summary_204}"
        );

        // Item 2.03 principal parser must ignore "per $100,000" denomination noise and cross-ref preamble.
        let per_denom_8k = r#"
The information required by Item 2.03 is set forth below following our Item 1.01 summary.
Item 2.03 Creation of a Direct Financial Obligation.
The notes pay $52.50 interest per $100,000 principal amount and were issued in aggregate principal amount of $250 million.
"#;
        let parsed = parse_item_203_obligation_principal_usd(per_denom_8k);
        assert!(
            parsed.is_some_and(|v| (v - 250_000_000.0).abs() < 1.0),
            "expected $250M aggregate principal while skipping preamble cross-ref and 'per $100,000': {parsed:?}"
        );

        assert_eq!(
            normalize_8k_item_code("  Item 4.02. "),
            "4.02",
            "normalize_8k_item_code must strip whitespace, Item prefix, and trailing dot"
        );
    }

    #[test]
    fn extract_acute_events_maps_items_103_105_206_and_html_breaks_with_attrs() {
        let entries = vec![FilingIndexEntry {
            accession_number: "0001234567-26-000777".into(),
            form: "8-K".into(),
            filing_date: "2026-12-10".into(),
            report_date: Some("2026-12-10".into()),
            acceptance_datetime: None,
            primary_document: "d8k.htm".into(),
            items: vec!["1.03".into(), "1.05".into(), "2.06".into()],
            primary_doc_description: String::new(),
        }];
        let events = extract_acute_events_from_entries(&entries, "TEST");
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].item_code.as_deref(), Some("1.03"));
        assert_eq!(
            events[0].event_kind,
            SecAcuteEventKind::Item103BankruptcyReceivership
        );
        assert!(events[0].event_kind.is_distress_shock());
        assert_eq!(events[1].item_code.as_deref(), Some("1.05"));
        assert_eq!(
            events[1].event_kind,
            SecAcuteEventKind::Item105CybersecurityIncident
        );
        assert!(!events[1].event_kind.is_distress_shock());
        assert_eq!(events[2].item_code.as_deref(), Some("2.06"));
        assert_eq!(
            events[2].event_kind,
            SecAcuteEventKind::Item206MaterialImpairments
        );
        assert!(!events[2].event_kind.is_distress_shock());

        let lines = html_to_clean_lines(
            r#"<p>Line one</p >Line two<Br class="sep" /><div>Line three</DIV >"#,
        );
        assert_eq!(lines, vec!["Line one", "Line two", "Line three"]);
    }
}
