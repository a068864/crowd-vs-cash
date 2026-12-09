//! SEC filing text forensics: section extraction from 10-K/10-Q/DEF 14A primary documents,
//! `YoY` paragraph-level diffs, risk-keyword scanning, and 8-K priority-item watching.
//!
//! All functions are pure: callers (sources/edgar) fetch and decode HTML into clean lines
//! via `html_to_clean_lines`, then feed them here. Rows are persisted into
//! `edgar_filing_text_diffs` by the sync service.

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::db::repo::FilingTextDiffRecord;
use crate::sources::{clean_snippet, edgar};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Semantic token role in a contract-style redline diff.")]
pub enum RedlineKind {
    Unchanged,
    Removed,
    Added,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Word/phrase token annotated as unchanged, removed, or added.")]
pub struct RedlineToken {
    #[schemars(description = "Token diff classification (unchanged, removed, or added).")]
    pub kind: RedlineKind,
    #[schemars(description = "Token text content.")]
    pub text: String,
}

/// Computes merged word-level LCS redline tokens between `removed` and `added` text.
#[must_use]
pub fn compute_redline_tokens(removed: &str, added: &str) -> Vec<RedlineToken> {
    const MAX_WORDS: usize = 80;
    let a: Vec<&str> = removed.split_whitespace().take(MAX_WORDS).collect();
    let b: Vec<&str> = added.split_whitespace().take(MAX_WORDS).collect();
    if a.is_empty() && b.is_empty() {
        return Vec::new();
    }
    if a.is_empty() {
        return vec![RedlineToken {
            kind: RedlineKind::Added,
            text: b.join(" "),
        }];
    }
    if b.is_empty() {
        return vec![RedlineToken {
            kind: RedlineKind::Removed,
            text: a.join(" "),
        }];
    }

    let n = a.len();
    let m = b.len();
    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }

    let mut raw: Vec<(RedlineKind, &str)> = Vec::with_capacity(n + m);
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if a[i] == b[j] {
            raw.push((RedlineKind::Unchanged, b[j]));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            raw.push((RedlineKind::Removed, a[i]));
            i += 1;
        } else {
            raw.push((RedlineKind::Added, b[j]));
            j += 1;
        }
    }
    while i < n {
        raw.push((RedlineKind::Removed, a[i]));
        i += 1;
    }
    while j < m {
        raw.push((RedlineKind::Added, b[j]));
        j += 1;
    }

    let mut merged: Vec<RedlineToken> = Vec::new();
    for (kind, word) in raw {
        if let Some(last) = merged.last_mut()
            && last.kind == kind
        {
            last.text.push(' ');
            last.text.push_str(word);
        } else {
            merged.push(RedlineToken {
                kind,
                text: word.to_string(),
            });
        }
    }
    merged
}

#[must_use]
pub fn parse_redline_tokens_from_provenance(provenance_json: &str) -> Vec<RedlineToken> {
    serde_json::from_str::<serde_json::Value>(provenance_json)
        .ok()
        .and_then(|v| v.get("redline_tokens").cloned())
        .and_then(|arr| serde_json::from_value(arr).ok())
        // zero-fill: absent or invalid redline_tokens in stored provenance JSON defaults to empty
        .unwrap_or_default()
}

/// One named section of a filing, identified by case-insensitive heading prefixes.
#[derive(Debug, Clone, Copy)]
pub struct SectionSpec {
    /// Stable row identifier used as `item_code` in `edgar_filing_text_diffs`.
    pub item_code: &'static str,
    /// Case-insensitive line-start prefixes that identify the section heading.
    pub headings: &'static [&'static str],
}

/// Substantive 10-K narrative sections worth tracking `YoY`.
pub const ANNUAL_REPORT_SECTIONS: &[SectionSpec] = &[
    SectionSpec {
        item_code: "risk_factors",
        headings: &["item 1a.", "item 1a ", "risk factors"],
    },
    SectionSpec {
        item_code: "legal_proceedings",
        headings: &["item 3.", "item 3 ", "legal proceedings"],
    },
    SectionSpec {
        item_code: "mda",
        headings: &["item 7.", "item 7 ", "management's discussion and analysis"],
    },
    SectionSpec {
        item_code: "liquidity",
        headings: &["liquidity and capital resources"],
    },
    SectionSpec {
        item_code: "debt_covenants",
        headings: &[
            "debt and credit facilities",
            "long-term debt",
            "debt covenants",
            "credit facilities",
            "commitments and contingencies",
            "going concern",
        ],
    },
    SectionSpec {
        item_code: "critical_accounting",
        headings: &[
            "critical accounting estimates",
            "critical accounting policies",
        ],
    },
];

