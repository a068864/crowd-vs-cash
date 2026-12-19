//! Shared human-output formatting primitives: the single missing-value dash,
//! present-only joins, pluralization, note casing, word-boundary truncation,
//! and prediction-market naming. Every command renders through these so rules
//! live in exactly one place.

use std::collections::BTreeMap;

/// The single missing-value representation for every human-readable slot.
pub(crate) const DASH: &str = "—";

pub(crate) fn display_venue(venue: &str) -> &str {
    let trimmed = venue.trim();
    if trimmed.eq_ignore_ascii_case("polymarket") {
        "Polymarket"
    } else if trimmed.eq_ignore_ascii_case("kalshi") {
        "Kalshi"
    } else {
        trimmed
    }
}

/// Joins only the present parts with ` · `, dropping absent legs entirely so
/// output never contains dangling `· —` or `· Not reported` tokens.
#[must_use]
pub(crate) fn join_present(parts: &[Option<String>]) -> String {
    parts
        .iter()
        .flatten()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty() && *p != DASH)
        .collect::<Vec<_>>()
        .join(" · ")
}

/// `1 company` / `3 companies` — never a hardcoded plural on a count.
#[must_use]
pub(crate) fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// Capitalizes the first letter of a note/reason fragment.
#[must_use]
pub(crate) fn capitalize_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => {
            let mut out: String = first.to_uppercase().collect();
            out.push_str(chars.as_str());
            out
        }
        None => String::new(),
    }
}

/// Formal filing-type names — raw slugs never reach stdout.
#[must_use]
pub(crate) fn fmt_filing_type(event: &str) -> String {
    match event {
        "form4" | "form_4" => "SEC Form 4".to_string(),
        "form8k" | "8k" => "SEC Form 8-K".to_string(),
        "form10k" | "10k" => "SEC Form 10-K".to_string(),
        "form10q" | "10q" => "SEC Form 10-Q".to_string(),
        "sc13d" | "sc_13d" => "SEC Schedule 13D".to_string(),
        other => capitalize_first(other),
    }
}

/// Human-readable prediction-market reference: venue name plus a shortened
/// contract id (full ids are 40+ characters of screen noise).
#[must_use]
pub(crate) fn fmt_market_ref(raw: &str) -> String {
    let (venue, id) = match raw.split_once(':') {
        Some((venue, rest)) => (venue, rest),
        None => ("", raw),
    };
    let tail = id_tail(id);
    let label = display_venue(venue);
    if label.is_empty() {
        format!("market {tail}")
    } else {
        format!("{label} market {tail}")
    }
}

/// Truncates at a word boundary, never slicing mid-word before the ellipsis:
/// `truncate_words("Board of Directors", 16)` is `"Board of…"`, not
/// `"Board of Director…"`.
pub(crate) fn truncate_words(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let head: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    let cut = head
        .rfind(char::is_whitespace)
        .map_or(head.as_str(), |idx| head[..idx].trim_end());
    format!("{cut}…")
}

/// Display-shortened identifier: `…` plus the last 6 characters.
fn is_scale_or_unit_token(tok: &str) -> bool {
    let clean = tok
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '%')
        .to_ascii_lowercase();
    matches!(
        clean.as_str(),
        "%" | "percent"
            | "percentage"
            | "billion"
            | "million"
            | "thousand"
            | "trillion"
            | "bps"
            | "basis"
            | "points"
            | "pp"
            | "shares"
            | "share"
            | "days"
            | "months"
            | "years"
            | "x"
    )
}

fn is_dangling_connector(tok: &str) -> bool {
    let clean = tok
        .trim_matches(|c: char| !c.is_ascii_alphanumeric())
        .to_ascii_lowercase();
    matches!(
        clean.as_str(),
        "of" | "to"
            | "by"
            | "at"
            | "for"
            | "in"
            | "with"
            | "an"
            | "a"
            | "the"
            | "and"
            | "or"
            | "as"
            | "from"
            | "per"
            | "was"
            | "were"
    )
}

