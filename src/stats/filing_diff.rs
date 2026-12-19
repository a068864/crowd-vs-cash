//! SEC filing text forensics: section extraction from 10-K/10-Q/DEF 14A primary documents,
//! `YoY` paragraph-level diffs, risk-keyword scanning, and 8-K priority-item watching.
//!
//! All functions are pure: callers (sources/edgar) fetch and decode HTML into clean lines
//! via `html_to_clean_lines`, then feed them here. Rows are persisted into
//! `edgar_filing_text_diffs` by the sync service.

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::db::repo::FilingTextDiffRecord;
use crate::sources::edgar;
use crate::sources::{clean_prose_excerpt, clean_prose_excerpt_checked, decode_html_entities};
use crate::stats::math;

/// Current filing-text diff extractor version persisted in `provenance_json`.
pub const FILING_DIFF_EXTRACTOR_VERSION: u32 = 3;

/// One fetched filing's clean text, ready for section diffing.
#[derive(Debug, Clone)]
pub struct FilingText {
    pub accession_no: String,
    pub filing_date: String,
    pub report_date: Option<String>,
    /// Clean text lines from `html_to_prose_lines`.
    pub lines: Vec<String>,
}

/// Builds `edgar_filing_text_diffs` rows for one form pair (e.g. this year's 10-K vs
/// last year's 10-K, or sequential 10-Qs). Returns an empty vec when no prior filing is
/// available or no section could be extracted.
#[must_use]
pub fn compute_filing_text_diffs(
    symbol: &str,
    form: &str,
    specs: &[SectionSpec],
    current: &FilingText,
    previous: Option<&FilingText>,
) -> Vec<FilingTextDiffRecord> {
    compute_filing_text_diffs_with_annual_baseline(symbol, form, specs, current, previous, None)
}

/// Builds `edgar_filing_text_diffs` rows for one form pair with an optional pre-existing
/// annual Form 10-K baseline used to prevent synthetic stub-to-full restatement churn on
/// Form 10-Q Part II Item 1A Risk Factors.
fn filing_period_key(form: &str, current: &FilingText) -> String {
    if form == "10-Q" {
        return current.filing_date.clone();
    }
    let fy_year = current
        .report_date
        .as_deref()
        .and_then(|d| d.get(..4))
        .filter(|y| y.chars().all(|c| c.is_ascii_digit()))
        .or_else(|| {
            current
                .filing_date
                .get(..4)
                .filter(|y| y.chars().all(|c| c.is_ascii_digit()))
        });
    fy_year.map_or_else(
        || format!("FY{}", current.filing_date),
        |y| format!("FY{y}"),
    )
}

#[must_use]
pub fn compute_filing_text_diffs_with_annual_baseline(
    symbol: &str,
    form: &str,
    specs: &[SectionSpec],
    current: &FilingText,
    previous: Option<&FilingText>,
    prior_annual: Option<&FilingText>,
) -> Vec<FilingTextDiffRecord> {
    let Some(previous) = previous else {
        return Vec::new();
    };
    let valid_prior_annual =
        prior_annual.filter(|ann| ann.filing_date.as_str() < current.filing_date.as_str());
    let annual_rf_extracted = if form == "10-Q" {
        valid_prior_annual.and_then(|ann| {
            extract_section(&ann.lines, &ANNUAL_REPORT_SECTIONS[0])
                .map(|(body, trunc)| (ann, body, trunc))
        })
    } else {
        None
    };

    let period_key = filing_period_key(form, current);
    let diff_baseline = format_diff_baseline(
        form,
        current.report_date.as_deref(),
        &current.filing_date,
        previous.report_date.as_deref(),
        &previous.filing_date,
    );
    let now = chrono::Utc::now().timestamp();
    let mut rows = Vec::new();
    for spec in specs {
        let Some((curr_body, curr_truncated)) = extract_section(&current.lines, spec) else {
            continue;
        };
        let section_ctx = FilingSectionContext::from_form_and_item(form, spec.item_code);
        // zero-fill: an absent prior section diffs as all-new lines
        let prev_extracted = extract_section(&previous.lines, spec);
        let mut prior_missing = prev_extracted.is_none();
        let (prev_body_raw, mut prev_truncated) = prev_extracted.unwrap_or((Vec::new(), false));
        let mut baseline_mode: Option<RiskFactorsBaselineMode> = None;
        let mut annual_baseline_accession: Option<&str> = None;

        let (eff_prev, eff_curr) = if form == "10-Q" && spec.item_code == "risk_factors" {
            let annual_body_slice = annual_rf_extracted.as_ref().map(|(_, b, _)| b.as_slice());
            let curr_kind = classify_risk_factors_body(&curr_body, annual_body_slice);
            let prev_kind = classify_risk_factors_body(&prev_body_raw, annual_body_slice);
            match curr_kind {
                RiskFactorsBodyKind::PureStub => {
                    baseline_mode = Some(RiskFactorsBaselineMode::CurrentStubNoChange);
                    prior_missing = false;
                    (Vec::new(), Vec::new())
                }
                RiskFactorsBodyKind::IncrementalUpdate | RiskFactorsBodyKind::FullSection => {
                    let is_incremental = curr_kind == RiskFactorsBodyKind::IncrementalUpdate;
                    let curr_clean = non_stub_paragraphs(&curr_body);
                    let prev_clean = non_stub_paragraphs(&prev_body_raw);
                    let needs_supplement = is_incremental
                        || matches!(
                            prev_kind,
                            RiskFactorsBodyKind::Missing
                                | RiskFactorsBodyKind::PureStub
                                | RiskFactorsBodyKind::IncrementalUpdate
                        )
                        || annual_rf_extracted.as_ref().is_some_and(|(ann, _, _)| {
                            ann.filing_date.as_str() > previous.filing_date.as_str()
                        });
                    if needs_supplement
                        && let Some((ann, ann_body, ann_trunc)) = &annual_rf_extracted
                    {
                        baseline_mode = Some(if is_incremental {
                            RiskFactorsBaselineMode::IncrementalAgainst10k
                        } else {
                            RiskFactorsBaselineMode::Prior10qSupplementedWith10k
                        });
                        annual_baseline_accession = Some(ann.accession_no.as_str());
                        prior_missing = false;
                        prev_truncated |= *ann_trunc;
                        let mut base = ann_body.clone();
                        // Include prior 10-Q incremental paragraphs only when the prior 10-Q
                        // post-dates the annual 10-K (same fiscal year).
                        if ann.filing_date.as_str() <= previous.filing_date.as_str() {
                            base.extend(prev_clean);
                        }
                        let curr_eff = if is_incremental {
                            build_incremental_curr_with_annual(ann_body, &curr_clean)
                        } else {
                            curr_clean
                        };
                        (base, curr_eff)
                    } else if needs_supplement
                        && matches!(
                            prev_kind,
                            RiskFactorsBodyKind::Missing | RiskFactorsBodyKind::PureStub
                        )
                    {
                        baseline_mode = Some(RiskFactorsBaselineMode::PriorStubNoAnnualFallback);
                        prior_missing = true;
                        (prev_clean, curr_clean)
                    } else {
                        baseline_mode = Some(RiskFactorsBaselineMode::Prior10qDirect);
                        (prev_clean, curr_clean)
                    }
                }
                RiskFactorsBodyKind::Missing => {
                    baseline_mode = Some(RiskFactorsBaselineMode::CurrentStubNoChange);
                    prior_missing = false;
                    (Vec::new(), Vec::new())
                }
            }
        } else {
            (prev_body_raw, curr_body)
        };

        let diff = diff_section_in_context(spec.item_code, section_ctx, &eff_prev, &eff_curr);
        let truncated_head = curr_truncated || prev_truncated;
        let is_material = diff.added_paragraphs > 0
            || diff.removed_paragraphs > 0
            || (!prior_missing && !diff.risk_keywords.is_empty())
            || diff.modal_hardening_count > 0
            || truncated_head;
        let provenance = serde_json::json!({
            "extractor_version": FILING_DIFF_EXTRACTOR_VERSION,
            "accession_no": current.accession_no,
            "prev_accession_no": previous.accession_no,
            "annual_baseline_accession_no": annual_baseline_accession,
            "risk_factors_baseline_mode": baseline_mode.map(RiskFactorsBaselineMode::as_str),
            "form": form,
            "filed_date": current.filing_date,
            "prev_filed_date": previous.filing_date,
            "report_date": current.report_date,
            "prev_report_date": previous.report_date,
            "diff_baseline": diff_baseline,
            "lines_examined_curr": eff_curr.len(),
            "lines_examined_prev": eff_prev.len(),
            "raw_added_paragraphs": diff.raw_added_paragraphs,
            "raw_removed_paragraphs": diff.raw_removed_paragraphs,
            "suppressed_noise_paragraphs": diff.suppressed_paragraphs,
            "is_material": is_material,
            "truncated_head": truncated_head,
            "prior_missing": prior_missing,
            "modal_hardening_count": diff.modal_hardening_count,
            "priority_score": diff.priority_score,
            "redline_tokens": diff.redline_tokens,
            "redline_truncated": diff.redline_truncated,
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
        .map(|c| edgar::normalize_8k_item_code(c))
        .filter(|c| edgar::is_priority_8k_item(c))
        .collect();
    let mut historical: BTreeSet<&str> = BTreeSet::new();
    for items in historical_8k_items {
        historical.extend(items.iter().map(|c| edgar::normalize_8k_item_code(c)));
    }
    current
        .difference(&historical)
        .map(std::string::ToString::to_string)
        .collect()
}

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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RedlineComputation {
    pub tokens: Vec<RedlineToken>,
    pub truncated: bool,
}

/// Computes merged word-level LCS redline tokens between `removed` and `added` text.
#[must_use]
pub(super) fn compute_redline_tokens(removed: &str, added: &str) -> RedlineComputation {
    const MAX_WORDS: usize = 80;
    let mut a: Vec<&str> = removed.split_whitespace().take(MAX_WORDS + 1).collect();
    let a_truncated = a.len() > MAX_WORDS;
    a.truncate(MAX_WORDS);
    let mut b: Vec<&str> = added.split_whitespace().take(MAX_WORDS + 1).collect();
    let b_truncated = b.len() > MAX_WORDS;
    b.truncate(MAX_WORDS);
    let truncated = a_truncated || b_truncated;
    if a.is_empty() && b.is_empty() {
        return RedlineComputation {
            tokens: Vec::new(),
            truncated,
        };
    }
    if a.is_empty() {
        return RedlineComputation {
            tokens: vec![RedlineToken {
                kind: RedlineKind::Added,
                text: b.join(" "),
            }],
            truncated,
        };
    }
    if b.is_empty() {
        return RedlineComputation {
            tokens: vec![RedlineToken {
                kind: RedlineKind::Removed,
                text: a.join(" "),
            }],
            truncated,
        };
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
    RedlineComputation {
        tokens: merged,
        truncated,
    }
}

#[must_use]
pub fn parse_redline_from_provenance_value(val: &serde_json::Value) -> RedlineComputation {
    let tokens = match val.get("redline_tokens") {
        Some(arr) => match serde_json::from_value(arr.clone()) {
            Ok(parsed) => parsed,
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "failed to deserialize redline_tokens from provenance_json"
                );
                Vec::new()
            }
        },
        None => Vec::new(),
    };
    let truncated = val
        .get("redline_truncated")
        .and_then(serde_json::Value::as_bool)
        == Some(true);
    RedlineComputation { tokens, truncated }
}

#[must_use]
pub fn parse_redline_from_provenance(provenance_json: &str) -> RedlineComputation {
    match serde_json::from_str::<serde_json::Value>(provenance_json) {
        Ok(val) => parse_redline_from_provenance_value(&val),
        Err(err) => {
            if !provenance_json.trim().is_empty() {
                tracing::warn!(
                    error = %err,
                    "failed to parse filing diff provenance_json"
                );
            }
            RedlineComputation::default()
        }
    }
}

#[must_use]
pub fn parse_redline_tokens_from_provenance(provenance_json: &str) -> Vec<RedlineToken> {
    parse_redline_from_provenance(provenance_json).tokens
}

pub(super) fn pick_best_redline(removed: &[&String], added: &[&String]) -> RedlineComputation {
    let clean_r: Vec<(String, bool)> = removed
        .iter()
        .map(|p| clean_prose_excerpt_checked(p, 320))
        .filter(|(s, _)| !s.is_empty())
        .collect();
    let clean_a: Vec<(String, bool)> = added
        .iter()
        .map(|p| clean_prose_excerpt_checked(p, 320))
        .filter(|(s, _)| !s.is_empty())
        .collect();
    match (clean_r.first(), clean_a.first()) {
        (None, None) => RedlineComputation::default(),
        (None, Some((a, a_trunc))) => {
            let mut res = compute_redline_tokens("", a);
            res.truncated |= *a_trunc;
            res
        }
        (Some((r, r_trunc)), None) => {
            let mut res = compute_redline_tokens(r, "");
            res.truncated |= *r_trunc;
            res
        }
        (Some(_), Some(_)) => {
            let mut best: Option<(usize, &str, bool, &str, bool)> = None;
            for (r, r_trunc) in clean_r.iter().take(8) {
                let r_words: BTreeSet<&str> = r.split_whitespace().collect();
                for (a, a_trunc) in clean_a.iter().take(8) {
                    let overlap = a.split_whitespace().filter(|w| r_words.contains(w)).count();
                    if best.is_none_or(|(score, ..)| overlap > score) {
                        best = Some((overlap, r.as_str(), *r_trunc, a.as_str(), *a_trunc));
                    }
                }
            }
            match best {
                Some((_, r, r_trunc, a, a_trunc)) => {
                    let mut res = compute_redline_tokens(r, a);
                    res.truncated |= r_trunc || a_trunc;
                    res
                }
                None => RedlineComputation::default(),
            }
        }
    }
}

/// Typed filing section context used to calibrate risk-keyword guards across
/// 10-K/10-Q narrative sections, DEF 14A proxy disclosures, and Form 8-K reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilingSectionContext {
    RiskFactors,
    Mda,
    LegalProceedings,
    DebtCovenants,
    Proxy,
    CurrentReport8k,
    General,
}

impl FilingSectionContext {
    /// Derives section context from SEC form type and canonical `item_code`.
    #[must_use]
    pub fn from_form_and_item(form: &str, item_code: &str) -> Self {
        let form_up = form.trim().to_ascii_uppercase();
        if form_up == "DEF 14A" || form_up.starts_with("DEF 14A") {
            return Self::Proxy;
        }
        if form_up == "8-K" || form_up.starts_with("8-K/") {
            return Self::CurrentReport8k;
        }
        Self::from_item_code(item_code)
    }

    /// Derives section context from canonical `item_code` alone.
    #[must_use]
    pub fn from_item_code(item_code: &str) -> Self {
        match item_code.trim() {
            "risk_factors" => Self::RiskFactors,
            "mda" | "liquidity" | "critical_accounting" => Self::Mda,
            "legal_proceedings" => Self::LegalProceedings,
            "debt_covenants" => Self::DebtCovenants,
            "executive_comp" | "say_on_pay" | "golden_parachutes" | "clawback"
            | "related_party" => Self::Proxy,
            _ => Self::General,
        }
    }
}

/// Deterministic sentence/clause-level context classification for a matched risk keyword.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeywordSentenceContext {
    /// Explicit absence, negation, covenant compliance, or completed remediation.
    NegatedOrRemediated,
    /// Distress attributed to a third-party counterparty (customer, supplier, vendor, tenant, etc.).
    CounterpartyAttributed,
    /// Hypothetical, conditional, prospective, or routine policy boilerplate.
    HypotheticalModal,
    /// Non-modal, non-negated realized disclosure attributable to the registrant.
    RealizedIssuerDistress,
}