/// Substantive 10-Q narrative sections prioritized for intra-year thesis drift.
pub const QUARTERLY_REPORT_SECTIONS: &[SectionSpec] = &[
    SectionSpec {
        item_code: "risk_factors",
        headings: &["item 1a.", "item 1a ", "risk factors"],
    },
    SectionSpec {
        item_code: "legal_proceedings",
        headings: &["item 1. legal", "item 1 legal", "legal proceedings"],
    },
    SectionSpec {
        item_code: "liquidity",
        headings: &["liquidity and capital resources"],
    },
    SectionSpec {
        item_code: "debt_covenants",
        headings: &[
            "debt and credit facilities",
            "long-term debt",
            "debt covenants",
            "credit facilities",
            "commitments and contingencies",
            "going concern",
        ],
    },
    SectionSpec {
        item_code: "mda",
        headings: &["item 2.", "item 2 ", "management's discussion and analysis"],
    },
];

/// Substantive DEF 14A proxy sections worth tracking `YoY`.
pub const PROXY_SECTIONS: &[SectionSpec] = &[
    SectionSpec {
        item_code: "executive_comp",
        headings: &[
            "compensation discussion and analysis",
            "executive compensation",
        ],
    },
    SectionSpec {
        item_code: "say_on_pay",
        headings: &["say-on-pay", "say on pay", "advisory vote to approve"],
    },
    SectionSpec {
        item_code: "golden_parachutes",
        headings: &["golden parachute"],
    },
    SectionSpec {
        item_code: "clawback",
        headings: &["clawback", "recoupment"],
    },
    SectionSpec {
        item_code: "related_party",
        headings: &[
            "related party transactions",
            "related person transactions",
            "certain relationships and related",
        ],
    },
];

/// Red-flag vocabulary scanned in newly added paragraphs (case-insensitive).
pub const RISK_KEYWORDS: &[&str] = &[
    "going concern",
    "material weakness",
    "restatement",
    "non-reliance",
    "impairment",
    "cybersecurity incident",
    "data breach",
    "ransomware",
    "bankruptcy",
    "chapter 11",
    "receivership",
    "delisting",
    "covenant violation",
    "default",
    "sec investigation",
    "subpoena",
];

/// Heading detection heuristic: a heading line is short, starts with the pattern,
/// and stays within a small word count so body prose starting with the phrase
/// is not mistaken for a heading.
#[cfg(test)]
fn is_heading(line: &str, pattern: &str) -> bool {
    line.len() <= 90 && is_heading_low(&line.to_lowercase(), pattern)
}

fn is_heading_low(low: &str, pattern: &str) -> bool {
    low.starts_with(pattern) && low.split_whitespace().count() <= 10
}

/// End-of-section markers: the next heading of any spec, any "Item N" heading,
/// signature blocks, or an explicit table-of-contents label.
fn is_section_boundary_low(low: &str) -> bool {
    (low.starts_with("item ") && low.len() <= 90 && low.split_whitespace().count() <= 14)
        || low == "signatures"
        || low.starts_with("signatures ")
        || low == "table of contents"
}

/// Maximum raw body lines read from one section. Longer sections are compared
/// head-first and the caller labels the row `truncated_head`.
const SECTION_LINE_CAP: usize = 4_000;

/// Extracts one section body (lines between its heading and the next heading).
/// Returns `None` when no heading match yields at least one substantive
/// paragraph; TOC entries produce empty bodies and the search continues past
/// them. On success returns `(substantive lines, truncated)`.
#[must_use]
pub fn extract_section(lines: &[String], spec: &SectionSpec) -> Option<(Vec<String>, bool)> {
    let mut start = 0usize;
    while start < lines.len() {
        let rel = lines[start..].iter().position(|l| {
            if l.len() > 90 {
                return false;
            }
            let low = l.to_lowercase();
            spec.headings.iter().any(|h| is_heading_low(&low, h))
        })?;
        let head = start + rel;
        let mut substantive = Vec::new();
        let mut line_count = 0usize;
        let mut end = head + 1;
        let mut truncated = false;
        while end < lines.len() {
            let line = &lines[end];
            if line.len() <= 90 {
                let low = line.to_lowercase();
                if is_section_boundary_low(&low)
                    || ANNUAL_REPORT_SECTIONS
                        .iter()
                        .chain(PROXY_SECTIONS)
                        .any(|s| s.headings.iter().any(|h| is_heading_low(&low, h)))
                {
                    break;
                }
            }
            if line.chars().count() >= 40 {
                substantive.push(line.clone());
            }
            line_count += 1;
            end += 1;
            if line_count >= SECTION_LINE_CAP {
                // Head-first extraction: only truncated when lines remain.
                truncated = end < lines.len();
                break;
            }
        }
        if !substantive.is_empty() {
            return Some((substantive, truncated));
        }
        start = end;
    }
    None
}