/// Truncates prose excerpts on token/clause boundaries, never clipping mid-number
/// or splitting a numeric literal (`$4.75`) from its adjacent unit (`billion`, `million`, `%`, `bps`).
#[must_use]
pub(crate) fn truncate_prose_safe(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.is_empty() {
        return String::new();
    }
    let joined_len: usize =
        tokens.iter().map(|t| t.chars().count()).sum::<usize>() + tokens.len() - 1;
    if joined_len <= max_chars {
        return tokens.join(" ");
    }

    let limit = max_chars.saturating_sub(1);
    let mut kept_end = 0usize;
    let mut cur_len = 0usize;
    for (idx, tok) in tokens.iter().enumerate() {
        let tok_len = tok.chars().count();
        let next_len = if idx == 0 {
            tok_len
        } else {
            cur_len + 1 + tok_len
        };
        if next_len > limit {
            break;
        }
        cur_len = next_len;
        kept_end = idx + 1;
    }

    if kept_end == 0 {
        return truncate_words(&tokens.join(" "), max_chars);
    }

    // Never separate a number from its adjacent scale/unit token (`$4.75` | `billion`).
    if kept_end < tokens.len()
        && is_scale_or_unit_token(tokens[kept_end])
        && kept_end > 1
        && tokens[kept_end - 1].chars().any(|c| c.is_ascii_digit())
    {
        kept_end -= 1;
    }
    // Also back off dangling currency prefix or connector words when safe.
    while kept_end > 1
        && (tokens[kept_end - 1] == "$" || is_dangling_connector(tokens[kept_end - 1]))
    {
        kept_end -= 1;
    }

    let mut out = tokens[..kept_end].join(" ");
    out = out
        .trim_end_matches([',', ';', ':', '-', '\u{2014}', '\u{2013}'])
        .trim_end()
        .to_string();
    if out.is_empty() {
        truncate_words(&tokens.join(" "), max_chars)
    } else {
        format!("{out}\u{2026}")
    }
}

#[must_use]
pub(crate) fn id_tail(id: &str) -> String {
    let chars: Vec<char> = id.chars().collect();
    let start = chars.len().saturating_sub(6);
    format!("…{}", chars[start..].iter().collect::<String>())
}

fn push_int_commas(out: &mut String, digits: &str) {
    for (i, ch) in digits.bytes().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch as char);
    }
}

#[must_use]
pub(crate) fn fmt_i64(value: i64) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + usize::from(value < 0));
    if value < 0 {
        out.push('-');
    }
    push_int_commas(&mut out, &digits);
    out
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "intentional saturating round to i64 for display formatting"
)]
#[must_use]
pub(crate) fn round_f64_i64(value: f64) -> i64 {
    value.round() as i64
}

#[must_use]
pub(crate) fn fmt_f64_commas(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return DASH.to_string();
    }
    let formatted = format!("{:.decimals$}", value.abs());
    let (int_part, frac_part) = formatted
        .split_once('.')
        .map_or((formatted.as_str(), None), |(i, f)| (i, Some(f)));
    let mut out = String::with_capacity(formatted.len() + int_part.len() / 3 + 1);
    if value < 0.0 && formatted.bytes().any(|b| b.is_ascii_digit() && b != b'0') {
        out.push('-');
    }
    push_int_commas(&mut out, int_part);
    if let Some(frac) = frac_part {
        out.push('.');
        out.push_str(frac);
    }
    out
}

#[must_use]
pub(crate) fn fmt_signed_f64_commas(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return DASH.to_string();
    }
    let rounded_zero = format!("{:.decimals$}", value.abs())
        .chars()
        .all(|c| c == '0' || c == '.');
    if rounded_zero {
        return fmt_f64_commas(0.0, decimals);
    }
    let base = fmt_f64_commas(value.abs(), decimals);
    if value > 0.0 {
        format!("+{base}")
    } else {
        format!("-{base}")
    }
}

fn fmt_pctl_with_unit(value: f64, unit: &str) -> String {
    if !value.is_finite() {
        return DASH.to_string();
    }
    let rounded = round_f64_i64(value.clamp(0.0, 100.0));
    let suffix = if (11..=13).contains(&(rounded % 100)) {
        "th"
    } else {
        match rounded % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        }
    };
    format!("{rounded}{suffix} {unit}")
}

#[must_use]
pub(crate) fn fmt_pctl(value: f64) -> String {
    fmt_pctl_with_unit(value, "percentile")
}