/// Red-flag vocabulary scanned in newly added paragraphs (case-insensitive).
pub(super) const RISK_KEYWORDS: &[&str] = &[
    "going concern",
    "material weakness",
    "substantial doubt",
    "restatement",
    "non-reliance",
    "auditor resignation",
    "auditor dismissal",
    "impairment",
    "cybersecurity incident",
    "data breach",
    "ransomware",
    "bankruptcy",
    "chapter 11",
    "receivership",
    "delisting",
    "insolvency",
    "covenant violation",
    "covenant breach",
    "covenant default",
    "covenant waiver",
    "credit facility default",
    "liquidity crisis",
    "liquidity shortfall",
    "default",
    "sec investigation",
    "doj investigation",
    "wells notice",
    "subpoena",
];

/// `(canonical_tag, surface_forms)` for Tier-1 concrete distress/accounting/enforcement disclosures.
const TIER1_CONCRETE_PATTERNS: &[(&str, &[&str])] = &[
    ("going concern", &["going concern"]),
    (
        "material weakness",
        &["material weakness", "material weaknesses"],
    ),
    ("substantial doubt", &["substantial doubt"]),
    ("restatement", &["restatement", "restatements"]),
    ("non-reliance", &["non-reliance"]),
    ("auditor resignation", &["auditor resignation"]),
    ("auditor dismissal", &["auditor dismissal"]),
    (
        "covenant violation",
        &["covenant violation", "covenant violations"],
    ),
    ("covenant breach", &["covenant breach", "covenant breaches"]),
    (
        "covenant default",
        &["covenant default", "covenant defaults"],
    ),
    ("covenant waiver", &["covenant waiver", "covenant waivers"]),
    ("credit facility default", &["credit facility default"]),
    ("liquidity crisis", &["liquidity crisis"]),
    ("liquidity shortfall", &["liquidity shortfall"]),
    ("bankruptcy", &["bankruptcy"]),
    ("chapter 11", &["chapter 11"]),
    ("receivership", &["receivership"]),
    ("delisting", &["delisting"]),
    ("insolvency", &["insolvency"]),
    ("sec investigation", &["sec investigation"]),
    ("doj investigation", &["doj investigation"]),
    ("wells notice", &["wells notice", "wells notices"]),
    ("subpoena", &["subpoena", "subpoenas"]),
];

const TIER2_RISK_NOUNS: &[&str] = &[
    "impairment",
    "cybersecurity incident",
    "data breach",
    "ransomware",
    "default",
];

pub(super) fn find_ascii_word_spans(haystack: &str, phrase: &str) -> Vec<(usize, usize)> {
    math::find_word_spans(haystack, phrase)
}

pub(super) fn count_ascii_word_occurrences(haystack: &str, phrase: &str) -> usize {
    find_ascii_word_spans(haystack, phrase).len()
}

pub(super) fn contains_ascii_word(haystack: &str, word: &str) -> bool {
    math::contains_word(haystack, word)
}

fn split_sentence_clauses(low_sentence: &str) -> Vec<&str> {
    const DELIMITERS: &[&str] = &[
        ", which ",
        ", and ",
        ", but ",
        ", however,",
        ", however ",
        ", although ",
        ", though ",
        ", while ",
        ", whereas ",
        " — ",
        " -- ",
    ];
    let mut clauses = Vec::new();
    let mut start = 0usize;
    let bytes_len = low_sentence.len();
    while start < bytes_len {
        let rest = &low_sentence[start..];
        let next_cut = DELIMITERS
            .iter()
            .filter_map(|delim| rest.find(delim).map(|pos| (pos, delim.len())))
            .min_by_key(|(pos, _)| *pos);
        if let Some((rel, dlen)) = next_cut {
            let clause = rest[..rel].trim();
            if !clause.is_empty() {
                clauses.push(clause);
            }
            // Keep conjunction/relative word at the start of the next clause when useful
            // (e.g. "although ...", "however ...", "which ...") by stepping past leading comma/space.
            let step = if rest[rel..].starts_with(',') {
                rel + 1
            } else {
                rel + dlen
            };
            start += step;
            while start < bytes_len
                && low_sentence
                    .as_bytes()
                    .get(start)
                    .is_some_and(u8::is_ascii_whitespace)
            {
                start += 1;
            }
        } else {
            let tail = rest.trim();
            if !tail.is_empty() {
                clauses.push(tail);
            }
            break;
        }
    }
    clauses
}

fn sentence_has_leading_conditional(low_sentence: &str) -> bool {
    let trimmed = low_sentence.trim_start();
    const LEADING_CUES: &[&str] = &[
        "if ",
        "in the event ",
        "unless ",
        "were we to ",
        "should we ",
        "should our ",
        "should any ",
        "should a ",
        "should an ",
        "should the ",
        "whether ",
    ];
    LEADING_CUES.iter().any(|cue| trimmed.starts_with(cue))
}

fn clause_has_non_reliance_assertion(low_clause: &str) -> bool {
    low_clause.contains("should no longer be relied upon")
        || low_clause.contains("should not be relied upon")
        || low_clause.contains("no longer be relied upon")
}

fn clause_has_explicit_realized_event(low_clause: &str) -> bool {
    if clause_has_non_reliance_assertion(low_clause) {
        return true;
    }
    const REALIZED_CUES: &[&str] = &[
        "we identified",
        "management identified",
        "has identified",
        "have identified",
        "we discovered",
        "we determined",
        "audit committee concluded",
        "audit committee determined",
        "board concluded",
        "board determined",
        "we experienced",
        "company experienced",
        "has experienced",
        "have experienced",
        "we suffered",
        "has suffered",
        "have suffered",
        "we received",
        "company received",
        "has received",
        "have received",
        "was served with",
        "were served with",
        "we recorded",
        "we recognized",
        "has recorded",
        "have recorded",
        "we incurred",
        "has incurred",
        "have incurred",
        "we filed for",
        "company filed for",
        "filed a voluntary petition",
        "filed for bankruptcy",
        "filed for chapter 11",
        "raises substantial doubt",
        "raise substantial doubt",
        "raised substantial doubt",
        "raising substantial doubt",
        "created substantial doubt",
        "creates substantial doubt",
        "there is substantial doubt",
        "have adversely affected",
        "has adversely affected",
        "caused a covenant",
        "resulted in a covenant",
        "entered into a covenant waiver",
        "obtained a covenant waiver",
        "entered into a forbearance",
        "we restated",
        "company restated",
        "restated its financial statements",
        "restated our financial statements",
    ];
    REALIZED_CUES.iter().any(|cue| low_clause.contains(cue))
}

fn slice_before_chars(s: &str, byte_end: usize, max_chars: usize) -> &str {
    let start = s[..byte_end]
        .char_indices()
        .rev()
        .nth(max_chars)
        .map_or(0, |(idx, _)| idx);
    &s[start..byte_end]
}

fn slice_after_chars(s: &str, byte_start: usize, max_chars: usize) -> &str {
    let end = s[byte_start..]
        .char_indices()
        .nth(max_chars)
        .map_or(s.len(), |(idx, _)| byte_start + idx);
    &s[byte_start..end]
}

fn is_negated_or_remediated_match(
    low_clause: &str,
    kw_start: usize,
    kw_end: usize,
    canonical_kw: &str,
) -> bool {
    if clause_has_non_reliance_assertion(low_clause)
        && matches!(canonical_kw, "restatement" | "non-reliance")
    {
        return false;
    }

    // 1. Completed remediation / alleviation / resolution (excluding incomplete/future remediation).
    const INCOMPLETE_REMEDIATION: &[&str] = &[
        "not been remediated",
        "not yet remediated",
        "not be remediated",
        "not be considered remediated",
        "cannot be considered remediated",
        "until remediated",
        "remediation plan",
        "remediation efforts",
        "working to remediate",
        "steps to remediate",
        "in the process of remediating",
    ];
    const COMPLETED_REMEDIATION: &[&str] = &[
        "has been remediated",
        "have been remediated",
        "was remediated",
        "were remediated",
        "fully remediated",
        "successfully remediated",
        "remediated the material weakness",
        "remediated all material weaknesses",
        "remediated our material weakness",
        "remediated our material weaknesses",
        "remediated the previously identified",
        "completed remediation",
        "completed our remediation",
        "remediation was completed",
        "remediation is complete",
        "resolved the material weakness",
        "alleviated substantial doubt",
        "alleviates substantial doubt",
        "substantial doubt has been alleviated",
        "emerged from bankruptcy",
        "emerged from chapter 11",
        "closed the investigation",
        "closed its investigation",
        "terminated the investigation",
        "withdrew the subpoena",
        "quashed the subpoena",
    ];
    if !INCOMPLETE_REMEDIATION
        .iter()
        .any(|p| low_clause.contains(p))
        && COMPLETED_REMEDIATION.iter().any(|p| low_clause.contains(p))
        && matches!(
            canonical_kw,
            "material weakness"
                | "substantial doubt"
                | "going concern"
                | "bankruptcy"
                | "chapter 11"
                | "subpoena"
                | "sec investigation"
                | "doj investigation"
        )
    {
        return true;
    }

    // 2. Local negation/absence directly governing the keyword.
    let pre = slice_before_chars(low_clause, kw_start, 70);
    let post = slice_after_chars(low_clause, kw_end, 55);

    // Direct negative determiner within 4 words before the keyword (e.g. "no material weakness",
    // "no events of default", "without restatement", "free of material weakness").
    let pre_words: Vec<&str> = pre
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_ascii_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect();
    let tail_start = pre_words.len().saturating_sub(5);
    let recent_words = &pre_words[tail_start..];
    for (i, &w) in recent_words.iter().enumerate() {
        let next = recent_words.get(i + 1).copied().unwrap_or("");
        let is_no_longer = w == "no" && next == "longer";
        let is_no_assurance = w == "no" && next == "assurance";
        if matches!(w, "no" | "without" | "neither" | "nor" | "zero")
            && !is_no_longer
            && !is_no_assurance
        {
            return true;
        }
    }

    const NEGATED_PRE_PHRASES: &[&str] = &[
        "no substantial doubt",
        "no doubt about",
        "does not raise",
        "do not raise",
        "did not raise",
        "not raise",
        "not raised",
        "not create",
        "not created",
        "is not",
        "are not",
        "was not",
        "were not",
        "did not identify",
        "have not identified",
        "has not identified",
        "did not experience",
        "have not experienced",
        "has not experienced",
        "did not suffer",
        "have not suffered",
        "has not suffered",
        "did not receive",
        "have not received",
        "has not received",
        "did not record",
        "have not recorded",
        "has not recorded",
        "did not recognize",
        "have not recognized",
        "has not recognized",
        "did not incur",
        "have not incurred",
        "has not incurred",
        "did not require",
        "not required",
        "not in default",
        "not in breach",
        "not in violation",
        "not aware of any",
        "not subject to any",
        "free of",
        "absence of",
        "never experienced",
        "never suffered",
        "never received",
        "in compliance with all",
    ];
    if NEGATED_PRE_PHRASES.iter().any(|p| pre.contains(p))
        && !pre.contains("not able to")
        && !pre.contains("not comply")
        && !pre.contains("not in compliance")
        && !pre.contains("no longer in compliance")
        && !pre.contains("not currently have a waiver")
    {
        return true;
    }

    const NEGATED_POST_PHRASES: &[&str] = &[
        "was not identified",
        "were not identified",
        "did not occur",
        "has not occurred",
        "have not occurred",
        "was not required",
        "were not required",
        "is not required",
        "was not recorded",
        "were not recorded",
        "does not exist",
        "do not exist",
        "did not exist",
        "was avoided",
        "were avoided",
        "has been alleviated",
        "have been alleviated",
    ];
    NEGATED_POST_PHRASES.iter().any(|p| post.contains(p))
}