/// Paragraph-level `YoY` diff summary between two filings of the same form.
#[derive(Debug, Clone, Serialize)]
pub struct SectionDiff {
    pub item_code: &'static str,
    pub added_paragraphs: usize,
    pub removed_paragraphs: usize,
    /// 1 - |intersection| / |union| over normalized paragraph sets; 0.0 when both empty.
    pub jaccard_churn: f64,
    /// Risk vocabulary found in newly added paragraphs.
    pub risk_keywords: Vec<&'static str>,
    /// First substantive added paragraph, truncated.
    pub excerpt: Option<String>,
    /// Highest-signal thesis-drift added paragraph (modal hardening, covenant/threshold shift, or new risk).
    pub thesis_drift_excerpt: Option<String>,
    /// Count of matched paragraphs exhibiting modal/tense hardening (`may`/`could` -> `has`/`experienced`).
    pub modal_hardening_count: usize,
    /// Section-weighted priority score (demoting pure date roll-forwards & boilerplate).
    pub priority_score: f64,
    /// Word-level redline tokens pairing the closest removed & added paragraphs.
    pub redline_tokens: Vec<RedlineToken>,
}

#[must_use]
pub fn section_priority_weight(item_code: &str) -> f64 {
    match item_code {
        "risk_factors" => 3.0,
        "liquidity" | "debt_covenants" => 2.8,
        "legal_proceedings" => 2.5,
        "critical_accounting" => 2.0,
        "mda" => 1.2,
        _ => 1.0,
    }
}

fn is_boilerplate_or_artifact(p: &str) -> bool {
    let trimmed = p.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.len() <= 70
        && (trimmed.starts_with("page ")
            || trimmed.starts_with("table of contents")
            || trimmed.starts_with("form 10-k")
            || trimmed.starts_with("form 10-q")
            || trimmed == "part i"
            || trimmed == "part ii"
            || trimmed.starts_with("see accompanying notes"))
    {
        return true;
    }
    false
}

/// Replaces calendar years, fiscal-year labels, and quarter labels with placeholders so pure
/// date roll-forwards compare equal and are demoted behind substantive thesis-drift edits.
#[must_use]
pub fn strip_date_rollforwards(p: &str) -> String {
    const MONTHS: &[&str] = &[
        "january",
        "february",
        "march",
        "april",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
        "jan",
        "feb",
        "mar",
        "apr",
        "jun",
        "jul",
        "aug",
        "sep",
        "sept",
        "oct",
        "nov",
        "dec",
    ];
    let cleaned: Vec<String> = p
        .split_whitespace()
        .map(|raw| {
            raw.trim_matches(|c: char| !c.is_ascii_alphanumeric())
                .to_ascii_lowercase()
        })
        .filter(|t| !t.is_empty())
        .collect();
    let is_day_or_year = |tok: &str| -> bool {
        if let Ok(day) = tok.parse::<u8>()
            && (1..=31).contains(&day)
        {
            return true;
        }
        tok.len() == 4
            && tok
                .parse::<u16>()
                .is_ok_and(|yr| (1990..=2099).contains(&yr))
    };
    let tokens: Vec<String> = cleaned
        .iter()
        .enumerate()
        .map(|(idx, clean)| {
            if clean.len() == 4
                && let Ok(yr) = clean.parse::<u16>()
                && (1990..=2099).contains(&yr)
            {
                return "<YEAR>".to_string();
            }
            if clean.starts_with("fy")
                && clean.len() >= 4
                && clean[2..].chars().all(|c| c.is_ascii_digit())
            {
                return "<FY>".to_string();
            }
            if matches!(clean.as_str(), "q1" | "q2" | "q3" | "q4") {
                return "<QTR>".to_string();
            }
            if clean == "may" {
                if cleaned
                    .get(idx + 1)
                    .is_some_and(|next| is_day_or_year(next))
                {
                    return "<MONTH>".to_string();
                }
                return clean.clone();
            }
            if MONTHS.contains(&clean.as_str()) {
                return "<MONTH>".to_string();
            }
            clean.clone()
        })
        .collect();
    tokens.join(" ")
}

fn word_tokens(p: &str) -> Vec<String> {
    p.split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_ascii_alphanumeric())
                .to_ascii_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

fn sorted_unique_tokens(p: &str) -> Vec<String> {
    let mut tokens = word_tokens(p);
    tokens.sort_unstable();
    tokens.dedup();
    tokens
}

fn sorted_token_jaccard(a: &[String], b: &[String]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let (mut i, mut j, mut inter) = (0usize, 0usize, 0usize);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                inter += 1;
                i += 1;
                j += 1;
            }
        }
    }
    let uni = a.len() + b.len() - inter;
    if uni == 0 {
        0.0
    } else {
        (inter as f64) / (uni as f64)
    }
}

