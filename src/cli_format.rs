//! Shared human-output formatting primitives: the single missing-value dash,
//! present-only joins, pluralization, note casing, word-boundary truncation,
//! and prediction-market naming. Every command renders through these so rules
//! live in exactly one place.

use std::collections::BTreeMap;

/// The single missing-value representation for every human-readable slot.
pub const DASH: &str = "—";

/// Joins only the present parts with ` · `, dropping absent legs entirely so
/// output never contains dangling `· —` or `· Not reported` tokens.
pub fn join_present(parts: &[Option<String>]) -> String {
    parts
        .iter()
        .flatten()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty() && *p != DASH)
        .collect::<Vec<_>>()
        .join(" · ")
}

/// `1 company` / `3 companies` — never a hardcoded plural on a count.
pub fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// Capitalizes the first letter of a note/reason fragment.
pub fn capitalize_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Formal filing-type names — raw slugs never reach stdout.
pub fn fmt_filing_type(event: &str) -> String {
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
pub fn fmt_market_ref(raw: &str) -> String {
    let (venue, id) = match raw.split_once(':') {
        Some((venue, rest)) => (venue, rest),
        None => ("", raw),
    };
    let tail = id_tail(id);
    match venue {
        "polymarket" => format!("Polymarket market {tail}"),
        "kalshi" => format!("Kalshi market {tail}"),
        "" => format!("market {tail}"),
        other => format!("{other} market {tail}"),
    }
}

/// Truncates at a word boundary, never slicing mid-word before the ellipsis:
/// `truncate_words("Board of Directors", 16)` is `"Board of…"`, not
/// `"Board of Director…"`.
pub fn truncate_words(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let head: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    let cut = head
        .rfind(char::is_whitespace)
        .map(|idx| head[..idx].trim_end())
        .unwrap_or(head.as_str());
    format!("{cut}…")
}

/// Display-shortened identifier: `…` plus the last 6 characters.
pub fn id_tail(id: &str) -> String {
    let chars: Vec<char> = id.chars().collect();
    let start = chars.len().saturating_sub(6);
    format!("…{}", chars[start..].iter().collect::<String>())
}

/// Human market reference resolved against linked/cached market titles
/// (keys are the raw `venue:external_id` metric keys). Falls back to the
/// shortened-id form when the title is unknown.
pub fn fmt_market_ref_resolved(raw: &str, titles: &BTreeMap<String, String>) -> String {
    match titles.get(raw) {
        Some(title) if !title.trim().is_empty() => title.trim().to_string(),
        _ => fmt_market_ref(raw),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