#[must_use]
pub(crate) fn fmt_pctl_short(value: f64) -> String {
    fmt_pctl_with_unit(value, "pctl")
}

/// Signed number with zero sign-normalization: `fmt_signed_f64(0.004, 2)` is
/// `"0.00"`, never `"+0.00"` or `"-0.00"`.
#[must_use]
pub(crate) fn fmt_signed_f64(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return "—".to_string();
    }
    let scale = 10f64.powi(i32::try_from(decimals).unwrap_or(i32::MAX));
    let rounded = (value * scale).round() / scale;
    if rounded == 0.0 {
        format!("{:.*}", decimals, 0.0)
    } else {
        format!("{value:.decimals$}")
    }
}

/// Strips upstream Markdown markers and noisy venue outcome suffixes from
/// prediction-market titles at render time; `--json` keeps raw titles.
#[must_use]
pub(crate) fn sanitize_market_title(title: &str) -> String {
    let scrubbed = crate::sources::scrub_terminal_controls(title);
    let mut text = scrubbed
        .replace("**", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    while let Some(open) = text.rfind('(').filter(|_| text.ends_with(')')) {
        let inner = &text[open + 1..text.len() - 1];
        let is_outcome_marker = inner == "Yes"
            || inner == "No"
            || inner == "NO"
            || (inner.contains("::") && inner.ends_with("bps"));
        if !is_outcome_marker {
            break;
        }
        text = text[..open].trim_end().to_string();
    }
    text
}

/// Cleans raw CFTC contract market labels for display; raw names stay in
/// `--json` and the COT `Code` column keeps the raw contract code.
#[must_use]
pub(crate) fn fmt_cot_market_name(raw: &str) -> String {
    match raw {
        "E-MINI S&P 500" => "E-Mini S&P 500".to_string(),
        "COPPER- #1" => "Copper".to_string(),
        "WTI-PHYSICAL" => "WTI Crude".to_string(),
        "SOFR-3M" => "SOFR 3M".to_string(),
        other => other.to_string(),
    }
}

/// Human market reference resolved against linked/cached market titles
/// (keys are the raw `venue:external_id` metric keys). Falls back to the
/// shortened-id form when the title is unknown.
#[must_use]
pub(crate) fn fmt_market_ref_resolved(raw: &str, titles: &BTreeMap<String, String>) -> String {
    match titles.get(raw) {
        Some(title) if !title.trim().is_empty() => title.trim().to_string(),
        _ => fmt_market_ref(raw),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_prose_safe_never_splits_numbers_or_units() {
        let sample = "As of September 26, 2026, our debt was $7.1 billion with senior notes of $4.75 billion";
        let clipped = truncate_prose_safe(sample, 80);
        assert!(
            !clipped.ends_with("$4.75\u{2026}") && !clipped.ends_with("of\u{2026}"),
            "must never split $4.75 from billion or leave dangling 'of': {clipped}"
        );
        let fits_unit = truncate_prose_safe(sample, sample.chars().count());
        assert_eq!(fits_unit, sample);
        let keeps_pair = truncate_prose_safe("$4.75 billion senior notes issued in Q3", 20);
        assert!(
            keeps_pair.starts_with("$4.75 billion"),
            "number + unit should stay intact when both fit: {keeps_pair}"
        );
        let drops_pair = truncate_prose_safe("Issued senior notes totaling $4.75 billion", 34);
        assert!(
            !drops_pair.contains("$4.75"),
            "if unit does not fit, number must also be dropped: {drops_pair}"
        );
    }

    #[test]
    fn sanitize_market_title_strips_markdown_and_outcome_suffixes() {
        assert_eq!(
            sanitize_market_title("**real GDP** beats forecast"),
            "real GDP beats forecast"
        );
        assert_eq!(
            sanitize_market_title("Will the Fed cut rates? (0:: 0 bps)"),
            "Will the Fed cut rates?"
        );
        assert_eq!(
            sanitize_market_title("Recession by March? (Yes)"),
            "Recession by March?"
        );
        // Meaningful parentheticals survive.
        assert_eq!(
            sanitize_market_title("Fed decision (March 2026)"),
            "Fed decision (March 2026)"
        );
    }

    #[test]
    fn cot_market_names_and_signed_numbers_follow_display_rules() {
        assert_eq!(fmt_cot_market_name("E-MINI S&P 500"), "E-Mini S&P 500");
        assert_eq!(fmt_cot_market_name("COPPER- #1"), "Copper");
        assert_eq!(fmt_cot_market_name("WTI-PHYSICAL"), "WTI Crude");
        assert_eq!(fmt_cot_market_name("SOFR-3M"), "SOFR 3M");
        assert_eq!(fmt_cot_market_name("GOLD"), "GOLD");
        assert_eq!(fmt_signed_f64(0.004, 2), "0.00");
        assert_eq!(fmt_signed_f64(-0.001, 2), "0.00");
        assert_eq!(fmt_signed_f64(3.94, 2), "3.94");
    }

    #[test]
    fn join_present_drops_absent_legs_and_never_leaves_dangling_separators() {
        assert_eq!(
            join_present(&[Some("a".into()), None, Some("b".into())]),
            "a · b"
        );
        assert_eq!(join_present(&[None::<String>, None]), "");
        assert_eq!(
            join_present(&[Some("a".into()), Some("b".into()), Some("c".into())]),
            "a · b · c"
        );
        // A leg that is only the dash is treated as absent, never rendered.
        assert_eq!(join_present(&[Some(DASH.into()), Some("x".into())]), "x");
    }

    #[test]
    fn plural_never_hardcodes_a_plural_on_a_count() {
        assert_eq!(plural(0, "match", "matches"), "0 matches");
        assert_eq!(plural(1, "match", "matches"), "1 match");
        assert_eq!(plural(2, "company", "companies"), "2 companies");
    }

    #[test]
    fn capitalize_first_only_touches_the_first_letter() {
        assert_eq!(capitalize_first("no cache yet"), "No cache yet");
        assert_eq!(capitalize_first(""), "");
    }

    #[test]
    fn truncate_words_never_slices_mid_word() {
        assert_eq!(truncate_words("Board of Directors", 16), "Board of…");
        assert_eq!(
            truncate_words("Chief Executive Officer and Director", 27),
            "Chief Executive Officer…"
        );
        assert_eq!(truncate_words("short", 16), "short");
        assert_eq!(truncate_words("anything", 0), "");
        // A single over-long word still truncates hard instead of looping.
        assert_eq!(truncate_words("supercalifragilistic", 8), "superca…");
    }

    #[test]
    fn market_refs_resolve_linked_titles_before_shortened_ids() {
        let mut titles = BTreeMap::new();
        titles.insert(
            "polymarket:1129799410589277".to_string(),
            "Will NVDA beat earnings?".to_string(),
        );
        titles.insert("kalshi:blank".to_string(), "   ".to_string());
        assert_eq!(
            fmt_market_ref_resolved("polymarket:1129799410589277", &titles),
            "Will NVDA beat earnings?"
        );
        // Blank titles fall through to the shortened id.
        assert_eq!(
            fmt_market_ref_resolved("kalshi:blank", &titles),
            "Kalshi market …blank"
        );
        assert_eq!(
            fmt_market_ref_resolved("kalshi:KXABC-26", &titles),
            "Kalshi market …ABC-26"
        );
    }

    #[test]
    fn filing_types_and_market_refs_are_human_readable() {
        assert_eq!(fmt_filing_type("form4"), "SEC Form 4");
        assert_eq!(fmt_filing_type("10q"), "SEC Form 10-Q");
        assert_eq!(fmt_filing_type("random"), "Random");
        assert_eq!(
            fmt_market_ref("polymarket:1129799410589277"),
            "Polymarket market …589277"
        );
        assert_eq!(fmt_market_ref("OAIAGI-26"), "market …AGI-26");
    }

    #[test]
    fn fmt_f64_commas_suppresses_negative_zero_and_title_strips_controls() {
        assert_eq!(fmt_f64_commas(-0.004, 2), "0.00");
        assert_eq!(fmt_f64_commas(-12.345, 2), "-12.35");
        assert_eq!(
            sanitize_market_title("Will \x1b[31mABC\x1b[0m\u{202E} beat? (Yes)"),
            "Will [31mABC [0m beat?"
        );
    }
}