/// Detects modal/tense hardening where hypothetical risk language (`may`/`could`/`might`)
/// mutates into realized impact (`has`/`have`/`did`/`experienced`/`adversely affected`).
#[must_use]
pub fn detect_modal_hardening(prev: &str, curr: &str) -> bool {
    const HYPOTHETICAL_WORDS: &[&str] = &["may", "could", "might", "would", "potentially"];
    const REALIZED_WORDS: &[&str] = &[
        "has",
        "have",
        "had",
        "did",
        "experienced",
        "incurred",
        "suffered",
        "breached",
        "violated",
        "defaulted",
    ];
    const REALIZED_PHRASES: &[&str] = &[
        "adversely affected",
        "materially impacted",
        "resulted in",
        "was impacted",
        "were impacted",
        "has been",
        "have been",
        "has experienced",
        "have experienced",
    ];

    let prev_words = word_tokens(prev);
    let curr_words = word_tokens(curr);
    let prev_hyp_count = prev_words
        .iter()
        .filter(|w| HYPOTHETICAL_WORDS.contains(&w.as_str()))
        .count();
    if prev_hyp_count == 0 {
        return false;
    }
    let curr_hyp_count = curr_words
        .iter()
        .filter(|w| HYPOTHETICAL_WORDS.contains(&w.as_str()))
        .count();
    let prev_real_count = prev_words
        .iter()
        .filter(|w| REALIZED_WORDS.contains(&w.as_str()))
        .count();
    let curr_real_count = curr_words
        .iter()
        .filter(|w| REALIZED_WORDS.contains(&w.as_str()))
        .count();

    let prev_low = prev.to_ascii_lowercase();
    let curr_low = curr.to_ascii_lowercase();
    let new_realized_phrase = REALIZED_PHRASES
        .iter()
        .any(|ph| curr_low.contains(ph) && !prev_low.contains(ph));

    (curr_hyp_count < prev_hyp_count && (curr_real_count > 0 || new_realized_phrase))
        || (new_realized_phrase && curr_real_count >= prev_real_count)
}

fn has_maturity_or_deadline_context(p: &str) -> bool {
    const CONTEXT_TERMS: &[&str] = &[
        "matur",
        "due in",
        "due 20",
        "expir",
        "covenant",
        "refinanc",
        "credit facility",
        "term loan",
        "notes due",
    ];
    let low = p.to_ascii_lowercase();
    CONTEXT_TERMS.iter().any(|t| low.contains(t))
}

fn non_date_numeric_tokens(p: &str, include_years: bool) -> Vec<String> {
    p.split_whitespace()
        .filter_map(|raw| {
            let trimmed =
                raw.trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':' | '(' | ')'));
            if !trimmed.chars().any(|c| c.is_ascii_digit()) {
                return None;
            }
            if !include_years
                && trimmed.len() == 4
                && let Ok(yr) = trimmed.parse::<u16>()
                && (1990..=2099).contains(&yr)
            {
                return None;
            }
            Some(trimmed.to_ascii_lowercase())
        })
        .collect()
}

fn has_numeric_threshold_change(prev: &str, curr: &str) -> bool {
    let maturity_ctx =
        has_maturity_or_deadline_context(prev) || has_maturity_or_deadline_context(curr);
    if !maturity_ctx && strip_date_rollforwards(prev) == strip_date_rollforwards(curr) {
        return false;
    }
    non_date_numeric_tokens(prev, maturity_ctx) != non_date_numeric_tokens(curr, maturity_ctx)
}

fn normalize_paragraph(p: &str) -> String {
    let mut out = String::with_capacity(p.len());
    for word in p.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        for ch in word.chars() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        }
    }
    out
}