fn is_counterparty_attributed_match(
    low_clause: &str,
    kw_start: usize,
    kw_end: usize,
    canonical_kw: &str,
) -> bool {
    const COUNTERPARTY_NOUNS: &[&str] = &[
        "customer",
        "customers",
        "supplier",
        "suppliers",
        "vendor",
        "vendors",
        "partner",
        "partners",
        "tenant",
        "tenants",
        "counterparty",
        "counterparties",
        "distributor",
        "distributors",
        "reseller",
        "resellers",
        "borrower",
        "borrowers",
        "lessee",
        "lessees",
        "subcontractor",
        "subcontractors",
        "foundry",
        "foundries",
        "manufacturer",
        "manufacturers",
        "third party",
        "third-party",
        "third parties",
        "financial institution",
        "financial institutions",
        "depository institution",
        "bank",
        "banks",
        "insurer",
        "insurers",
        "reinsurer",
        "reinsurers",
        "oem",
        "oems",
        "cloud provider",
        "service provider",
        "licensee",
        "licensor",
    ];
    // Core issuer-only accounting/enforcement terms are never attributed to customers/suppliers
    // except via explicit third-party modifier right before the term.
    let pre_raw = slice_before_chars(low_clause, kw_start, 100);
    // If an explicit issuer subject/ownership phrase appears AFTER any earlier counterparty mention
    // (e.g. "Due to the loss of a key customer, we experienced a covenant breach"), scope only to
    // the slice after the issuer phrase.
    const ISSUER_OWNERSHIP_ANCHORS: &[&str] = &[
        "we identified",
        "we experienced",
        "we received",
        "we suffered",
        "we recorded",
        "we recognized",
        "we filed",
        "we entered into",
        "we are in",
        "we were in",
        "our ability to",
        "our operating liquidity",
        "our credit facility",
        "our debt",
        "the company identified",
        "the company experienced",
        "the company received",
        "the company filed",
    ];
    let pre = ISSUER_OWNERSHIP_ANCHORS
        .iter()
        .filter_map(|anchor| pre_raw.rfind(anchor).map(|pos| pos + anchor.len()))
        .max()
        .map_or(pre_raw, |cut| &pre_raw[cut..]);

    // 1. Direct preceding modifier/possessive within ~35 chars before keyword
    //    (e.g., "customer insolvency", "supplier's bankruptcy", "third-party data breach").
    let immediate_pre = slice_before_chars(pre, pre.len(), 38);
    if COUNTERPARTY_NOUNS
        .iter()
        .any(|cp| contains_ascii_word(immediate_pre, cp))
    {
        return true;
    }

    // 2. Counterparty as subject of a distress verb before keyword
    //    (e.g., "if suppliers or customers experience insolvency or bankruptcy",
    //     "a major tenant filed for bankruptcy").
    const COUNTERPARTY_DISTRESS_VERBS: &[&str] = &[
        "experience",
        "experiences",
        "experienced",
        "experiencing",
        "suffer",
        "suffers",
        "suffered",
        "face",
        "faces",
        "faced",
        "facing",
        "enter",
        "enters",
        "entered",
        "file",
        "files",
        "filed",
        "filing",
        "declare",
        "declares",
        "declared",
        "undergo",
        "undergoes",
        "underwent",
        "become",
        "becomes",
        "became",
        "default",
        "defaults",
        "defaulted",
        "incur",
        "incurs",
        "incurred",
    ];
    if let Some(cp_pos) = COUNTERPARTY_NOUNS
        .iter()
        .filter_map(|cp| find_ascii_word_spans(pre, cp).last().map(|(_, end)| *end))
        .max()
    {
        let between = &pre[cp_pos..];
        if COUNTERPARTY_DISTRESS_VERBS
            .iter()
            .any(|v| contains_ascii_word(between, v))
        {
            return true;
        }
    }

    // 3. Following prepositional counterparty attribution within ~85 chars after keyword
    //    (e.g., "insolvency or bankruptcy of one or more of our customers",
    //     "data breach at a third-party service provider").
    if matches!(
        canonical_kw,
        "insolvency"
            | "bankruptcy"
            | "chapter 11"
            | "receivership"
            | "default"
            | "event of default"
            | "notice of default"
            | "liquidity crisis"
            | "liquidity shortfall"
            | "cybersecurity incident"
            | "data breach"
            | "ransomware"
            | "delisting"
    ) {
        let post = slice_after_chars(low_clause, kw_end, 85);
        const PREP_CUES: &[&str] = &[
            " of ",
            " by ",
            " at ",
            " involving ",
            " affecting ",
            " among ",
        ];
        for prep in PREP_CUES {
            if let Some(p_idx) = post.find(prep)
                && p_idx <= 35
            {
                let after_prep = &post[p_idx + prep.len()..];
                if COUNTERPARTY_NOUNS
                    .iter()
                    .any(|cp| contains_ascii_word(after_prep, cp))
                {
                    return true;
                }
            }
        }
    }

    false
}

fn is_hypothetical_modal_clause(
    low_clause: &str,
    kw_start: usize,
    kw_end: usize,
    canonical_kw: &str,
    section: FilingSectionContext,
) -> bool {
    // DEF 14A SEC Rule 10D-1 clawback / recoupment policy boilerplate routinely references
    // "accounting restatement" declaratively without any actual restatement having occurred.
    if section == FilingSectionContext::Proxy
        && matches!(canonical_kw, "restatement" | "non-reliance")
    {
        const PROXY_CLAWBACK_POLICY_CUES: &[&str] = &[
            "clawback",
            "recoupment",
            "recovery policy",
            "forfeiture policy",
            "rule 10d-1",
            "erroneously awarded",
            "incentive-based compensation",
            "incentive compensation",
            "listing standards",
            "adopted a",
            "provides for",
            "requires recovery",
            "required to prepare an accounting restatement",
        ];
        const PROXY_REALIZED_RESTATEMENT_CUES: &[&str] = &[
            "we restated",
            "company restated",
            "restated its",
            "restated our",
            "had a restatement",
            "required a restatement",
            "restatement occurred",
            "resulting from the restatement",
            "due to the restatement",
            "recouped $",
        ];
        if PROXY_CLAWBACK_POLICY_CUES
            .iter()
            .any(|c| low_clause.contains(c))
            && !PROXY_REALIZED_RESTATEMENT_CUES
                .iter()
                .any(|c| low_clause.contains(c))
        {
            return true;
        }
    }

    const MODAL_WORDS: &[&str] = &[
        "may",
        "could",
        "might",
        "would",
        "potential",
        "potentially",
        "if",
        "unless",
        "hypothetical",
        "whether",
        "possibly",
        "possible",
    ];
    const INVERTED_SHOULD: &[&str] = &[
        "should we",
        "should our",
        "should any",
        "should a",
        "should an",
        "should the",
        "should such",
        "should one",
        "should they",
        "should it",
    ];
    const STRICT_MODAL_PHRASES: &[&str] = &[
        "risk that",
        "risks that",
        "risks related to",
        "risk related to",
        "risks associated with",
        "risk associated with",
        "in the event",
        "in case of",
        "subject to",
        "unable to",
        "inability to",
        "were to",
        "could result",
        "may result",
        "might result",
        "would result",
        "can result",
        "can lead to",
        "can cause",
        "can expose",
        "failure to",
        "any failure",
        "expose us to",
        "exposure to",
        "threat of",
        "threats of",
        "possibility of",
        "possibility that",
        "susceptible to",
        "vulnerable to",
        "in the ordinary course",
        "ordinary course of business",
        "there can be no assurance",
        "no assurance that",
        "cannot assure",
        "in the future",
        "future restatement",
        "future material weakness",
        "future impairment",
        "future bankruptcy",
        "future insolvency",
        "future subpoena",
        "future default",
    ];

    let has_modal = |text: &str| {
        MODAL_WORDS.iter().any(|w| contains_ascii_word(text, w))
            || INVERTED_SHOULD.iter().any(|p| contains_ascii_word(text, p))
            || STRICT_MODAL_PHRASES.iter().any(|p| text.contains(p))
    };

    // If the text up through the keyword explicitly asserts a realized issuer event (e.g.
    // "We received a subpoena from the DOJ and SEC ...") with no preceding conditional/modal,
    // a trailing modal consequence ("...and cannot predict what actions regulators may take")
    // does not downgrade the realized event to hypothetical.
    let pre_kw = &low_clause[..kw_start];
    let through_kw = &low_clause[..kw_end];
    if clause_has_explicit_realized_event(through_kw) && !has_modal(pre_kw) {
        return false;
    }

    if has_modal(low_clause) {
        return true;
    }

    // "risk of" / "risks of" is hypothetical unless paired with a realized emergence verb
    // (e.g. "A completely new risk of material weakness and restatement of prior filings emerged.").
    if (low_clause.contains("risk of") || low_clause.contains("risks of"))
        && !contains_ascii_word(low_clause, "emerged")
        && !contains_ascii_word(low_clause, "materialized")
        && !contains_ascii_word(low_clause, "occurred")
    {
        return true;
    }

    // In Item 1A Risk Factors, generic "from time to time" routine litigation prose
    // (e.g. "from time to time we receive subpoenas") without realized past-tense action is boilerplate.
    if section == FilingSectionContext::RiskFactors
        && low_clause.contains("from time to time")
        && !clause_has_explicit_realized_event(low_clause)
    {
        return true;
    }

    false
}

fn classify_clause_match_context(
    low_clause: &str,
    kw_start: usize,
    kw_end: usize,
    canonical_kw: &str,
    sentence_leading_conditional: bool,
    section: FilingSectionContext,
) -> KeywordSentenceContext {
    if is_negated_or_remediated_match(low_clause, kw_start, kw_end, canonical_kw) {
        return KeywordSentenceContext::NegatedOrRemediated;
    }
    if is_counterparty_attributed_match(low_clause, kw_start, kw_end, canonical_kw) {
        return KeywordSentenceContext::CounterpartyAttributed;
    }
    if is_hypothetical_modal_clause(low_clause, kw_start, kw_end, canonical_kw, section)
        || (sentence_leading_conditional && !clause_has_explicit_realized_event(low_clause))
    {
        return KeywordSentenceContext::HypotheticalModal;
    }
    KeywordSentenceContext::RealizedIssuerDistress
}

/// Classifies the deterministic context of a keyword phrase inside a single filing sentence.
#[must_use]
pub fn classify_keyword_sentence_context(
    sentence: &str,
    kw_phrase: &str,
    section: FilingSectionContext,
) -> KeywordSentenceContext {
    let low = sentence.to_lowercase();
    let kw_low = kw_phrase.trim().to_ascii_lowercase();
    let leading_cond = sentence_has_leading_conditional(&low);
    let mut best: Option<KeywordSentenceContext> = None;
    for clause in split_sentence_clauses(&low) {
        for (start, end) in find_ascii_word_spans(clause, &kw_low) {
            let ctx =
                classify_clause_match_context(clause, start, end, &kw_low, leading_cond, section);
            if ctx == KeywordSentenceContext::RealizedIssuerDistress {
                return ctx;
            }
            best = Some(best.unwrap_or(ctx));
        }
    }
    best.unwrap_or(KeywordSentenceContext::HypotheticalModal)
}

pub(super) fn push_unique_kw(target: &mut Vec<&'static str>, kw: &'static str) {
    if !target.contains(&kw) {
        target.push(kw);
    }
}

type Tier2RealizedEntry = (
    &'static str,
    &'static [(&'static str, &'static [&'static str])],
);

const TIER2_REALIZED_RULES: &[Tier2RealizedEntry] = &[
    (
        "default",
        &[
            ("notice of default", &["notice of default"]),
            (
                "event of default",
                &[
                    "event of default",
                    "defaulted under",
                    "defaulted on",
                    "in default",
                ],
            ),
        ],
    ),
    (
        "impairment",
        &[
            ("impairment loss", &["impairment loss", "impairment losses"]),
            (
                "impairment charge",
                &[
                    "impairment charge",
                    "impairment charges",
                    "recorded an impairment",
                    "recognized an impairment",
                    "recorded impairment",
                    "recognized impairment",
                ],
            ),
        ],
    ),
    (
        "ransomware",
        &[(
            "realized ransomware",
            &[
                "realized ransomware",
                "experienced a ransomware",
                "suffered a ransomware",
                "detected a ransomware",
                "ransomware attack occurred",
                "ransomware incident occurred",
            ],
        )],
    ),
    (
        "cybersecurity incident",
        &[(
            "realized cybersecurity incident",
            &[
                "experienced a cybersecurity incident",
                "suffered a cybersecurity incident",
                "detected a cybersecurity incident",
                "identified a cybersecurity incident",
            ],
        )],
    ),
    (
        "data breach",
        &[(
            "realized data breach",
            &[
                "experienced a data breach",
                "suffered a data breach",
                "detected a data breach",
                "discovered a data breach",
            ],
        )],
    ),
];

fn realized_tier2_tag(low_clause: &str, noun: &str) -> Option<&'static str> {
    let (_, rules) = TIER2_REALIZED_RULES.iter().find(|(k, _)| *k == noun)?;
    rules.iter().find_map(|(tag, phrases)| {
        phrases
            .iter()
            .any(|p| contains_ascii_word(low_clause, p))
            .then_some(*tag)
    })
}

fn split_filing_sentences(low: &str) -> Vec<&str> {
    let bytes = low.as_bytes();
    let mut out = Vec::new();
    let mut start = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        let is_break = match b {
            b';' | b'!' | b'?' | b'\n' => true,
            b'.' => {
                let prev = i.checked_sub(1).map(|p| bytes[p]);
                let next = bytes.get(i + 1).copied();
                let is_decimal = prev.is_some_and(|p| p.is_ascii_digit())
                    && next.is_some_and(|n| n.is_ascii_digit());
                let is_initialism = prev.is_some_and(|p| p.is_ascii_alphabetic())
                    && i.checked_sub(2)
                        .and_then(|p2| bytes.get(p2))
                        .is_none_or(|p2| !p2.is_ascii_alphabetic());
                !is_decimal && !is_initialism
            }
            _ => false,
        };
        if is_break {
            out.push(&low[start..i]);
            start = i + 1;
        }
    }
    if start < low.len() {
        out.push(&low[start..]);
    }
    out
}

/// Classifies risk keywords in a filing paragraph into `(severe_realized, corroborating_modal)`
/// using deterministic sentence/clause-level modal, negation/remediation, counterparty, and
/// section-context guards across all Tier-1 and Tier-2 keywords.
#[must_use]
pub fn classify_paragraph_risk_keywords_in_section(
    paragraph: &str,
    section: FilingSectionContext,
) -> (Vec<&'static str>, Vec<&'static str>) {
    let low = paragraph.to_lowercase();
    let mut severe = Vec::new();
    let mut corroborating = Vec::new();

    for sentence in split_filing_sentences(&low) {
        let sent = sentence.trim();
        if sent.is_empty() {
            continue;
        }
        let leading_cond = sentence_has_leading_conditional(sent);
        for clause in split_sentence_clauses(sent) {
            for &(canonical_kw, forms) in TIER1_CONCRETE_PATTERNS {
                let mut realized_hit = false;
                for &form in forms {
                    for (start, end) in find_ascii_word_spans(clause, form) {
                        if classify_clause_match_context(
                            clause,
                            start,
                            end,
                            canonical_kw,
                            leading_cond,
                            section,
                        ) == KeywordSentenceContext::RealizedIssuerDistress
                        {
                            realized_hit = true;
                            break;
                        }
                    }
                    if realized_hit {
                        break;
                    }
                }
                if realized_hit {
                    push_unique_kw(&mut severe, canonical_kw);
                }
            }

            for &noun in TIER2_RISK_NOUNS {
                let spans: Vec<(usize, usize)> = if noun == "default" {
                    let mut s = find_ascii_word_spans(clause, "default");
                    s.extend(find_ascii_word_spans(clause, "defaulted"));
                    s
                } else {
                    find_ascii_word_spans(clause, noun)
                };
                if spans.is_empty() {
                    continue;
                }
                let mut any_realized_tag: Option<&'static str> = None;
                let mut any_corroborating = false;
                for (start, end) in spans {
                    match classify_clause_match_context(
                        clause,
                        start,
                        end,
                        noun,
                        leading_cond,
                        section,
                    ) {
                        KeywordSentenceContext::NegatedOrRemediated => {}
                        KeywordSentenceContext::RealizedIssuerDistress => {
                            if let Some(tag) = realized_tier2_tag(clause, noun) {
                                any_realized_tag = Some(tag);
                            } else {
                                any_corroborating = true;
                            }
                        }
                        KeywordSentenceContext::HypotheticalModal
                        | KeywordSentenceContext::CounterpartyAttributed => {
                            any_corroborating = true;
                        }
                    }
                }
                if let Some(tag) = any_realized_tag {
                    push_unique_kw(&mut severe, tag);
                } else if any_corroborating {
                    push_unique_kw(&mut corroborating, noun);
                }
            }
        }
    }

    (severe, corroborating)
}