fn truncate_utf8(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// Diffs one section between the previous and current filing text.
#[must_use]
pub fn diff_section(item_code: &'static str, prev: &[String], curr: &[String]) -> SectionDiff {
    let prev_set: BTreeSet<String> = prev.iter().map(|p| normalize_paragraph(p)).collect();
    let curr_set: BTreeSet<String> = curr.iter().map(|p| normalize_paragraph(p)).collect();
    let added: Vec<&String> = curr_set.difference(&prev_set).collect();
    let removed: Vec<&String> = prev_set.difference(&curr_set).collect();
    let removed_count = removed.len();
    let union = curr_set.union(&prev_set).count();
    let churn = if union == 0 {
        0.0
    } else {
        1.0 - (curr_set.intersection(&prev_set).count() as f64) / (union as f64)
    };
    let risk_keywords: Vec<&'static str> = RISK_KEYWORDS
        .iter()
        .filter(|kw| added.iter().any(|p| p.contains(*kw)))
        .copied()
        .collect();

    const THESIS_DRIFT_TERMS: &[&str] = &[
        "covenant",
        "maturity",
        "liquidity",
        "refinancing",
        "litigation",
    ];

    let section_wt = section_priority_weight(item_code);
    let prev_indexed: Vec<(&str, Vec<String>, String)> = removed
        .iter()
        .map(|p| {
            (
                p.as_str(),
                sorted_unique_tokens(p),
                strip_date_rollforwards(p),
            )
        })
        .collect();

    let mut modal_hardening_count = 0usize;
    let mut best_candidate: Option<(f64, &str, Option<&str>)> = None;

    for a in &added {
        if is_boilerplate_or_artifact(a) {
            let score = 0.05;
            if best_candidate.is_none_or(|(best_s, _, _)| score > best_s) {
                best_candidate = Some((score, a.as_str(), None));
            }
            continue;
        }
        let a_tokens = sorted_unique_tokens(a);
        let a_stripped = strip_date_rollforwards(a);
        let matched = prev_indexed
            .iter()
            .map(|(r, r_tokens, r_stripped)| {
                (sorted_token_jaccard(&a_tokens, r_tokens), *r, r_stripped)
            })
            .max_by(|(sa, _, _), (sb, _, _)| sa.total_cmp(sb));

        let maturity_ctx =
            item_code == "debt_covenants" || has_maturity_or_deadline_context(a.as_str());
        let (overlap, matched_prev, pure_date_rollforward) = match matched {
            Some((ov, r, r_stripped)) if ov >= 0.25 => (
                ov,
                Some(r),
                !maturity_ctx && !has_maturity_or_deadline_context(r) && r_stripped == &a_stripped,
            ),
            _ => (0.0, None, false),
        };

        let score = if pure_date_rollforward {
            0.05
        } else {
            let modal_hardened =
                matched_prev.is_some_and(|r| detect_modal_hardening(r, a.as_str()));
            if modal_hardened {
                modal_hardening_count += 1;
            }
            let numeric_changed =
                matched_prev.is_some_and(|r| has_numeric_threshold_change(r, a.as_str()));
            let kw_hits = RISK_KEYWORDS.iter().filter(|kw| a.contains(**kw)).count()
                + THESIS_DRIFT_TERMS
                    .iter()
                    .filter(|kw| a.contains(**kw))
                    .count();
            let is_new_risk = overlap < 0.25 && a.len() >= 40;
            let raw_signal = 1.0
                + if modal_hardened { 50.0 } else { 0.0 }
                + (kw_hits as f64) * 30.0
                + if numeric_changed { 25.0 } else { 0.0 }
                + if is_new_risk { 20.0 } else { 0.0 };
            section_wt * raw_signal
        };

        if best_candidate.is_none_or(|(best_s, _, _)| score > best_s) {
            best_candidate = Some((score, a.as_str(), matched_prev));
        }
    }

    let thesis_drift_excerpt = best_candidate.and_then(|(score, a, _)| {
        if score <= 0.5 {
            return None;
        }
        let snippet = clean_snippet(a, 240);
        (!snippet.is_empty()).then(|| truncate_utf8(&snippet, 240))
    });
    let excerpt = thesis_drift_excerpt.clone().or_else(|| {
        added.iter().find_map(|p| {
            let snippet = clean_snippet(p, 240);
            (!snippet.is_empty()).then(|| truncate_utf8(&snippet, 240))
        })
    });
    let redline_tokens = match best_candidate {
        Some((score, a, Some(r))) if score > 0.5 => {
            let ca = clean_snippet(a, 320);
            let cr = clean_snippet(r, 320);
            if !ca.is_empty() && !cr.is_empty() {
                compute_redline_tokens(&cr, &ca)
            } else {
                pick_best_redline(&removed, &added)
            }
        }
        _ => pick_best_redline(&removed, &added),
    };
    let top_score = best_candidate.map_or(0.0, |(s, _, _)| s);
    let priority_score = if added.is_empty() && removed_count == 0 {
        0.0
    } else {
        let raw =
            top_score + (modal_hardening_count as f64) * 10.0 + (risk_keywords.len() as f64) * 5.0;
        (raw * 100.0).round() / 100.0
    };

    SectionDiff {
        item_code,
        added_paragraphs: added.len(),
        removed_paragraphs: removed_count,
        jaccard_churn: (churn * 1000.0).round() / 1000.0,
        risk_keywords,
        excerpt,
        thesis_drift_excerpt,
        modal_hardening_count,
        priority_score,
        redline_tokens,
    }
}

fn pick_best_redline(removed: &[&String], added: &[&String]) -> Vec<RedlineToken> {
    let clean_r: Vec<String> = removed
        .iter()
        .map(|p| clean_snippet(p, 320))
        .filter(|s| !s.is_empty())
        .collect();
    let clean_a: Vec<String> = added
        .iter()
        .map(|p| clean_snippet(p, 320))
        .filter(|s| !s.is_empty())
        .collect();
    match (clean_r.first(), clean_a.first()) {
        (None, None) => Vec::new(),
        (None, Some(a)) => compute_redline_tokens("", a),
        (Some(r), None) => compute_redline_tokens(r, ""),
        (Some(_), Some(_)) => {
            let mut best: Option<(usize, &str, &str)> = None;
            for r in clean_r.iter().take(8) {
                let r_words: BTreeSet<&str> = r.split_whitespace().collect();
                for a in clean_a.iter().take(8) {
                    let overlap = a.split_whitespace().filter(|w| r_words.contains(w)).count();
                    if best.is_none_or(|(score, _, _)| overlap > score) {
                        best = Some((overlap, r.as_str(), a.as_str()));
                    }
                }
            }
            match best {
                Some((_, r, a)) => compute_redline_tokens(r, a),
                None => Vec::new(),
            }
        }
    }
}

/// One fetched filing's clean text, ready for section diffing.
#[derive(Debug, Clone)]
pub struct FilingText {
    pub accession_no: String,
    pub filing_date: String,
    /// Clean text lines from `html_to_clean_lines`.
    pub lines: Vec<String>,
}

/// Builds `edgar_filing_text_diffs` rows for one form pair (e.g. this year's 10-K vs
/// last year's 10-K). Returns an empty vec when no prior filing is available or no
/// section could be extracted.
#[must_use]
pub fn compute_filing_text_diffs(
    symbol: &str,
    form: &str,
    specs: &[SectionSpec],
    current: &FilingText,
    previous: Option<&FilingText>,
) -> Vec<FilingTextDiffRecord> {
    let Some(previous) = previous else {
        return Vec::new();
    };
    let period_key: String = if form == "10-Q" {
        current.filing_date.clone()
    } else {
        current.filing_date.get(..4).map_or_else(
            || format!("FY{}", current.filing_date),
            |y| format!("FY{y}"),
        )
    };
    let now = chrono::Utc::now().timestamp();
    let mut rows = Vec::new();
    for spec in specs {
        let Some((curr_body, curr_truncated)) = extract_section(&current.lines, spec) else {
            continue;
        };
        // zero-fill: an absent prior section diffs as all-new lines
        let prev_extracted = extract_section(&previous.lines, spec);
        let prior_missing = prev_extracted.is_none();
        let (prev_body, prev_truncated) = prev_extracted.unwrap_or((Vec::new(), false));
        let diff = diff_section(spec.item_code, &prev_body, &curr_body);
        let truncated_head = curr_truncated || prev_truncated;
        let provenance = serde_json::json!({
            "accession_no": current.accession_no,
            "prev_accession_no": previous.accession_no,
            "form": form,
            "filed_date": current.filing_date,
            "prev_filed_date": previous.filing_date,
            "lines_examined_curr": curr_body.len(),
            "lines_examined_prev": prev_body.len(),
            "truncated_head": truncated_head,
            "prior_missing": prior_missing,
            "modal_hardening_count": diff.modal_hardening_count,
            "priority_score": diff.priority_score,
            "redline_tokens": diff.redline_tokens,
        })
        .to_string();
        rows.push(FilingTextDiffRecord {
            symbol: symbol.to_uppercase(),
            form: form.to_string(),
            period_key: period_key.clone(),
            item_code: spec.item_code.to_string(),
            accession_no: current.accession_no.clone(),
            prev_accession: Some(previous.accession_no.clone()),
            filing_date: current.filing_date.clone(),
            added_paragraphs: diff.added_paragraphs as i64,
            removed_paragraphs: diff.removed_paragraphs as i64,
            jaccard_churn: (!prior_missing).then_some(diff.jaccard_churn),
            risk_keywords: (!prior_missing && !diff.risk_keywords.is_empty())
                .then(|| diff.risk_keywords.join(",")),
            excerpt: diff.excerpt,
            extraction_confidence: if prior_missing {
                "prior_missing".to_string()
            } else if truncated_head {
                "truncated_head".to_string()
            } else {
                "full".to_string()
            },
            provenance_json: provenance,
            modal_hardening_count: diff.modal_hardening_count as i64,
            priority_score: diff.priority_score,
            thesis_drift_excerpt: diff.thesis_drift_excerpt,
            updated_at: now,
        });
    }
    rows.sort_by(|a, b| {
        b.priority_score
            .total_cmp(&a.priority_score)
            .then_with(|| b.modal_hardening_count.cmp(&a.modal_hardening_count))
            .then_with(|| a.item_code.cmp(&b.item_code))
    });
    rows
}

/// 8-K priority-item watcher: priority codes reported by the most recent 8-K that
/// were absent from every older 8-K in the submissions window.
#[must_use]
pub fn new_priority_8k_items(
    current_items: &[String],
    historical_8k_items: &[&[String]],
) -> Vec<String> {
    let current: BTreeSet<&str> = current_items
        .iter()
        .map(|c| c.trim())
        .filter(|c| edgar::is_priority_8k_item(c))
        .collect();
    let mut historical: BTreeSet<&str> = BTreeSet::new();
    for items in historical_8k_items {
        historical.extend(items.iter().map(|c| c.trim()));
    }
    current
        .difference(&historical)
        .map(std::string::ToString::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(v: &[&str]) -> Vec<String> {
        v.iter().map(std::string::ToString::to_string).collect()
    }

    #[test]
    fn extract_section_skips_toc_and_matches_heading_aliases() {
        let ls = lines(&[
            "Table of Contents",
            "Item 1A. Risk Factors ......... 12",
            "Item 1B. Unresolved Staff Comments",
            "PART II",
            "Item 7. Management's Discussion and Analysis of Financial Condition",
            "Overview of the business and results of operations for the fiscal year ended.",
            "Liquidity and Capital Resources",
            "We believe our existing cash and cash equivalents will be sufficient.",
        ]);
        // The TOC hit yields no substantive body and the real section is absent: None.
        assert!(extract_section(&ls, &ANNUAL_REPORT_SECTIONS[0]).is_none());
        let (mda, mda_truncated) = extract_section(&ls, &ANNUAL_REPORT_SECTIONS[2]).expect("mda");
        assert_eq!(mda.len(), 1);
        assert!(!mda_truncated);
        assert!(mda[0].starts_with("Overview of the business"));
        let (liq, _) = extract_section(&ls, &ANNUAL_REPORT_SECTIONS[3]).expect("liquidity");
        assert!(liq[0].starts_with("We believe our existing cash"));
    }

    #[test]
    fn extract_section_finds_real_heading_after_toc_miss() {
        let ls = lines(&[
            "Table of Contents",
            "Item 1A. Risk Factors ......... 12",
            "Item 1B. Unresolved Staff Comments",
            "Item 1A. Risk Factors",
            "Competition in our industry is intense and any failure to compete could hurt us.",
        ]);
        let (risk, _) = extract_section(&ls, &ANNUAL_REPORT_SECTIONS[0]).expect("risk factors");
        assert_eq!(risk.len(), 1);
        assert!(risk[0].starts_with("Competition in our industry"));
    }

    #[test]
    fn extract_section_returns_none_when_heading_absent() {
        let ls = lines(&["Some intro paragraph that is quite long to be substantive here ok."]);
        assert!(extract_section(&ls, &ANNUAL_REPORT_SECTIONS[0]).is_none());
    }

    #[test]
    fn diff_section_counts_added_removed_and_churn() {
        let prev = lines(&[
            "Steady paragraph about operations and normal course of business.",
            "Paragraph that got removed in the newer filing entirely.",
        ]);
        let curr = lines(&[
            "Steady paragraph about operations and normal course of business.",
            "Brand new paragraph mentioning a material weakness in controls.",
            "Another brand new paragraph about the going concern doubt.",
        ]);
        let d = diff_section("mda", &prev, &curr);
        assert_eq!(d.added_paragraphs, 2);
        assert_eq!(d.removed_paragraphs, 1);
        assert_eq!(d.jaccard_churn, 0.75);
        let kws: Vec<&str> = d.risk_keywords.clone();
        assert_eq!(kws, vec!["going concern", "material weakness"]);
        // BTreeSet ordering: the alphabetically-first added paragraph becomes the excerpt.
        assert!(d.excerpt.as_deref().unwrap().contains("going concern"));
    }

    #[test]
    fn diff_section_identical_text_is_zero_churn() {
        let both = lines(&["Identical paragraph across the two filings for sure here."]);
        let d = diff_section("mda", &both, &both);
        assert_eq!(d.added_paragraphs, 0);
        assert_eq!(d.removed_paragraphs, 0);
        assert_eq!(d.jaccard_churn, 0.0);
        assert!(d.excerpt.is_none());
    }

    #[test]
    fn compute_filing_text_diffs_requires_prior_and_builds_rows() {
        let prev = FilingText {
            accession_no: "0001".into(),
            filing_date: "2024-02-15".into(),
            lines: lines(&[
                "Item 1A. Risk Factors",
                "Old risk paragraph about supply chain constraints and tariffs.",
            ]),
        };
        let curr = FilingText {
            accession_no: "0002".into(),
            filing_date: "2025-02-15".into(),
            lines: lines(&[
                "Item 1A. Risk Factors",
                "New risk paragraph discussing a cybersecurity incident last quarter.",
            ]),
        };
        let no_prior =
            compute_filing_text_diffs("ACME", "10-K", ANNUAL_REPORT_SECTIONS, &curr, None);
        assert!(no_prior.is_empty());

        let rows =
            compute_filing_text_diffs("acme", "10-K", ANNUAL_REPORT_SECTIONS, &curr, Some(&prev));
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(r.symbol, "ACME");
        assert_eq!(r.form, "10-K");
        assert_eq!(r.period_key, "FY2025");
        assert_eq!(r.item_code, "risk_factors");
        assert_eq!(r.added_paragraphs, 1);
        assert_eq!(r.removed_paragraphs, 1);
        assert_eq!(r.jaccard_churn, Some(1.0));
        assert_eq!(r.risk_keywords.as_deref(), Some("cybersecurity incident"));
        assert_eq!(r.prev_accession.as_deref(), Some("0001"));
        assert_eq!(r.extraction_confidence, "full");
        assert!(r.provenance_json.contains("0002"));
    }

    #[test]
    fn new_priority_8k_items_flags_only_new_codes() {
        let current = vec!["2.02".to_string(), "1.05".to_string(), "9.01".to_string()];
        let older = vec!["2.02".to_string(), "9.01".to_string()];
        let older2: Vec<String> = Vec::new();
        let new = new_priority_8k_items(&current, &[&older, &older2]);
        assert_eq!(new, vec!["1.05"]);
        // Non-priority codes never flag, even when unseen.
        let new2 = new_priority_8k_items(&["7.01".to_string()], &[&older]);
        assert_eq!(new2, [] as [std::string::String; 0]);
    }

    #[test]
    fn is_heading_rejects_body_prose_and_long_lines() {
        assert!(is_heading("Item 1A. Risk Factors", "item 1a."));
        assert!(is_heading("RISK FACTORS", "risk factors"));
        // Body prose starting with the phrase but far too long is not a heading.
        assert!(!is_heading(
            "Risk factors include many conditions beyond our control that could hurt results",
            "risk factors"
        ));
    }

    #[test]
    fn long_section_diffs_read_past_400_lines() {
        // 3,000 substantive paragraphs with the only change deep in the filing:
        // the old 400-line cap compared just the first 400 lines and missed it
        // while still claiming "full" extraction.
        let heading = "Item 1A. Risk Factors".to_string();
        let mut prev_lines = vec![heading.clone()];
        let mut curr_lines = vec![heading];
        for i in 0..3_000 {
            let p = format!(
                "Risk factor number {i} involves regulatory proceedings and supply chains."
            );
            prev_lines.push(p.clone());
            curr_lines.push(p);
        }
        // A new risk paragraph at depth ~2,500, far past the old cap.
        curr_lines.insert(
            2_500,
            "A completely new risk of material weakness and restatement of prior filings emerged."
                .to_string(),
        );
        let prev = FilingText {
            accession_no: "prev".into(),
            filing_date: "2025-02-01".into(),
            lines: prev_lines,
        };
        let curr = FilingText {
            accession_no: "curr".into(),
            filing_date: "2026-02-01".into(),
            lines: curr_lines,
        };
        let rows = compute_filing_text_diffs(
            "TST",
            "10-K",
            &ANNUAL_REPORT_SECTIONS[..1],
            &curr,
            Some(&prev),
        );
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert!(
            row.added_paragraphs >= 1,
            "deep-section paragraph missed: {row:?}"
        );
        assert!(
            row.risk_keywords
                .as_deref()
                .is_some_and(|k| k.contains("restatement")),
            "risk keywords missed: {row:?}"
        );
        assert_eq!(row.extraction_confidence, "full");
    }

    #[test]
    fn sections_longer_than_the_cap_are_labeled_truncated_head() {
        // 4,100 paragraphs exceed the 4,000-line cap: the confidence label
        // must say the extraction was truncated, not "full".
        let mut lines = vec!["Item 1A. Risk Factors".to_string()];
        for i in 0..4_100 {
            lines.push(format!(
                "Risk factor number {i} involves regulatory proceedings and supply chains."
            ));
        }
        let prev = FilingText {
            accession_no: "prev".into(),
            filing_date: "2025-02-01".into(),
            lines: lines.clone(),
        };
        let curr = FilingText {
            accession_no: "curr".into(),
            filing_date: "2026-02-01".into(),
            lines,
        };
        let rows = compute_filing_text_diffs(
            "TST",
            "10-K",
            &ANNUAL_REPORT_SECTIONS[..1],
            &curr,
            Some(&prev),
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].extraction_confidence, "truncated_head");
    }
}