/// Classifies risk keywords in a filing paragraph into `(severe_realized, corroborating_modal)`.
///
/// Both Tier 1 accounting/enforcement disclosures and Tier 2 context-dependent risk nouns apply
/// deterministic modal, negation/remediation, and third-party counterparty guards so hypothetical
/// boilerplate, clean audit statements, and counterparty distress never promote into `severe_realized`.
#[must_use]
pub fn classify_paragraph_risk_keywords(paragraph: &str) -> (Vec<&'static str>, Vec<&'static str>) {
    classify_paragraph_risk_keywords_in_section(paragraph, FilingSectionContext::General)
}

fn normalized_sentence_key(sentence: &str) -> String {
    sentence.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn risk_tag_occurrence_count(low_text: &str, tag: &str) -> usize {
    match tag {
        "default" => {
            count_ascii_word_occurrences(low_text, "default")
                + count_ascii_word_occurrences(low_text, "defaulted")
        }
        other => count_ascii_word_occurrences(low_text, other),
    }
}

/// Section-aware net-new risk keyword classifier comparing `curr` against optional prior `prev`.
#[must_use]
pub fn classify_net_added_paragraph_risk_keywords_in_section(
    prev: Option<&str>,
    curr: &str,
    section: FilingSectionContext,
) -> (Vec<&'static str>, Vec<&'static str>) {
    let Some(prev_text) = prev else {
        return classify_paragraph_risk_keywords_in_section(curr, section);
    };

    let (prev_severe, prev_corr) = classify_paragraph_risk_keywords_in_section(prev_text, section);
    let prev_low = prev_text.to_lowercase();
    let curr_low = curr.to_lowercase();

    let prev_sentences: BTreeSet<String> = prev_low
        .split(['.', ';', '!', '?', '\n'])
        .map(normalized_sentence_key)
        .filter(|s| !s.is_empty())
        .collect();

    let mut net_severe = Vec::new();
    let mut net_corr = Vec::new();
    for sentence in curr_low.split(['.', ';', '!', '?', '\n']) {
        let sent_key = normalized_sentence_key(sentence);
        if sent_key.is_empty() || prev_sentences.contains(&sent_key) {
            continue;
        }
        let (s_sev, s_corr) = classify_paragraph_risk_keywords_in_section(sentence, section);
        for kw in s_sev {
            if !prev_severe.contains(&kw) {
                push_unique_kw(&mut net_severe, kw);
            }
        }
        for kw in s_corr {
            if !prev_severe.contains(&kw)
                && !prev_corr.contains(&kw)
                && risk_tag_occurrence_count(&curr_low, kw)
                    > risk_tag_occurrence_count(&prev_low, kw)
            {
                push_unique_kw(&mut net_corr, kw);
            }
        }
    }

    (net_severe, net_corr)
}

/// Classifies only net-newly-introduced risk keywords in `curr` relative to an optional matched
/// prior paragraph `prev`. Pre-existing distress tokens carried over in modified paragraphs are
/// suppressed unless their occurrence count increased or a prior modal risk noun hardened into a
/// realized event disclosure.
#[must_use]
pub fn classify_net_added_paragraph_risk_keywords(
    prev: Option<&str>,
    curr: &str,
) -> (Vec<&'static str>, Vec<&'static str>) {
    classify_net_added_paragraph_risk_keywords_in_section(prev, curr, FilingSectionContext::General)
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
        headings: &[
            "clawback",
            "recoupment",
            "compensation recoupment",
            "compensation recovery",
        ],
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

/// Structural classification of a Form 10-Q Item 1A Risk Factors section body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskFactorsBodyKind {
    /// Section absent from the filing.
    Missing,
    /// Pure "no material changes from Form 10-K" stub with no substantive risk paragraphs.
    PureStub,
    /// Incremental update referencing Form 10-K with only delta paragraphs rather than full text.
    IncrementalUpdate,
    /// Full or substantially restated Risk Factors section.
    FullSection,
}

/// Baseline strategy applied when diffing Form 10-Q Item 1A Risk Factors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskFactorsBaselineMode {
    Prior10qDirect,
    CurrentStubNoChange,
    Prior10qSupplementedWith10k,
    IncrementalAgainst10k,
    PriorStubNoAnnualFallback,
}

impl RiskFactorsBaselineMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Prior10qDirect => "prior_10q_direct",
            Self::CurrentStubNoChange => "current_stub_no_change",
            Self::Prior10qSupplementedWith10k => "prior_10q_supplemented_with_10k",
            Self::IncrementalAgainst10k => "incremental_against_10k",
            Self::PriorStubNoAnnualFallback => "prior_stub_no_annual_fallback",
        }
    }
}

/// Heading detection heuristic: a heading line is short, starts with the pattern,
/// and stays within a small word count so body prose starting with the phrase
/// is not mistaken for a heading.
#[cfg(test)]
pub(super) fn is_heading(line: &str, pattern: &str) -> bool {
    let trimmed = line.trim();
    trimmed.len() <= 90 && is_heading_low(&trimmed.to_lowercase(), pattern)
}

fn is_toc_heading_line_low(low: &str) -> bool {
    let trimmed = low.trim();
    if trimmed.contains("...") || trimmed.contains("…") {
        return true;
    }
    if trimmed.ends_with('.') {
        return false;
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    tokens.len() >= 2
        && tokens.last().is_some_and(|last| {
            (1..=4).contains(&last.len()) && last.chars().all(|c| c.is_ascii_digit())
        })
        && !matches!(
            tokens[tokens.len() - 2],
            "item" | "proposal" | "no." | "part" | "section" | "chapter" | "rule"
        )
}

fn matches_item_heading_prefix(low: &str, pattern: &str) -> bool {
    if low.starts_with(pattern) {
        return true;
    }
    // Support standalone or punctuation-delimited SEC item headings (e.g. "item 1a",
    // "item 1a:", "item 1a—risk factors") without matching sibling items like "item 7a" for "item 7".
    if let Some(stem) = pattern
        .strip_suffix('.')
        .or_else(|| pattern.strip_suffix(' '))
        && stem.starts_with("item ")
        && let Some(rest) = low.strip_prefix(stem)
    {
        return rest.is_empty()
            || rest
                .chars()
                .next()
                .is_some_and(|c| !c.is_ascii_alphanumeric());
    }
    false
}

fn is_heading_low(low: &str, pattern: &str) -> bool {
    let trimmed = low.trim();
    if trimmed.is_empty()
        || trimmed.split_whitespace().count() > 10
        || is_toc_heading_line_low(trimmed)
    {
        return false;
    }
    if matches_item_heading_prefix(trimmed, pattern) {
        return true;
    }
    // Proxy subheadings frequently embed "clawback" / "recoupment" / "say-on-pay" after a
    // proposal prefix (e.g. "Proposal 2: Advisory Vote on Executive Compensation (Say-on-Pay)").
    if matches!(
        pattern,
        "clawback" | "recoupment" | "say-on-pay" | "say on pay"
    ) && !trimmed.ends_with('.')
        && contains_ascii_word(trimmed, pattern)
    {
        return true;
    }
    false
}

/// End-of-section markers: the next heading of any spec, any "Item N" heading,
/// Part dividers, or signature blocks. Note: standalone "table of contents" running page headers
/// inside a section body are skipped rather than terminating extraction.
fn is_section_boundary_low(low: &str) -> bool {
    let trimmed = low.trim();
    (trimmed.starts_with("item ")
        && trimmed.len() <= 90
        && trimmed.split_whitespace().count() <= 14
        && !is_toc_heading_line_low(trimmed))
        || trimmed == "signatures"
        || trimmed.starts_with("signatures ")
        || matches!(trimmed, "part i" | "part ii" | "part iii" | "part iv")
        || trimmed.starts_with("part i ")
        || trimmed.starts_with("part ii ")
        || trimmed.starts_with("part iii ")
        || trimmed.starts_with("part iv ")
}

fn is_proxy_boundary_low(low: &str) -> bool {
    let trimmed = low.trim();
    if trimmed.len() > 90
        || trimmed.split_whitespace().count() > 12
        || is_toc_heading_line_low(trimmed)
    {
        return false;
    }
    const PROXY_BOUNDARY_PREFIXES: &[&str] = &[
        "proposal 1",
        "proposal 2",
        "proposal 3",
        "proposal 4",
        "proposal 5",
        "proposal 6",
        "proposal 7",
        "proposal 8",
        "proposal 9",
        "proposal no.",
        "director compensation",
        "security ownership",
        "beneficial ownership",
        "stock ownership",
        "audit committee report",
        "report of the audit committee",
        "pay versus performance",
        "ceo pay ratio",
        "corporate governance",
        "stockholder proposals",
        "shareholder proposals",
        "other matters",
        "questions and answers",
        "general information",
        "householding",
        "annex ",
        "appendix ",
    ];
    PROXY_BOUNDARY_PREFIXES
        .iter()
        .any(|p| trimmed.starts_with(p))
}

fn is_boundary_for_spec_low(low: &str, spec: &SectionSpec, is_proxy: bool) -> bool {
    if is_proxy {
        return PROXY_SECTIONS
            .iter()
            .any(|s| s.headings.iter().any(|h| is_heading_low(low, h)))
            || is_proxy_boundary_low(low)
            || low.trim() == "signatures";
    }
    if is_section_boundary_low(low) {
        return true;
    }
    if spec.item_code == "risk_factors" {
        // Inside Item 1A Risk Factors, subheadings such as "Going Concern", "Credit Facilities",
        // or "Long-Term Debt" are risk subtopics — never terminate Item 1A early on them.
        return ANNUAL_REPORT_SECTIONS
            .iter()
            .filter(|s| matches!(s.item_code, "legal_proceedings" | "mda"))
            .any(|s| s.headings.iter().any(|h| is_heading_low(low, h)));
    }
    ANNUAL_REPORT_SECTIONS
        .iter()
        .chain(QUARTERLY_REPORT_SECTIONS)
        .any(|s| s.headings.iter().any(|h| is_heading_low(low, h)))
}

/// Maximum raw body lines read from one section. Longer sections are compared
/// head-first and the caller labels the row `truncated_head`.
pub(super) const SECTION_LINE_CAP: usize = 4_000;

/// Extracts one section body (lines between its heading and the next heading).
/// Returns `None` when no heading match yields at least one substantive
/// paragraph; TOC entries produce empty bodies and the search continues past
/// them. On success returns `(substantive lines, truncated)`.
#[must_use]
pub(super) fn extract_section(lines: &[String], spec: &SectionSpec) -> Option<(Vec<String>, bool)> {
    let is_proxy = PROXY_SECTIONS.iter().any(|s| s.item_code == spec.item_code);
    let mut start = 0usize;
    while start < lines.len() {
        let rel = lines[start..].iter().position(|l| {
            let trimmed = l.trim();
            if trimmed.len() > 90 {
                return false;
            }
            let low = trimmed.to_lowercase();
            spec.headings.iter().any(|h| is_heading_low(&low, h))
        })?;
        let head = start + rel;
        let mut substantive = Vec::new();
        let mut line_count = 0usize;
        let mut end = head + 1;
        let mut truncated = false;
        while end < lines.len() {
            let line = &lines[end];
            let trimmed = line.trim();
            if trimmed.len() <= 90 {
                let low = trimmed.to_lowercase();
                if is_boundary_for_spec_low(&low, spec, is_proxy) {
                    break;
                }
                if low == "table of contents" {
                    end += 1;
                    continue;
                }
            }
            if trimmed.chars().count() >= 40 && !is_toc_or_page_artifact(trimmed) {
                substantive.push(line.clone());
            }
            line_count += 1;
            end += 1;
            if line_count >= SECTION_LINE_CAP {
                // Head-first extraction: only truncated when substantive non-boundary lines remain.
                truncated = lines.get(end).is_some_and(|next| {
                    let next_trim = next.trim();
                    !(next_trim.len() <= 90
                        && is_boundary_for_spec_low(&next_trim.to_lowercase(), spec, is_proxy))
                });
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
pub(super) struct SectionDiff {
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
    /// True if excerpt length or the 80-word LCS cap clipped the redline input.
    pub redline_truncated: bool,
    /// Unfiltered added paragraph count before table/cross-ref/artifact suppression.
    pub raw_added_paragraphs: usize,
    /// Unfiltered removed paragraph count before table/cross-ref/artifact suppression.
    pub raw_removed_paragraphs: usize,
    /// Count of noise/boilerplate/table paragraphs suppressed across prev + curr.
    pub suppressed_paragraphs: usize,
}

#[must_use]
pub(super) fn section_priority_weight(item_code: &str) -> f64 {
    match item_code {
        "risk_factors" => 3.0,
        "liquidity" | "debt_covenants" => 2.8,
        "legal_proceedings" => 2.5,
        "critical_accounting" => 2.0,
        "mda" => 1.2,
        _ => 1.0,
    }
}

fn is_bare_numeric_token(tok: &str) -> bool {
    let s = tok.trim_matches(|c: char| {
        matches!(
            c,
            '(' | ')' | ',' | '.' | '$' | '%' | ';' | ':' | '-' | '—' | '–'
        )
    });
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | ','))
}

/// Detects stripped HTML/XBRL financial table rows (e.g. `long-term operating lease liabilities 1,837 625`
/// or `$ 14,184 $ 14,264 $ 14,309`) while preserving genuine prose containing currency scales (`$7.1 billion`).
#[must_use]
pub(super) fn is_numeric_table_row(p: &str) -> bool {
    let decoded = decode_html_entities(p);
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    let tokens: Vec<&str> = low.split_whitespace().collect();
    if tokens.is_empty() {
        return false;
    }

    let alpha_words = tokens
        .iter()
        .filter(|t| t.chars().any(|c| c.is_ascii_alphabetic()))
        .count();
    let numeric_tokens = tokens.iter().filter(|t| is_bare_numeric_token(t)).count();

    // Pure numeric/currency line (e.g. "$ 14,184 $ 14,264" or "389,488")
    if alpha_words == 0 && numeric_tokens >= 1 {
        return true;
    }

    let has_prose_scale = tokens.iter().any(|t| {
        matches!(
            t.trim_matches(|c: char| !c.is_ascii_alphabetic()),
            "billion" | "million" | "thousand" | "trillion" | "percent"
        )
    });
    if has_prose_scale && alpha_words >= 8 && trimmed.ends_with('.') {
        return false;
    }

    // Count trailing numeric/parenthetical-accounting tokens at end of line
    let mut trailing_numeric = 0usize;
    for tok in tokens.iter().rev() {
        if *tok == "$" || *tok == "(" || *tok == ")" || *tok == "-" || *tok == "—" {
            continue;
        }
        if is_bare_numeric_token(tok) {
            trailing_numeric += 1;
        } else {
            break;
        }
    }
    if trailing_numeric >= 2 && !trimmed.ends_with('.') {
        return true;
    }
    if trailing_numeric >= 2 && alpha_words < 10 {
        return true;
    }

    // High numeric density without sentence structure
    if numeric_tokens >= 2 && numeric_tokens * 3 >= tokens.len() && alpha_words < 10 {
        return true;
    }

    false
}

/// Detects table-of-contents lines, page headers/footers, and short structural markers.
#[must_use]
pub(super) fn is_toc_or_page_artifact(p: &str) -> bool {
    let decoded = decode_html_entities(p);
    let trimmed = decoded.trim().to_ascii_lowercase();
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
    if trimmed.len() <= 140 && (trimmed.contains("proxy statement") && trimmed.contains('|')) {
        return true;
    }
    // TOC entry ending with bare page number (no sentence-ending period)
    if trimmed.len() <= 160 && !trimmed.ends_with('.') {
        let tokens: Vec<&str> = trimmed.split_whitespace().collect();
        if tokens.len() >= 3
            && tokens.last().is_some_and(|last| {
                (1..=4).contains(&last.len()) && last.chars().all(|c| c.is_ascii_digit())
            })
            && tokens[..tokens.len() - 1].iter().all(|t| {
                t.chars().any(|c| c.is_ascii_alphabetic()) || matches!(*t, "&" | "-" | "and" | "of")
            })
        {
            return true;
        }
    }
    false
}

/// Detects boilerplate cross-reference paragraphs (e.g. `For a discussion of our legal proceedings,
/// refer to Note 11 - Commitments and Contingencies...`) that carry no new claims, dollar figures, or risk terms.
#[must_use]
pub(super) fn is_cross_reference_boilerplate(p: &str) -> bool {
    let decoded = decode_html_entities(p);
    let trimmed = decoded.trim();
    if trimmed.is_empty() || trimmed.len() > 380 {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    if low.contains('$')
        || low.contains('%')
        || low.contains("million")
        || low.contains("billion")
        || low.contains("thousand")
        || low.contains("trillion")
        || RISK_KEYWORDS.iter().any(|kw| low.contains(*kw))
    {
        return false;
    }
    let has_xref_verb = [
        "refer to note",
        "refer to item",
        "see note",
        "see item",
        "contained in note",
        "included in note",
        "set forth in note",
        "described in note",
        "discussed in note",
        "disclosed in note",
        "for a discussion of",
        "for additional information",
        "incorporated by reference",
        "incorporated herein by reference",
        "carefully consider the factors discussed",
        "no material changes from the risk factors",
        "there have been no material changes",
    ]
    .iter()
    .any(|cue| low.contains(*cue));
    if !has_xref_verb {
        return false;
    }
    [
        "note ",
        "notes to condensed consolidated",
        "notes to consolidated",
        "notes to financial statements",
        "item ",
        "part i",
        "part ii",
        "form 10-k",
        "form 10-q",
    ]
    .iter()
    .any(|ptr| low.contains(*ptr))
}

/// Classifies a diff paragraph or legacy excerpt as noisy boilerplate/table/artifact if applicable.
#[must_use]
pub fn classify_diff_excerpt_noise(p: &str) -> Option<&'static str> {
    if is_toc_or_page_artifact(p) {
        Some("toc_or_artifact")
    } else if is_numeric_table_row(p) {
        Some("table_row")
    } else if is_cross_reference_boilerplate(p) {
        Some("cross_reference_boilerplate")
    } else {
        None
    }
}

/// Collapses whitespace, lowercases, and normalizes footnote numbers (`Note 10` -> `note <n>`)
/// so routine footnote renumbering produces zero diff churn.
#[must_use]
pub(super) fn normalize_paragraph_for_diff(p: &str) -> String {
    let decoded = decode_html_entities(p);
    let words: Vec<&str> = decoded.split_whitespace().collect();
    let mut out = String::with_capacity(decoded.len());
    let mut prev_was_note = false;
    for word in words {
        let low = word.to_lowercase();
        let token = if prev_was_note {
            let trimmed_num = low.trim_end_matches(['.', ',', ';', ':', ')', ']']);
            if !trimmed_num.is_empty() && trimmed_num.chars().all(|c| c.is_ascii_digit()) {
                let suffix = &low[trimmed_num.len()..];
                format!("<n>{suffix}")
            } else {
                low.clone()
            }
        } else {
            low.clone()
        };
        prev_was_note = matches!(
            low.trim_matches(|c: char| !c.is_ascii_alphanumeric()),
            "note" | "notes"
        );
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&token);
    }
    out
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

    const NEGATORS: &[&str] = &["not", "never", "no", "neither", "without"];
    const POST_NEGATORS: &[&str] = &["not", "never", "no", "neither"];
    let is_negated_word = |words: &[String], idx: usize| -> bool {
        words
            .get(idx + 1)
            .is_some_and(|w| POST_NEGATORS.contains(&w.as_str()))
            || words[idx.saturating_sub(2)..idx]
                .iter()
                .any(|w| NEGATORS.contains(&w.as_str()))
    };
    let has_unnegated_phrase = |words: &[String], phrase: &str| -> bool {
        let parts: Vec<&str> = phrase.split(' ').collect();
        if parts.is_empty() || words.len() < parts.len() {
            return false;
        }
        (0..=words.len() - parts.len()).any(|i| {
            let matches = parts
                .iter()
                .enumerate()
                .all(|(j, p)| words[i + j].as_str() == *p);
            if !matches {
                return false;
            }
            let pre_neg = words[i.saturating_sub(2)..i]
                .iter()
                .any(|w| NEGATORS.contains(&w.as_str()));
            let post_neg = words
                .get(i + parts.len())
                .is_some_and(|w| matches!(w.as_str(), "not" | "no" | "never"));
            !pre_neg && !post_neg
        })
    };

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
        .enumerate()
        .filter(|(i, w)| REALIZED_WORDS.contains(&w.as_str()) && !is_negated_word(&prev_words, *i))
        .count();
    let curr_real_count = curr_words
        .iter()
        .enumerate()
        .filter(|(i, w)| REALIZED_WORDS.contains(&w.as_str()) && !is_negated_word(&curr_words, *i))
        .count();

    let new_realized_phrase = REALIZED_PHRASES
        .iter()
        .any(|ph| has_unnegated_phrase(&curr_words, ph) && !has_unnegated_phrase(&prev_words, ph));

    (curr_hyp_count < prev_hyp_count && (curr_real_count > prev_real_count || new_realized_phrase))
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

fn collapse_whitespace_keep_case(p: &str) -> String {
    let decoded = decode_html_entities(p);
    let mut out = String::with_capacity(decoded.len());
    for word in decoded.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

pub(super) fn normalize_paragraph(p: &str) -> String {
    let decoded = decode_html_entities(p);
    let mut out = String::with_capacity(decoded.len());
    for word in decoded.split_whitespace() {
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

/// Formats a human-readable comparison baseline label (`2026-09-26 vs 2026-06-27` or `FY25 vs FY24`).
/// For `10-Q`, avoids mapping calendar months to quarters (non-calendar fiscal years are resolved from XBRL).
#[must_use]
pub fn format_diff_baseline(
    form: &str,
    curr_report_date: Option<&str>,
    curr_filing_date: &str,
    prev_report_date: Option<&str>,
    prev_filing_date: &str,
) -> String {
    let tag = |report_date: Option<&str>, filing_date: &str| -> String {
        if form == "10-Q" {
            return report_date
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(filing_date)
                .to_string();
        }
        if form == "10-K" {
            if let Some(rd) = report_date
                && let Some(yr2) = rd.get(2..4)
            {
                return format!("FY{yr2}");
            }
            return filing_date.to_string();
        }
        if form == "DEF 14A"
            && let Some(yr4) = filing_date.get(..4)
        {
            return yr4.to_string();
        }
        filing_date.to_string()
    };
    format!(
        "{} vs {}",
        tag(curr_report_date, curr_filing_date),
        tag(prev_report_date, prev_filing_date)
    )
}

fn substantive_paragraph_keys(lines: &[String]) -> impl Iterator<Item = String> + '_ {
    lines
        .iter()
        .filter(|p| classify_diff_excerpt_noise(p).is_none())
        .map(|p| normalize_paragraph_for_diff(p))
        .filter(|k| !k.is_empty())
}

fn index_substantive_paragraphs(lines: &[String]) -> BTreeMap<String, String> {
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    for p in lines {
        if classify_diff_excerpt_noise(p).is_some() {
            continue;
        }
        let key = normalize_paragraph_for_diff(p);
        if !key.is_empty() {
            map.entry(key)
                .or_insert_with(|| collapse_whitespace_keep_case(p));
        }
    }
    map
}

/// Diffs one section between the previous and current filing text using explicit section context.
#[must_use]
pub(super) fn diff_section_in_context(
    item_code: &'static str,
    section: FilingSectionContext,
    prev: &[String],
    curr: &[String],
) -> SectionDiff {
    let raw_prev_set: BTreeSet<String> = prev.iter().map(|p| normalize_paragraph(p)).collect();
    let raw_curr_set: BTreeSet<String> = curr.iter().map(|p| normalize_paragraph(p)).collect();
    let raw_added_paragraphs = raw_curr_set.difference(&raw_prev_set).count();
    let raw_removed_paragraphs = raw_prev_set.difference(&raw_curr_set).count();

    let prev_map = index_substantive_paragraphs(prev);
    let curr_map = index_substantive_paragraphs(curr);

    let added: Vec<(&String, &String)> = curr_map
        .iter()
        .filter(|(k, _)| !prev_map.contains_key(*k))
        .collect();
    let removed: Vec<(&String, &String)> = prev_map
        .iter()
        .filter(|(k, _)| !curr_map.contains_key(*k))
        .collect();
    let removed_count = removed.len();
    let inter_count = curr_map
        .keys()
        .filter(|k| prev_map.contains_key(*k))
        .count();
    let union = curr_map.len() + prev_map.len() - inter_count;
    let churn = if union == 0 {
        0.0
    } else {
        1.0 - (inter_count as f64) / (union as f64)
    };
    let suppressed_paragraphs = raw_added_paragraphs.saturating_sub(added.len())
        + raw_removed_paragraphs.saturating_sub(removed_count);

    let mut risk_keywords: Vec<&'static str> = Vec::new();

    const THESIS_DRIFT_TERMS: &[&str] = &[
        "covenant",
        "maturity",
        "liquidity",
        "refinancing",
        "litigation",
    ];

    let section_wt = section_priority_weight(item_code);
    let prev_indexed: Vec<(&str, &str, Vec<String>, String)> = removed
        .iter()
        .map(|(k, orig)| {
            (
                k.as_str(),
                orig.as_str(),
                sorted_unique_tokens(k),
                strip_date_rollforwards(k),
            )
        })
        .collect();

    let mut modal_hardening_count = 0usize;
    // (score, original_curr, optional original_prev)
    let mut best_candidate: Option<(f64, &str, Option<&str>)> = None;

    for (a_norm, a_orig) in &added {
        let a_tokens = sorted_unique_tokens(a_norm);
        let a_stripped = strip_date_rollforwards(a_norm);
        let a_len = a_tokens.len();
        let mut best_ov = 0.0_f64;
        let mut matched: Option<(f64, &str, &str, &String)> = None;
        for (r_norm, r_orig, r_tokens, r_stripped) in &prev_indexed {
            let r_len = r_tokens.len();
            let max_len = a_len.max(r_len);
            if max_len > 0 {
                let floor = best_ov.max(0.25);
                if (a_len.min(r_len) as f64) < (max_len as f64) * floor {
                    continue;
                }
            }
            let ov = sorted_token_jaccard(&a_tokens, r_tokens);
            if matched.is_none_or(|(bs, _, _, _)| ov > bs) {
                best_ov = ov;
                matched = Some((ov, *r_norm, *r_orig, r_stripped));
            }
        }

        let maturity_ctx =
            item_code == "debt_covenants" || has_maturity_or_deadline_context(a_norm.as_str());
        let (overlap, matched_prev_norm, matched_prev_orig, pure_date_rollforward) = match matched {
            Some((ov, r_norm, r_orig, r_stripped)) if ov >= 0.25 => (
                ov,
                Some(r_norm),
                Some(r_orig),
                !maturity_ctx
                    && !has_maturity_or_deadline_context(r_norm)
                    && r_stripped == &a_stripped,
            ),
            _ => (0.0, None, None, false),
        };

        let score = if pure_date_rollforward {
            0.05
        } else {
            let modal_hardened =
                matched_prev_norm.is_some_and(|r| detect_modal_hardening(r, a_norm.as_str()));
            if modal_hardened {
                modal_hardening_count += 1;
            }
            let numeric_changed =
                matched_prev_norm.is_some_and(|r| has_numeric_threshold_change(r, a_norm.as_str()));
            let (net_severe, net_corr) = classify_net_added_paragraph_risk_keywords_in_section(
                matched_prev_orig,
                a_orig,
                section,
            );
            let net_kw_count = net_severe.len() + net_corr.len();
            for kw in net_severe.into_iter().chain(net_corr) {
                push_unique_kw(&mut risk_keywords, kw);
            }
            let drift_hits = THESIS_DRIFT_TERMS
                .iter()
                .filter(|kw| {
                    let c = count_ascii_word_occurrences(a_norm.as_str(), kw);
                    let p = matched_prev_norm.map_or(0, |pl| count_ascii_word_occurrences(pl, kw));
                    c > p
                })
                .count();
            let kw_hits = net_kw_count + drift_hits;
            let is_new_risk = overlap < 0.25 && a_norm.len() >= 40;
            let raw_signal = 1.0
                + if modal_hardened { 50.0 } else { 0.0 }
                + (kw_hits as f64) * 30.0
                + if numeric_changed { 25.0 } else { 0.0 }
                + if is_new_risk { 20.0 } else { 0.0 };
            section_wt * raw_signal
        };

        if best_candidate.is_none_or(|(best_s, _, _)| score > best_s) {
            best_candidate = Some((score, a_orig.as_str(), matched_prev_orig));
        }
    }

    const EXCERPT_MAX_CHARS: usize = 280;
    let thesis_drift_excerpt = best_candidate.and_then(|(score, a_orig, _)| {
        if score <= 0.5 {
            return None;
        }
        let snippet = clean_prose_excerpt(a_orig, EXCERPT_MAX_CHARS);
        (!snippet.is_empty()).then_some(snippet)
    });
    let excerpt = thesis_drift_excerpt.clone().or_else(|| {
        added.iter().find_map(|(_, p_orig)| {
            let snippet = clean_prose_excerpt(p_orig, EXCERPT_MAX_CHARS);
            (!snippet.is_empty()).then_some(snippet)
        })
    });
    let added_orig: Vec<&String> = added.iter().map(|(_, orig)| *orig).collect();
    let removed_orig: Vec<&String> = removed.iter().map(|(_, orig)| *orig).collect();
    let redline = match best_candidate {
        Some((score, a_orig, Some(r_orig))) if score > 0.5 => {
            let (ca, ca_trunc) = clean_prose_excerpt_checked(a_orig, 320);
            let (cr, cr_trunc) = clean_prose_excerpt_checked(r_orig, 320);
            if !ca.is_empty() && !cr.is_empty() {
                let mut res = compute_redline_tokens(&cr, &ca);
                res.truncated |= ca_trunc || cr_trunc;
                res
            } else {
                pick_best_redline(&removed_orig, &added_orig)
            }
        }
        _ => pick_best_redline(&removed_orig, &added_orig),
    };
    let top_score = best_candidate.map_or(0.0, |(s, _, _)| s);
    let priority_score = if added.is_empty() && removed_count == 0 {
        0.0
    } else {
        let raw =
            top_score + (modal_hardening_count as f64) * 10.0 + (risk_keywords.len() as f64) * 5.0;
        crate::stats::round2(raw)
    };

    SectionDiff {
        item_code,
        added_paragraphs: added.len(),
        removed_paragraphs: removed_count,
        jaccard_churn: crate::stats::math::round3(churn),
        risk_keywords,
        excerpt,
        thesis_drift_excerpt,
        modal_hardening_count,
        priority_score,
        redline_tokens: redline.tokens,
        redline_truncated: redline.truncated,
        raw_added_paragraphs,
        raw_removed_paragraphs,
        suppressed_paragraphs,
    }
}

/// Diffs one section between the previous and current filing text, deriving section context
/// from `item_code`.
#[cfg(test)]
#[must_use]
pub(super) fn diff_section(
    item_code: &'static str,
    prev: &[String],
    curr: &[String],
) -> SectionDiff {
    diff_section_in_context(
        item_code,
        FilingSectionContext::from_item_code(item_code),
        prev,
        curr,
    )
}

/// Returns `true` for Form 10-Q Part II Item 1A stub / Form 10-K incorporation-by-reference
/// boilerplate paragraphs (e.g. "There have been no material changes from the risk factors
/// previously disclosed in our Annual Report on Form 10-K...").
#[must_use]
pub fn is_risk_factors_stub_paragraph(p: &str) -> bool {
    let decoded = decode_html_entities(p);
    let trimmed = decoded.trim();
    if trimmed.is_empty() || trimmed.len() > 650 {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    let has_stub_phrase = [
        "no material changes",
        "have not materially changed",
        "not materially changed",
        "no significant changes",
        "carefully consider the factors discussed",
        "carefully consider the risk factors",
        "incorporated herein by reference",
        "incorporated by reference",
        "other than the risk factors set forth below",
        "other than as set forth below",
        "except as set forth below",
        "in addition to the other information set forth",
        "in addition to the risk factors",
        "supplements the risk factors",
        "updates the risk factors",
    ]
    .iter()
    .any(|cue| low.contains(*cue));
    if !has_stub_phrase {
        return false;
    }
    [
        "10-k",
        "annual report",
        "item 1a",
        "risk factors",
        "previously disclosed",
        "most recent",
    ]
    .iter()
    .any(|ptr| low.contains(*ptr))
}

/// Classifies a Form 10-Q Item 1A Risk Factors body as missing, pure no-change stub,
/// incremental update referencing the 10-K, or full/restated section.
#[must_use]
pub fn classify_risk_factors_body(
    body: &[String],
    prior_annual: Option<&[String]>,
) -> RiskFactorsBodyKind {
    if body.is_empty() {
        return RiskFactorsBodyKind::Missing;
    }
    let has_stub_cue = body.iter().any(|p| is_risk_factors_stub_paragraph(p));
    let substantive: Vec<&String> = body
        .iter()
        .filter(|p| !is_risk_factors_stub_paragraph(p) && classify_diff_excerpt_noise(p).is_none())
        .collect();
    if substantive.is_empty() {
        return if has_stub_cue {
            RiskFactorsBodyKind::PureStub
        } else {
            RiskFactorsBodyKind::Missing
        };
    }
    if !has_stub_cue {
        return RiskFactorsBodyKind::FullSection;
    }
    if let Some(annual) = prior_annual {
        let annual_keys: BTreeSet<String> = substantive_paragraph_keys(annual).collect();
        if !annual_keys.is_empty() {
            let overlap = substantive
                .iter()
                .map(|p| normalize_paragraph_for_diff(p))
                .filter(|k| annual_keys.contains(k))
                .count();
            // If >= 25% of annual paragraphs are carried over or body is at least half the annual
            // corpus, treat as a restated full section rather than an incremental stub update.
            if overlap * 4 >= annual_keys.len() || substantive.len() * 2 >= annual_keys.len() {
                return RiskFactorsBodyKind::FullSection;
            }
            return RiskFactorsBodyKind::IncrementalUpdate;
        }
    }
    if substantive.len() <= 8 {
        RiskFactorsBodyKind::IncrementalUpdate
    } else {
        RiskFactorsBodyKind::FullSection
    }
}

/// Returns `true` when diffing two sequential Form 10-Qs benefits from loading the most recent
/// pre-existing Form 10-K Item 1A baseline (stub/missing/incremental prior 10-Q, incremental
/// current 10-Q, or a newer 10-K filed between `previous` and `current`).
#[must_use]
pub fn needs_annual_risk_factors_baseline(
    current: &FilingText,
    previous: &FilingText,
    prior_annual_filing_date: Option<&str>,
) -> bool {
    let Some(annual_date) = prior_annual_filing_date else {
        return false;
    };
    if annual_date >= current.filing_date.as_str() {
        return false;
    }
    let rf_spec = &QUARTERLY_REPORT_SECTIONS[0];
    let Some((curr_body, _)) = extract_section(&current.lines, rf_spec) else {
        return false;
    };
    let curr_kind = classify_risk_factors_body(&curr_body, None);
    if curr_kind == RiskFactorsBodyKind::PureStub {
        return false;
    }
    if curr_kind == RiskFactorsBodyKind::IncrementalUpdate {
        return true;
    }
    if annual_date > previous.filing_date.as_str() {
        return true;
    }
    let Some((prev_body, _)) = extract_section(&previous.lines, rf_spec) else {
        return true;
    };
    let prev_kind = classify_risk_factors_body(&prev_body, None);
    matches!(
        prev_kind,
        RiskFactorsBodyKind::Missing
            | RiskFactorsBodyKind::PureStub
            | RiskFactorsBodyKind::IncrementalUpdate
    )
}

pub(super) fn non_stub_paragraphs(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .filter(|p| !is_risk_factors_stub_paragraph(p))
        .cloned()
        .collect()
}

/// Builds `effective_curr` for an incremental 10-Q update by keeping unchanged annual paragraphs
/// while dropping any annual paragraph that is superseded by a modified update paragraph
/// (token Jaccard >= 0.25) so net-new keyword and modal-hardening pairing stay intact.
pub(super) fn build_incremental_curr_with_annual(
    annual: &[String],
    curr_updates: &[String],
) -> Vec<String> {
    let update_norm_set: BTreeSet<String> = substantive_paragraph_keys(curr_updates).collect();
    let update_tokens: Vec<Vec<String>> = update_norm_set
        .iter()
        .map(|k| sorted_unique_tokens(k))
        .collect();

    let mut combined = Vec::with_capacity(annual.len() + curr_updates.len());
    for ann_p in annual {
        if classify_diff_excerpt_noise(ann_p).is_some() {
            continue;
        }
        let ann_norm = normalize_paragraph_for_diff(ann_p);
        if ann_norm.is_empty() || update_norm_set.contains(&ann_norm) {
            continue;
        }
        let ann_tok = sorted_unique_tokens(&ann_norm);
        let replaced_by_edit = update_tokens
            .iter()
            .any(|u_tok| sorted_token_jaccard(&ann_tok, u_tok) >= 0.25);
        if !replaced_by_edit {
            combined.push(ann_p.clone());
        }
    }
    combined.extend(curr_updates.iter().cloned());
    combined
}

#[cfg(test)]
#[expect(
    clippy::too_many_lines,
    reason = "test fixtures and scenario assertions exceed production line budget"
)]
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
            report_date: Some("2023-12-31".into()),
            lines: lines(&[
                "Item 1A. Risk Factors",
                "Old risk paragraph about supply chain constraints and tariffs.",
            ]),
        };
        let curr = FilingText {
            accession_no: "0002".into(),
            filing_date: "2025-02-15".into(),
            report_date: Some("2024-12-31".into()),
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
        assert_eq!(r.period_key, "FY2024");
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
            report_date: None,
            lines: prev_lines,
        };
        let curr = FilingText {
            accession_no: "curr".into(),
            filing_date: "2026-02-01".into(),
            report_date: None,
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
            report_date: None,
            lines: lines.clone(),
        };
        let curr = FilingText {
            accession_no: "curr".into(),
            filing_date: "2026-02-01".into(),
            report_date: None,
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
        let prov: serde_json::Value = serde_json::from_str(&rows[0].provenance_json).unwrap();
        assert_eq!(
            prov.get("is_material").and_then(serde_json::Value::as_bool),
            Some(true),
            "quiet truncated_head diff must persist is_material=true in provenance_json"
        );
    }

    #[test]
    fn note_renumbering_and_legal_cross_reference_produce_zero_churn() {
        let prev = lines(&[
            "For a discussion of our legal proceedings, refer to Note 10 - Commitments and Contingencies of the notes to condensed consolidated financial statements (Part I, Item 1 of this Form 10-Q).",
        ]);
        let curr = lines(&[
            "For a discussion of our legal proceedings, refer to Note 11 - Commitments and Contingencies of the notes to condensed consolidated financial statements (Part I, Item 1 of this Form 10-Q).",
        ]);
        let d = diff_section("legal_proceedings", &prev, &curr);
        assert_eq!(d.added_paragraphs, 0);
        assert_eq!(d.removed_paragraphs, 0);
        assert_eq!(d.jaccard_churn, 0.0);
        assert!(d.excerpt.is_none());

        // Even substantive paragraphs mentioning Note 10 -> Note 11 produce zero churn.
        let sub_prev = lines(&[
            "As disclosed in Note 10, our senior credit facility carries a $500 million liquidity covenant.",
        ]);
        let sub_curr = lines(&[
            "As disclosed in Note 11, our senior credit facility carries a $500 million liquidity covenant.",
        ]);
        let d2 = diff_section("debt_covenants", &sub_prev, &sub_curr);
        assert_eq!(d2.added_paragraphs, 0);
        assert_eq!(d2.removed_paragraphs, 0);
        assert_eq!(d2.jaccard_churn, 0.0);
    }

    #[test]
    fn html_tables_and_numeric_table_rows_excluded_while_prose_keeps_casing() {
        let html_prev = r#"
            <html><body>
            <p>Item 2. Management's Discussion and Analysis</p>
            <p>Liquidity and Capital Resources</p>
            <p>As of December 27, 2025, our aggregate principal debt was $3.3 billion.</p>
            <table><tr><th>Line</th><th>2025</th><th>2024</th></tr><tr><td>Long-term operating lease liabilities</td><td>625</td><td>510</td></tr></table>
            </body></html>
        "#;
        let html_curr = r#"
            <html><body>
            <p>Item 2. Management's Discussion and Analysis</p>
            <p>Liquidity and Capital Resources</p>
            <p>As of September 26, 2026, the aggregate principal amount of our debt was $7.1 billion, compared to $3.3 billion as of December 27, 2025, reflecting our issuance of senior notes in four tranches with an aggregate principal amount of $4.75 billion.</p>
            <table><tr><th>Line</th><th>2026</th><th>2025</th></tr><tr><td>Long-term operating lease liabilities</td><td>1,837</td><td>625</td></tr></table>
            </body></html>
        "#;
        let prev_lines = edgar::html_to_prose_lines(html_prev);
        let curr_lines = edgar::html_to_prose_lines(html_curr);
        assert!(!curr_lines.iter().any(|l| l.contains("1,837")));

        // Even if pre-stripped numeric table rows arrive directly, diff_section drops them.
        let mut curr_with_raw_table = curr_lines;
        curr_with_raw_table.push("long-term operating lease liabilities 1,837 625".to_string());
        curr_with_raw_table.push("$ 14,184 $ 14,264 $ 14,309 $ 14,380".to_string());

        let d = diff_section("liquidity", &prev_lines, &curr_with_raw_table);
        assert_eq!(d.added_paragraphs, 1, "only substantive prose should count");
        let excerpt = d.thesis_drift_excerpt.as_deref().unwrap();
        assert!(
            excerpt.starts_with("As of September 26, 2026"),
            "original casing must be preserved: {excerpt}"
        );
        assert!(excerpt.contains("$4.75 billion"), "{excerpt}");
        assert!(!excerpt.contains("1,837"));
    }

    #[test]
    fn new_priority_8k_items_filters_trims_and_dedups_against_history() {
        let current = vec![
            " 2.03 ".to_string(),
            "7.01".to_string(), // non-priority Regulation FD
            "4.02".to_string(),
            "9.01".to_string(),  // non-priority exhibits
            " 4.02".to_string(), // duplicate after trim
            "1.05".to_string(),
        ];
        let hist_1 = vec!["1.05".to_string(), "7.01".to_string()];
        let hist_2 = vec![" 2.03".to_string()];
        let new_items = new_priority_8k_items(&current, &[&hist_1, &hist_2]);
        assert_eq!(new_items, vec!["4.02".to_string()]);
    }

    #[test]
    fn redline_tokens_track_80_word_and_320_char_truncation_and_legacy_provenance() {
        let short = compute_redline_tokens("alpha beta gamma", "alpha delta gamma");
        assert!(!short.truncated);
        assert!(
            short
                .tokens
                .iter()
                .any(|t| t.kind == RedlineKind::Removed && t.text == "beta")
        );
        assert!(
            short
                .tokens
                .iter()
                .any(|t| t.kind == RedlineKind::Added && t.text == "delta")
        );

        let words_90: String = (0..90)
            .map(|i| format!("w{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let over_80 = compute_redline_tokens("alpha beta", &words_90);
        assert!(
            over_80.truncated,
            "redline >80 words on added side must flag truncated"
        );

        // Over 320 chars but well under 80 words triggers excerpt clipping in diff_section.
        let long_words_prev = (0..18)
            .map(|i| format!("regulatorycomplianceword{i:02}"))
            .collect::<Vec<_>>()
            .join(" ");
        let long_words_curr = (0..18)
            .map(|i| {
                if i == 17 {
                    format!("modifiedcomplianceword{i:02}")
                } else {
                    format!("regulatorycomplianceword{i:02}")
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        let section_diff = diff_section(
            "risk_factors",
            &["Item 1A. Risk Factors".to_string(), long_words_prev],
            &["Item 1A. Risk Factors".to_string(), long_words_curr],
        );
        assert!(
            section_diff.redline_truncated,
            "320-char excerpt clipping must propagate into SectionDiff.redline_truncated"
        );

        // Legacy cached provenance JSON omitting `redline_truncated` defaults to `false`.
        let legacy_prov = r#"{"redline_tokens":[{"kind":"added","text":"Added clause."}]}"#;
        let parsed_legacy = parse_redline_from_provenance(legacy_prov);
        assert!(!parsed_legacy.truncated);
        assert_eq!(parsed_legacy.tokens.len(), 1);
        assert_eq!(parsed_legacy.tokens[0].text, "Added clause.");

        // New cached provenance JSON with `redline_truncated: true` preserves the flag.
        let truncated_prov =
            r#"{"redline_truncated":true,"redline_tokens":[{"kind":"unchanged","text":"Base"}]}"#;
        let parsed_truncated = parse_redline_from_provenance(truncated_prov);
        assert!(parsed_truncated.truncated);
        assert_eq!(parsed_truncated.tokens.len(), 1);

        // Malformed JSON falls back safely to empty & non-truncated.
        let malformed = parse_redline_from_provenance("{not valid json");
        assert!(!malformed.truncated);
        assert!(malformed.tokens.is_empty());
    }

    #[test]
    fn test_modal_vs_realized_filing_risk_keywords() {
        let modal_only = "A ransomware attack or customer default could result in potential asset impairment across our channels.";
        let (severe_modal, corr_modal) = classify_paragraph_risk_keywords(modal_only);
        assert!(
            severe_modal.is_empty(),
            "Hypothetical modal boilerplate must emit zero severe keywords: {severe_modal:?}"
        );
        assert!(
            corr_modal.contains(&"ransomware")
                && corr_modal.contains(&"default")
                && corr_modal.contains(&"impairment"),
            "Bare Tier-2 terms must be relegated to corroborating bucket: {corr_modal:?}"
        );
        for kw in &corr_modal {
            assert!(
                !crate::stats::is_severe_filing_distress_keyword(kw),
                "Modal keyword '{kw}' must not fire SevereFilingDistressKeywords"
            );
        }

        let concrete = "We identified a material weakness in internal control over financial reporting and received an SEC subpoena. Separately, we recorded an impairment charge of $50M and received a notice of default.";
        let (severe_concrete, corr_concrete) = classify_paragraph_risk_keywords(concrete);
        assert!(
            severe_concrete.contains(&"material weakness")
                && severe_concrete.contains(&"subpoena")
                && severe_concrete.contains(&"impairment charge")
                && severe_concrete.contains(&"notice of default"),
            "Concrete Tier-1 and realized Tier-2 disclosures must classify severe: {severe_concrete:?}"
        );
        assert!(
            corr_concrete.is_empty(),
            "Realized non-modal sentences should not leak duplicate bare Tier-2 terms: {corr_concrete:?}"
        );
        for kw in &severe_concrete {
            assert!(
                crate::stats::is_severe_filing_distress_keyword(kw),
                "Realized keyword '{kw}' must satisfy is_severe_filing_distress_keyword"
            );
        }
    }

    #[test]
    fn modified_paragraph_suppresses_preexisting_distress_and_word_boundary_noise() {
        // Routine governance wording edit in a paragraph that already contained pre-existing
        // risk nouns must NOT emit `risk_keywords` or false-positive distress triggers.
        let prev = FilingText {
            accession_no: "0001-25-000010".into(),
            filing_date: "2025-11-01".into(),
            report_date: Some("2025-09-30".into()),
            lines: lines(&[
                "ITEM 1A. RISK FACTORS",
                "Our decentralized insurance subsidiaries hold statutory reserves against catastrophe default or customer insolvency events, and we may repurchase shares whenever the Chairman of the Board believes the repurchase price is below intrinsic value.",
            ]),
        };
        let curr_benign = FilingText {
            accession_no: "0001-26-000010".into(),
            filing_date: "2026-11-01".into(),
            report_date: Some("2026-09-30".into()),
            lines: lines(&[
                "ITEM 1A. RISK FACTORS",
                "Our decentralized insurance subsidiaries hold statutory reserves against catastrophe default or customer insolvency events, and we may repurchase shares whenever the CEO, in consultation with the Chairman of the Board, believes the repurchase price is below intrinsic value.",
            ]),
        };
        let benign_rows = compute_filing_text_diffs(
            "TEST",
            "10-Q",
            QUARTERLY_REPORT_SECTIONS,
            &curr_benign,
            Some(&prev),
        );
        assert_eq!(benign_rows.len(), 1);
        assert_eq!(
            benign_rows[0].risk_keywords, None,
            "routine governance edit must not re-trigger pre-existing distress tokens: {:?}",
            benign_rows[0].risk_keywords
        );

        // True-positive control: genuinely new distress language added into the modified paragraph.
        let curr_distress = FilingText {
            accession_no: "0001-26-000011".into(),
            filing_date: "2026-11-01".into(),
            report_date: Some("2026-09-30".into()),
            lines: lines(&[
                "ITEM 1A. RISK FACTORS",
                "Our decentralized insurance subsidiaries hold statutory reserves against catastrophe default or customer insolvency events, and we may repurchase shares whenever the CEO, in consultation with the Chairman of the Board, believes the repurchase price is below intrinsic value. Subsequent to quarter-end, we experienced a covenant breach and liquidity crisis raising substantial doubt about our ability to continue as a going concern.",
            ]),
        };
        let distress_rows = compute_filing_text_diffs(
            "TEST",
            "10-Q",
            QUARTERLY_REPORT_SECTIONS,
            &curr_distress,
            Some(&prev),
        );
        let kws = distress_rows[0]
            .risk_keywords
            .as_deref()
            .expect("net-newly-added distress language must fire");
        assert!(kws.contains("going concern"), "{kws}");
        assert!(kws.contains("covenant breach"), "{kws}");
        assert!(kws.contains("liquidity crisis"), "{kws}");
        assert!(
            !kws.contains("insolvency"),
            "pre-existing insolvency token must remain suppressed: {kws}"
        );

        // Word-boundary control: substrings inside unrelated words must not match.
        let (sev_sub, corr_sub) = classify_paragraph_risk_keywords(
            "The nondefaulting counterparty avoided prebankruptcy restructuring.",
        );
        assert!(sev_sub.is_empty(), "{sev_sub:?}");
        assert!(corr_sub.is_empty(), "{corr_sub:?}");
    }

    #[test]
    fn modal_to_realized_transition_emits_severe_even_with_common_verbs() {
        let (sev_default, corr_default) = classify_net_added_paragraph_risk_keywords(
            Some(
                "If our liquidity deteriorates, we could receive a notice of default from our lenders.",
            ),
            "In March 2026, we received a notice of default from our lenders.",
        );
        assert!(
            sev_default.contains(&"notice of default"),
            "{sev_default:?}"
        );
        assert!(corr_default.is_empty(), "{corr_default:?}");

        let (sev_impair, corr_impair) = classify_net_added_paragraph_risk_keywords(
            Some("If market values decline, we may record an impairment loss on our goodwill."),
            "During Q3 2026, we recorded an impairment loss on our goodwill.",
        );
        assert!(sev_impair.contains(&"impairment loss"), "{sev_impair:?}");
        assert!(corr_impair.is_empty(), "{corr_impair:?}");

        let (sev_unchanged, corr_unchanged) = classify_net_added_paragraph_risk_keywords(
            Some(
                "If our liquidity deteriorates, we could receive a notice of default from our lenders. We may repurchase shares after consulting the Chairman.",
            ),
            "If our liquidity deteriorates, we could receive a notice of default from our lenders. We may repurchase shares after the CEO consults the Chairman.",
        );
        assert!(sev_unchanged.is_empty(), "{sev_unchanged:?}");
        assert!(corr_unchanged.is_empty(), "{corr_unchanged:?}");
    }

    #[test]
    fn tier1_hypothetical_negated_remediated_and_counterparty_guards_preserve_realized_recall() {
        // (a) Hypothetical Item 1A Risk Factor boilerplate must NOT promote Tier-1 keywords.
        let hypothetical_cases = [
            "If suppliers or customers experience insolvency or bankruptcy, our collections and supply chain could be harmed.",
            "If we identify a material weakness in internal control over financial reporting in the future, investor confidence could decline.",
            "We may receive a subpoena in the ordinary course of business or face regulatory inquiries.",
            "Failure to maintain effective internal controls can lead to a material weakness and a restatement.",
            "From time to time we receive subpoenas and regulatory inquiries in connection with industry reviews.",
        ];
        for text in hypothetical_cases {
            let (sev, corr) = classify_paragraph_risk_keywords_in_section(
                text,
                FilingSectionContext::RiskFactors,
            );
            assert!(
                sev.is_empty(),
                "hypothetical Item 1A boilerplate must emit zero severe keywords for '{text}': {sev:?}"
            );
            assert!(
                corr.is_empty(),
                "hypothetical Tier-1 boilerplate must not pollute corroborating keywords for '{text}': {corr:?}"
            );
        }

        // (b) Clean/negated audit statements and completed remediation disclosures must suppress.
        let negated_or_remediated = [
            "Management concluded that no material weakness was identified in internal control over financial reporting as of December 31, 2026.",
            "Management concluded there is not substantial doubt about our ability to continue as a going concern.",
            "We are not in default and no events of default have occurred under our senior credit facility.",
            "No impairment charges were recorded during fiscal 2026 and we have not experienced any data breach.",
            "The previously identified material weakness in revenue recognition has been fully remediated as of year-end.",
        ];
        for text in negated_or_remediated {
            let (sev, corr) =
                classify_paragraph_risk_keywords_in_section(text, FilingSectionContext::Mda);
            assert!(
                sev.is_empty() && corr.is_empty(),
                "negated/remediated statement must emit zero keywords for '{text}': sev={sev:?}, corr={corr:?}"
            );
        }

        // Incomplete remediation and contrast clauses MUST preserve recall on active distress.
        let (sev_incomplete, _) = classify_paragraph_risk_keywords_in_section(
            "We identified a material weakness in IT general controls that has not yet been remediated and our remediation plan remains ongoing.",
            FilingSectionContext::Mda,
        );
        assert!(
            sev_incomplete.contains(&"material weakness"),
            "active unremediated material weakness must fire: {sev_incomplete:?}"
        );

        let (sev_mixed, _) = classify_paragraph_risk_keywords_in_section(
            "Although we remediated the 2024 material weakness, we identified a new material weakness in Q3 2026.",
            FilingSectionContext::Mda,
        );
        assert!(
            sev_mixed.contains(&"material weakness"),
            "contrast clause introducing a new material weakness must fire: {sev_mixed:?}"
        );

        // (c) Third-party counterparty attribution must suppress issuer severe gate, while
        //     issuer distress caused by losing a customer must still fire.
        let counterparty_cases = [
            "A major tenant filed for bankruptcy during the third quarter, reducing rental income.",
            "Insolvency or bankruptcy of one or more of our foundry suppliers disrupted wafer deliveries.",
            "A third-party vendor experienced a cybersecurity incident and data breach.",
        ];
        for text in counterparty_cases {
            let (sev, _) = classify_paragraph_risk_keywords_in_section(
                text,
                FilingSectionContext::RiskFactors,
            );
            assert!(
                sev.is_empty(),
                "counterparty distress must not fire issuer severe gate for '{text}': {sev:?}"
            );
        }

        let (sev_customer_caused, _) = classify_paragraph_risk_keywords_in_section(
            "Due to the loss of a key customer, we experienced a covenant breach and received a notice of default.",
            FilingSectionContext::DebtCovenants,
        );
        assert!(
            sev_customer_caused.contains(&"covenant breach")
                && sev_customer_caused.contains(&"notice of default"),
            "issuer covenant breach caused by customer loss must still fire: {sev_customer_caused:?}"
        );

        // (d) Section context: DEF 14A Rule 10D-1 clawback policy boilerplate vs. realized restatement,
        //     and 8-K Item 4.02 non-reliance phrasing containing "should".
        let (sev_proxy_policy, _) = classify_paragraph_risk_keywords_in_section(
            "Our clawback policy provides for the recovery of erroneously awarded incentive-based compensation following an accounting restatement.",
            FilingSectionContext::Proxy,
        );
        assert!(
            sev_proxy_policy.is_empty(),
            "DEF 14A Rule 10D-1 policy prose must not emit severe restatement: {sev_proxy_policy:?}"
        );

        let (sev_proxy_realized, _) = classify_paragraph_risk_keywords_in_section(
            "In 2026, the Company restated its financial statements and recouped $2.4 million due to the restatement.",
            FilingSectionContext::Proxy,
        );
        assert!(
            sev_proxy_realized.contains(&"restatement"),
            "DEF 14A realized restatement disclosure must fire: {sev_proxy_realized:?}"
        );

        let (sev_402, _) = classify_paragraph_risk_keywords_in_section(
            "Our Audit Committee concluded that previously issued financial statements should no longer be relied upon due to an error requiring a restatement.",
            FilingSectionContext::CurrentReport8k,
        );
        assert!(
            sev_402.contains(&"restatement"),
            "Item 4.02 'should no longer be relied upon' restatement must fire: {sev_402:?}"
        );

        // (e) 100% recall on realized issuer distress (including mixed realized + modal clauses & plurals).
        let realized_expectations: &[(&str, FilingSectionContext, &[&str])] = &[
            (
                "We identified a material weakness in internal control over financial reporting, which could adversely affect our stock price.",
                FilingSectionContext::RiskFactors,
                &["material weakness"],
            ),
            (
                "These conditions raise substantial doubt about our ability to continue as a going concern, and we may be unable to obtain financing.",
                FilingSectionContext::Mda,
                &["substantial doubt", "going concern"],
            ),
            (
                "We received a subpoena from the DOJ and SEC and cannot predict what actions regulators may take.",
                FilingSectionContext::LegalProceedings,
                &["subpoena"],
            ),
            (
                "We experienced a covenant breach under our senior credit facility, which could result in acceleration.",
                FilingSectionContext::DebtCovenants,
                &["covenant breach"],
            ),
            (
                "We identified material weaknesses in internal controls and received subpoenas from the SEC.",
                FilingSectionContext::Mda,
                &["material weakness", "subpoena"],
            ),
        ];
        for (text, ctx, expected) in realized_expectations {
            let (sev, _) = classify_paragraph_risk_keywords_in_section(text, *ctx);
            for kw in *expected {
                assert!(
                    sev.contains(kw),
                    "realized issuer distress '{kw}' missed in '{text}': {sev:?}"
                );
            }
        }

        // Modal-to-realized Tier-1 transition must fire via net-added classifier.
        let (net_sev, net_corr) = classify_net_added_paragraph_risk_keywords_in_section(
            Some("If we identify a material weakness in ICFR, our stock price could decline."),
            "In Q3 2026, we identified a material weakness in ICFR.",
            FilingSectionContext::RiskFactors,
        );
        assert_eq!(
            net_sev,
            vec!["material weakness"],
            "modal-to-realized Tier-1 transition must fire"
        );
        assert!(
            net_corr.is_empty(),
            "realized Tier-1 transition must not duplicate into corroborating: {net_corr:?}"
        );
    }

    #[test]
    fn quarterly_stub_to_full_restatement_uses_10k_baseline_and_catches_new_risks() {
        let ten_k_paragraphs = [
            "Demand for our accelerated computing platforms depends on hyperscaler capital expenditure cycles across global markets.",
            "If suppliers or customers experience insolvency or bankruptcy, our collections and supply chain could be disrupted.",
            "Export control restrictions and licensing rules may limit our ability to ship products into restricted regions.",
            "If we identify a material weakness in internal control over financial reporting, investor confidence could decline.",
            "Concentration among semiconductor foundry partners could constrain supply during periods of rapid demand growth.",
        ];
        let mut annual_lines = vec!["Item 1A. Risk Factors".to_string()];
        annual_lines.extend(ten_k_paragraphs.iter().map(|s| (*s).to_string()));
        let annual_10k = FilingText {
            accession_no: "0001-26-000010".into(),
            filing_date: "2026-02-26".into(),
            report_date: Some("2026-01-25".into()),
            lines: annual_lines,
        };

        // Prior 10-Q[1]: classic 1-paragraph "no material changes" stub.
        let stub_q1 = FilingText {
            accession_no: "0001-26-000020".into(),
            filing_date: "2026-05-28".into(),
            report_date: Some("2026-04-26".into()),
            lines: lines(&[
                "Item 1A. Risk Factors",
                "There have been no material changes from the risk factors previously disclosed in Part I, Item 1A of our Annual Report on Form 10-K for the fiscal year ended January 25, 2026.",
            ]),
        };

        // Current 10-Q[0]: restates full 10-K Item 1A verbatim with zero genuinely new paragraphs.
        let mut restated_q2_lines = vec!["Item 1A. Risk Factors".to_string()];
        restated_q2_lines.extend(ten_k_paragraphs.iter().map(|s| (*s).to_string()));
        let restated_q2 = FilingText {
            accession_no: "0001-26-000030".into(),
            filing_date: "2026-08-27".into(),
            report_date: Some("2026-07-26".into()),
            lines: restated_q2_lines.clone(),
        };

        assert!(
            needs_annual_risk_factors_baseline(
                &restated_q2,
                &stub_q1,
                Some(annual_10k.filing_date.as_str())
            ),
            "stub 10-Q -> full 10-Q must request pre-existing 10-K baseline"
        );

        let rows_verbatim = compute_filing_text_diffs_with_annual_baseline(
            "TEST",
            "10-Q",
            QUARTERLY_REPORT_SECTIONS,
            &restated_q2,
            Some(&stub_q1),
            Some(&annual_10k),
        );
        assert_eq!(rows_verbatim.len(), 1, "expected 1 risk_factors row");
        let r_verb = &rows_verbatim[0];
        assert_eq!(
            r_verb.added_paragraphs, 0,
            "carried-over 10-K risk factors must not count as added"
        );
        assert_eq!(
            r_verb.removed_paragraphs, 0,
            "carried-over 10-K risk factors must not count as removed"
        );
        assert_eq!(
            r_verb.jaccard_churn,
            Some(0.0),
            "stub-to-full verbatim 10-K restatement must yield 0.0 churn"
        );
        assert_eq!(
            r_verb.risk_keywords, None,
            "carried-over hypothetical boilerplate must emit no risk keywords"
        );
        assert!(
            r_verb
                .provenance_json
                .contains("\"risk_factors_baseline_mode\":\"prior_10q_supplemented_with_10k\""),
            "provenance must record annual-supplemented baseline mode: {}",
            r_verb.provenance_json
        );

        // Without annual fallback, stub baseline must NOT fabricate synthetic 1.0 churn.
        let rows_no_fallback = compute_filing_text_diffs_with_annual_baseline(
            "TEST",
            "10-Q",
            QUARTERLY_REPORT_SECTIONS,
            &restated_q2,
            Some(&stub_q1),
            None,
        );
        assert_eq!(
            rows_no_fallback[0].jaccard_churn, None,
            "stub prior without 10-K fallback must suppress synthetic churn"
        );
        assert_eq!(
            rows_no_fallback[0].extraction_confidence, "prior_missing",
            "stub prior without 10-K fallback must mark prior_missing"
        );

        // Genuinely new intra-year realized distress paragraph added alongside restated 10-K paragraphs.
        let mut q2_with_new_risk_lines = restated_q2_lines;
        q2_with_new_risk_lines.push(
            "In July 2026, we experienced a covenant breach under our term loan and received a subpoena from the SEC."
                .to_string(),
        );
        let q2_with_new_risk = FilingText {
            accession_no: "0001-26-000031".into(),
            filing_date: "2026-08-27".into(),
            report_date: Some("2026-07-26".into()),
            lines: q2_with_new_risk_lines,
        };
        let rows_new_risk = compute_filing_text_diffs_with_annual_baseline(
            "TEST",
            "10-Q",
            QUARTERLY_REPORT_SECTIONS,
            &q2_with_new_risk,
            Some(&stub_q1),
            Some(&annual_10k),
        );
        let r_new = &rows_new_risk[0];
        assert_eq!(
            r_new.added_paragraphs, 1,
            "only the 1 genuinely new intra-year risk paragraph should count as added"
        );
        assert_eq!(
            r_new.removed_paragraphs, 0,
            "no 10-K risk paragraphs were removed"
        );
        assert!(
            r_new.jaccard_churn.is_some_and(|c| c < 0.25),
            "single added paragraph against 5 carried-over 10-K paragraphs must have low churn: {:?}",
            r_new.jaccard_churn
        );
        let kws = r_new
            .risk_keywords
            .as_deref()
            .expect("genuinely new realized distress paragraph must emit risk keywords");
        assert!(
            kws.contains("covenant breach") && kws.contains("subpoena"),
            "genuinely new covenant breach & subpoena must fire: {kws}"
        );
        assert!(
            !kws.contains("insolvency") && !kws.contains("bankruptcy"),
            "carried-over hypothetical counterparty terms must remain suppressed: {kws}"
        );

        // Reverse direction: full 10-Q[1] -> pure "no material changes" stub 10-Q[0] must yield 0 churn.
        let rows_full_to_stub = compute_filing_text_diffs_with_annual_baseline(
            "TEST",
            "10-Q",
            QUARTERLY_REPORT_SECTIONS,
            &stub_q1,
            Some(&restated_q2),
            Some(&annual_10k),
        );
        assert_eq!(
            rows_full_to_stub[0].added_paragraphs, 0,
            "full-to-stub must report 0 added"
        );
        assert_eq!(
            rows_full_to_stub[0].removed_paragraphs, 0,
            "full-to-stub must report 0 removed"
        );
        assert_eq!(
            rows_full_to_stub[0].jaccard_churn,
            Some(0.0),
            "full-to-stub must report 0.0 churn"
        );
        assert!(
            rows_full_to_stub[0]
                .provenance_json
                .contains("\"is_material\":false"),
            "full-to-stub no-change affirmation must set is_material=false: {}",
            rows_full_to_stub[0].provenance_json
        );

        // Incremental 10-Q update referencing 10-K: 1 modified 10-K paragraph hardening from modal to realized.
        let incremental_q2 = FilingText {
            accession_no: "0001-26-000032".into(),
            filing_date: "2026-08-27".into(),
            report_date: Some("2026-07-26".into()),
            lines: lines(&[
                "Item 1A. Risk Factors",
                "Other than as set forth below, there have been no material changes from the risk factors previously disclosed in our Annual Report on Form 10-K.",
                "Export control restrictions and licensing rules have adversely affected our ability to ship products into restricted regions.",
            ]),
        };
        let rows_inc = compute_filing_text_diffs_with_annual_baseline(
            "TEST",
            "10-Q",
            QUARTERLY_REPORT_SECTIONS,
            &incremental_q2,
            Some(&stub_q1),
            Some(&annual_10k),
        );
        assert_eq!(
            rows_inc[0].added_paragraphs, 1,
            "incremental 10-Q update must count only the 1 updated paragraph as added"
        );
        assert_eq!(
            rows_inc[0].removed_paragraphs, 1,
            "superseded 10-K paragraph must pair as removed for redline/modal hardening"
        );
        assert!(
            rows_inc[0].modal_hardening_count >= 1,
            "modal hardening against superseded 10-K paragraph must be detected"
        );
        assert!(
            rows_inc[0].jaccard_churn.is_some_and(|c| c < 0.40),
            "incremental update against 10-K must not fabricate 1.0 churn: {:?}",
            rows_inc[0].jaccard_churn
        );
    }

    #[test]
    fn section_boundaries_prevent_def14a_bleed_toc_capture_and_false_truncation() {
        // 1. DEF 14A clawback stops cleanly at Proposal / Director Compensation boundaries
        //    and ignores long TOC entries ending with page numbers.
        let proxy_lines = lines(&[
            "Table of Contents",
            "Compensation Discussion and Analysis 24",
            "Overview of Our Fiscal 2026 Pay for Performance Governance Framework 26",
            "Clawback Policy 55",
            "Director Compensation 60",
            "Compensation Recoupment (Clawback) Policy",
            "Our clawback policy provides for recovery of erroneously awarded compensation following an accounting restatement.",
            "Proposal 3: Ratification of Independent Registered Public Accounting Firm",
            "The Audit Committee has appointed our independent registered public accounting firm for fiscal 2027.",
        ]);
        let (clawback, clawback_trunc) =
            extract_section(&proxy_lines, &PROXY_SECTIONS[3]).expect("clawback extracted");
        assert!(
            !clawback_trunc,
            "bounded clawback section must not truncate"
        );
        assert_eq!(
            clawback.len(),
            1,
            "DEF 14A clawback must stop at Proposal 3 and not bleed through proxy: {clawback:?}"
        );
        assert!(
            clawback[0].contains("clawback policy"),
            "must extract real clawback body rather than TOC entry: {clawback:?}"
        );

        // 2. 10-K Item 1A Risk Factors must NOT truncate early on subheadings like "Going Concern"
        //    or "Credit Facilities", and must support standalone "Item 1A" heading lines.
        let ten_k_lines = lines(&[
            "Item 1A",
            "Risk Factors",
            "General macroeconomic volatility may impact demand across customer segments.",
            "Going Concern",
            "Recurring operating losses raise substantial doubt about our ability to continue as a going concern.",
            "Credit Facilities",
            "We experienced a covenant breach under our senior revolving credit facility in Q4.",
            "Item 1B. Unresolved Staff Comments",
            "None.",
        ]);
        let (rf, rf_trunc) =
            extract_section(&ten_k_lines, &ANNUAL_REPORT_SECTIONS[0]).expect("risk_factors");
        assert!(!rf_trunc, "short risk factors must not truncate");
        assert_eq!(
            rf.len(),
            3,
            "Item 1A must continue past 'Going Concern' and 'Credit Facilities' subheadings: {rf:?}"
        );
        assert!(
            rf.iter().any(|l| l.contains("covenant breach")),
            "paragraphs after Credit Facilities subheading inside Item 1A must be preserved: {rf:?}"
        );

        // 3. Item 7A must NOT falsely match Item 7 (MD&A).
        let item7a_only = lines(&[
            "Item 7A. Quantitative and Qualitative Disclosures About Market Risk",
            "We are exposed to market risk related to changes in foreign currency exchange rates.",
        ]);
        assert!(
            extract_section(&item7a_only, &ANNUAL_REPORT_SECTIONS[2]).is_none(),
            "Item 7A heading must not match Item 7 MD&A"
        );

        // 4. Exact SECTION_LINE_CAP lines immediately followed by next Item boundary must NOT
        //    falsely mark truncated_head.
        let mut exact_cap = vec!["Item 1A. Risk Factors".to_string()];
        for i in 0..SECTION_LINE_CAP {
            exact_cap.push(format!(
                "Risk factor number {i} involves normal operating competition across markets."
            ));
        }
        exact_cap.push("Item 1B. Unresolved Staff Comments".to_string());
        exact_cap.push("We have no unresolved SEC staff comments at this time.".to_string());
        let (exact_body, exact_trunc) =
            extract_section(&exact_cap, &ANNUAL_REPORT_SECTIONS[0]).expect("exact cap");
        assert_eq!(
            exact_body.len(),
            SECTION_LINE_CAP,
            "all SECTION_LINE_CAP paragraphs should be extracted"
        );
        assert!(
            !exact_trunc,
            "exact cap immediately followed by next section boundary must not set truncated_head"
        );
    }

    #[test]
    fn sentence_splitter_and_modal_hardening_handle_decimals_and_negation() {
        let (sev, _) = classify_paragraph_risk_keywords_in_section(
            "If conditions worsen, we may record a $50.5 million impairment charge in the U.S. market.",
            FilingSectionContext::RiskFactors,
        );
        assert!(
            sev.is_empty(),
            "decimal/initialism must not sever modal guard: {sev:?}"
        );

        assert!(!detect_modal_hardening(
            "We may experience supply chain delays.",
            "We have not experienced supply chain delays."
        ));
        assert!(!detect_modal_hardening(
            "We have controls that may detect errors or could limit loss.",
            "We have controls that may detect errors and limit loss."
        ));
    }
}
