//! Orthogonal contrarian regime and forensic-gate state machine.
//!
//! Decomposes classification into four pure, independently testable axes:
//! 1. [`ValuationState`] (multi-metric with partial-data fallback; no drawdown/consensus override)
//! 2. [`CrowdState`] (strictly baseline-relative 90-day telemetry; raw rank never triggers crowding)
//! 3. [`ForensicGateAssessment`] (valuation-agnostic accounting, SBC/FCF, dilution, debt, and filing gate)
//! 4. [`ConfidenceCap`] (monotonic ceiling when telemetry is missing or degraded)

use chrono::NaiveDate;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::db::repo::SecAcuteEventKind;

use super::classifications::{
    ConfidenceCap, ContrarianConvictionTier, ContrarianRegime, ContrarianRegimeAssessment,
    CrowdState, ForensicTrigger, ValuationState,
};
use super::flags::{
    CROWD_TELEMETRY_MAX_AGE_DAYS, EmpiricalFlagInputs, eps_revision_direction, is_date_within_age,
    is_heavy_discretionary_selling, is_high_sbc_burn, is_optional_date_fresh, is_piotroski_weak,
    is_wiki_spiking, is_wiki_suppressed, material_filing_diff_keywords,
};
use super::forensics::{
    BENEISH_CLEAN_AQI_MAX, BENEISH_CLEAN_DEPI_MAX, BENEISH_CLEAN_DSRI_MAX, BENEISH_CLEAN_GMI_MAX,
    BENEISH_HYPERGROWTH_OCF_TO_NI_MIN, BENEISH_HYPERGROWTH_SGI_BASELINE,
    BENEISH_HYPERGROWTH_SGI_MIN, BENEISH_HYPERGROWTH_TATA_CAP, BeneishComponents, ForensicsStats,
};
use super::valuation::{PeSuppressionReason, SuppressedMetric, ValuationStats};
use super::{DilutionBand, MetricStatus, MetricValue, RefinancingTier};

/// Centralized numerical cutoffs for the orthogonal regime & forensic gate state machine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegimeThresholds {
    /// Minimum EV/EBITDA multiple that independently establishes `ValuationState::Rich`.
    pub rich_ev_ebitda_min: f64,
    /// Minimum P/B multiple that independently establishes `ValuationState::Rich`.
    pub rich_pb_min: f64,
    /// Minimum forward or trailing P/E that establishes `Rich` absent a cheap anchor.
    pub rich_pe_min: f64,
    /// Minimum 5-year historical multiple percentile paired with elevated absolute multiples.
    pub rich_5y_pctl_min: f64,
    /// Minimum EV/EBITDA when paired with `rich_5y_pctl_min`.
    pub rich_pctl_ev_ebitda_floor: f64,
    /// Minimum P/B when paired with `rich_5y_pctl_min`.
    pub rich_pctl_pb_floor: f64,
    /// Minimum forward P/E when paired with `rich_5y_pctl_min`.
    pub rich_pctl_fwd_pe_floor: f64,
    /// Maximum FCF yield (%) when paired with elevated P/B or EV/EBITDA to establish `Rich`.
    pub rich_low_fcf_yield_max_pct: f64,
    pub rich_low_fcf_pb_floor: f64,
    pub rich_low_fcf_ev_ebitda_floor: f64,
    /// Cheap-valuation anchors that block cyclical/trough P/E spikes from classifying `Rich`.
    pub cheap_anchor_pb_max: f64,
    pub cheap_anchor_fcf_yield_min_pct: f64,
    pub cheap_anchor_ev_ebitda_max: f64,
    pub cheap_anchor_pe_max: f64,
    /// Hard P/B ceiling where deep-book cyclicals bypass the 25x EV/EBITDA `Rich` floor.
    pub hard_value_pb_max: f64,
    /// Thresholds for `ValuationState::Cheap` (when not `Rich`).
    pub cheap_5y_pctl_max: f64,
    pub cheap_pctl_ev_ebitda_max: f64,
    pub cheap_pctl_pe_max: f64,
    pub cheap_pctl_pb_max: f64,
    pub cheap_pctl_fcf_yield_min_pct: f64,
    pub cheap_pctl_veto_pe_min: f64,
    pub cheap_pctl_veto_ev_ebitda_min: f64,
    pub cheap_pctl_veto_pb_min: f64,
    pub cheap_pb_lt: f64,
    pub cheap_fcf_yield_min_pct: f64,
    pub cheap_ev_ebitda_max: f64,
    /// Thresholds for `CrowdState`.
    pub crowd_wiki_pctl_min: f64,
    pub crowd_retail_pctl_min: f64,
    pub crowd_retail_mentions_min: i64,
    pub crowd_news_pctl_min: f64,
    pub crowd_news_clusters_min: usize,
    pub crowd_cooling_ratio_lt: f64,
    pub crowd_cooling_wiki_pctl_max: f64,
    pub crowd_cooling_pctl_max: f64,
    /// Thresholds for `ForensicGateAssessment`.
    pub sloan_elevated_min_ratio: f64,
    pub sloan_high_min_ratio: f64,
    pub beneish_grey_gt: f64,
    pub beneish_manipulation_gt: f64,
    pub wc_divergence_min_pp: f64,
    pub wc_divergence_min_days: f64,
    pub high_risk_churn_min: f64,
    pub debt_obligation_acute_window_days: i64,
    pub material_debt_to_ev_min: f64,
    pub material_debt_principal_ratio_min: f64,
}

impl RegimeThresholds {
    pub const DEFAULT: Self = Self {
        rich_ev_ebitda_min: 25.0,
        rich_pb_min: 8.0,
        rich_pe_min: 45.0,
        rich_5y_pctl_min: 75.0,
        rich_pctl_ev_ebitda_floor: 14.0,
        rich_pctl_pb_floor: 2.5,
        rich_pctl_fwd_pe_floor: 22.0,
        rich_low_fcf_yield_max_pct: 1.0,
        rich_low_fcf_pb_floor: 4.0,
        rich_low_fcf_ev_ebitda_floor: 20.0,
        cheap_anchor_pb_max: 1.2,
        cheap_anchor_fcf_yield_min_pct: 7.0,
        cheap_anchor_ev_ebitda_max: 8.0,
        cheap_anchor_pe_max: 12.0,
        hard_value_pb_max: 1.0,
        cheap_5y_pctl_max: 25.0,
        cheap_pctl_ev_ebitda_max: 14.0,
        cheap_pctl_pe_max: 16.0,
        cheap_pctl_pb_max: 1.8,
        cheap_pctl_fcf_yield_min_pct: 4.5,
        cheap_pctl_veto_pe_min: 25.0,
        cheap_pctl_veto_ev_ebitda_min: 18.0,
        cheap_pctl_veto_pb_min: 4.0,
        cheap_pb_lt: 1.0,
        cheap_fcf_yield_min_pct: 8.0,
        cheap_ev_ebitda_max: 7.0,
        crowd_wiki_pctl_min: 80.0,
        crowd_retail_pctl_min: 75.0,
        crowd_retail_mentions_min: 5,
        crowd_news_pctl_min: 90.0,
        crowd_news_clusters_min: 4,
        crowd_cooling_ratio_lt: 0.75,
        crowd_cooling_wiki_pctl_max: 50.0,
        crowd_cooling_pctl_max: 40.0,
        sloan_elevated_min_ratio: 0.05,
        sloan_high_min_ratio: 0.10,
        beneish_grey_gt: -1.78,
        beneish_manipulation_gt: -1.49,
        wc_divergence_min_pp: super::forensics::WC_DIVERGENCE_MIN_STRETCH_PCT,
        wc_divergence_min_days: super::forensics::WC_DIVERGENCE_MIN_DAYS,
        high_risk_churn_min: 0.35,
        debt_obligation_acute_window_days: 45,
        material_debt_to_ev_min: 0.15,
        material_debt_principal_ratio_min: 0.10,
    };
}

impl Default for RegimeThresholds {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Borrowed projection of a material filing diff passed into the forensic gate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilingDiffGateInput<'a> {
    pub form: &'a str,
    pub item_code: &'a str,
    pub is_material: bool,
    pub jaccard_churn: Option<f64>,
    pub risk_keywords: Option<&'a str>,
}

/// Pure result of the valuation-agnostic forensic gate.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ForensicGateAssessment {
    pub active: bool,
    pub has_computed_forensics: bool,
    pub base_fcf_negative: bool,
    pub triggers: Vec<ForensicTrigger>,
    pub severe_keywords: Vec<String>,
    pub informational_keywords: Vec<String>,
    pub max_filing_jaccard_churn: Option<f64>,
    pub suppressed_metrics: Vec<SuppressedMetric>,
}

fn finite_pos(opt: Option<f64>) -> Option<f64> {
    opt.filter(|v| v.is_finite() && *v > 0.0)
}

fn finite(opt: Option<f64>) -> Option<f64> {
    opt.filter(|v| v.is_finite())
}

/// True when any absolute valuation anchor places the stock in cheap-multiple territory,
/// preventing cyclical trough P/E spikes from misclassifying as `Rich`.
#[must_use]
pub fn has_cheap_valuation_anchor(v: &ValuationStats, t: &RegimeThresholds) -> bool {
    let pe_ttm_anchor = finite_pos(v.pe_ttm).is_some_and(|x| x <= t.cheap_anchor_pe_max)
        && !finite_pos(v.forward_pe).is_some_and(|x| x >= 35.0)
        && !finite_pos(v.ev_ebitda).is_some_and(|x| x >= 25.0);
    finite_pos(v.pb).is_some_and(|x| x <= t.cheap_anchor_pb_max)
        || finite(v.fcf_yield_pct).is_some_and(|x| x >= t.cheap_anchor_fcf_yield_min_pct)
        || finite_pos(v.ev_ebitda).is_some_and(|x| x <= t.cheap_anchor_ev_ebitda_max)
        || finite_pos(v.forward_pe).is_some_and(|x| x <= t.cheap_anchor_pe_max)
        || pe_ttm_anchor
}

/// Multi-metric valuation classifier with partial-data fallback.
/// Never falls back to `drawdown_20pct` or `analyst_buy_pct`.
#[must_use]
pub fn classify_valuation(
    valuation: Option<&ValuationStats>,
    t: &RegimeThresholds,
) -> ValuationState {
    classify_valuation_with_forensics(valuation, None, t)
}

/// Multi-metric valuation classifier with DuPont `P/B` subordination and
/// SBC-adjusted cyclical FCF backing check.
#[must_use]
pub fn classify_valuation_with_forensics(
    valuation: Option<&ValuationStats>,
    forensics: Option<&ForensicsStats>,
    t: &RegimeThresholds,
) -> ValuationState {
    let Some(v) = valuation else {
        return ValuationState::Unobservable;
    };
    if matches!(v.status, MetricStatus::Missing | MetricStatus::Suspect) {
        return ValuationState::Unobservable;
    }

    let pe_ttm = finite_pos(v.pe_ttm);
    let forward_pe = finite_pos(v.forward_pe);
    let pb = finite_pos(v.pb);
    let ev_ebitda = finite_pos(v.ev_ebitda);
    let fcf_yield = finite(v.fcf_yield_pct);
    let pe_outlier_gt_200 = pe_ttm.is_some_and(|x| x > 200.0)
        || v.pe_suppression_reason == Some(PeSuppressionReason::OutlierGt200);

    let pos_pctls = [
        (pe_ttm, finite(v.pe_ttm_5y_pctl)),
        (pb, finite(v.pb_5y_pctl)),
        (ev_ebitda, finite(v.ev_ebitda_5y_pctl)),
    ];
    let has_any_pctl = pos_pctls
        .iter()
        .any(|(m, p)| p.is_some() && m.is_none_or(|val| val > 0.0));
    let has_usable_metric = pe_ttm.is_some()
        || forward_pe.is_some()
        || pb.is_some()
        || ev_ebitda.is_some()
        || fcf_yield.is_some()
        || pe_outlier_gt_200
        || has_any_pctl;
    if !has_usable_metric {
        return ValuationState::Unobservable;
    }

    let fwd_pe_gt = |lim: f64| forward_pe.is_some_and(|x| x > lim);
    let pe_ttm_gt_or_outlier = |lim: f64| pe_outlier_gt_200 || pe_ttm.is_some_and(|x| x > lim);
    let ev_ebitda_gt = |lim: f64| ev_ebitda.is_some_and(|x| x > lim);

    // DuPont identity (P/B = P/E * ROE): asset-light compounders naturally carry high P/B
    // even when operating earnings and cash-flow multiples are compressed.
    let earnings_compressed = (pe_ttm.is_some_and(|x| x <= 20.0) && !fwd_pe_gt(25.0))
        || (forward_pe.is_some_and(|x| x <= 20.0) && !pe_ttm_gt_or_outlier(25.0));
    let enterprise_or_cash_compressed = ev_ebitda.is_some_and(|x| x <= 16.0)
        || (fcf_yield.is_some_and(|y| y >= 4.5) && !ev_ebitda_gt(20.0));
    let flow_multiples_compressed = earnings_compressed && enterprise_or_cash_compressed;

    let sbc_adjusted_fcf_positive = forensics
        .and_then(|f| f.sbc_fcf.as_value())
        .is_none_or(|s| s.sbc_adjusted_fcf_ttm_usd.is_finite() && s.sbc_adjusted_fcf_ttm_usd > 0.0);
    let cyclical_trough_floor = (pb.is_some_and(|x| x <= t.cheap_anchor_pb_max)
        && !fwd_pe_gt(20.0))
        || (fcf_yield.is_some_and(|y| y >= t.cheap_anchor_fcf_yield_min_pct)
            && sbc_adjusted_fcf_positive
            && !fwd_pe_gt(25.0));

    let cheap_anchor = has_cheap_valuation_anchor(v, t);
    let any_flow_5y_pctl_high = [
        (pe_ttm, finite(v.pe_ttm_5y_pctl)),
        (ev_ebitda, finite(v.ev_ebitda_5y_pctl)),
    ]
    .iter()
    .filter(|(m, _)| m.is_none_or(|val| val > 0.0))
    .filter_map(|(_, p)| *p)
    .any(|p| p >= t.rich_5y_pctl_min);
    let pb_only_5y_pctl_high = !flow_multiples_compressed
        && pe_ttm.is_none()
        && forward_pe.is_none()
        && ev_ebitda.is_none()
        && pb.is_some_and(|x| x >= t.rich_pctl_pb_floor)
        && finite(v.pb_5y_pctl).is_some_and(|p| p >= t.rich_5y_pctl_min);
    let pctl_confirmed_rich = (any_flow_5y_pctl_high
        && (ev_ebitda.is_some_and(|x| x >= t.rich_pctl_ev_ebitda_floor)
            || forward_pe.is_some_and(|x| x >= t.rich_pctl_fwd_pe_floor)
            || pe_ttm.is_some_and(|x| x >= t.rich_pctl_fwd_pe_floor)))
        || pb_only_5y_pctl_high;

    let is_rich = (ev_ebitda.is_some_and(|x| x >= t.rich_ev_ebitda_min) && !cyclical_trough_floor)
        || (pb.is_some_and(|x| x >= t.rich_pb_min) && !flow_multiples_compressed)
        || (!cheap_anchor
            && !flow_multiples_compressed
            && (forward_pe.is_some_and(|x| x >= t.rich_pe_min)
                || pe_ttm.is_some_and(|x| x >= t.rich_pe_min)
                || pe_outlier_gt_200))
        || (!cheap_anchor && !flow_multiples_compressed && pctl_confirmed_rich)
        || (fcf_yield.is_some_and(|y| y < t.rich_low_fcf_yield_max_pct)
            && ((pb.is_some_and(|x| x >= t.rich_low_fcf_pb_floor) && !flow_multiples_compressed)
                || (ev_ebitda.is_some_and(|x| x >= t.rich_low_fcf_ev_ebitda_floor)
                    && !cyclical_trough_floor)));
    if is_rich {
        return ValuationState::Rich;
    }

    let low_pctl = pos_pctls
        .iter()
        .filter(|(m, _)| m.is_none_or(|val| val > 0.0))
        .filter_map(|(_, p)| *p)
        .any(|p| p <= t.cheap_5y_pctl_max);
    let has_cheap_pctl_ceiling = ev_ebitda.is_some_and(|x| x <= t.cheap_pctl_ev_ebitda_max)
        || forward_pe.is_some_and(|x| x <= t.cheap_pctl_pe_max)
        || pe_ttm.is_some_and(|x| x <= t.cheap_pctl_pe_max)
        || pb.is_some_and(|x| x <= t.cheap_pctl_pb_max)
        || fcf_yield.is_some_and(|y| y >= t.cheap_pctl_fcf_yield_min_pct);
    let has_elevated_primary_multiple = forward_pe.is_some_and(|x| x >= t.cheap_pctl_veto_pe_min)
        || pe_ttm.is_some_and(|x| x >= t.cheap_pctl_veto_pe_min)
        || (pe_outlier_gt_200 && !pb.is_some_and(|x| x <= t.hard_value_pb_max))
        || (ev_ebitda.is_some_and(|x| x >= t.cheap_pctl_veto_ev_ebitda_min)
            && !cyclical_trough_floor)
        || (pb.is_some_and(|x| x >= t.cheap_pctl_veto_pb_min) && !flow_multiples_compressed);
    let pctl_confirmed_cheap = low_pctl && has_cheap_pctl_ceiling && !has_elevated_primary_multiple;
    let is_cheap = (pb.is_some_and(|x| x < t.cheap_pb_lt) && !fwd_pe_gt(25.0))
        || (fcf_yield.is_some_and(|y| y >= t.cheap_fcf_yield_min_pct)
            && !has_elevated_primary_multiple)
        || (ev_ebitda.is_some_and(|x| x <= t.cheap_ev_ebitda_max)
            && !fwd_pe_gt(25.0)
            && !pe_outlier_gt_200)
        || pctl_confirmed_cheap;
    if is_cheap {
        return ValuationState::Cheap;
    }

    ValuationState::Neutral
}

/// Strictly baseline-relative crowd classifier.
/// Raw cross-sectional `rank` NEVER triggers `Elevated`.
#[must_use]
pub fn classify_crowd(inputs: &EmpiricalFlagInputs<'_>, t: &RegimeThresholds) -> CrowdState {
    if inputs.crowd_telemetry_degraded {
        return CrowdState::Unconfirmed;
    }
    let as_of_date = inputs
        .as_of
        .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok());

    let wiki_fresh = inputs.wiki.filter(|w| {
        w.status == MetricStatus::Ok
            && is_optional_date_fresh(w.as_of.as_deref(), as_of_date, CROWD_TELEMETRY_MAX_AGE_DAYS)
    });
    let wiki_usable = wiki_fresh.filter(|w| !is_wiki_suppressed(w));

    let retail_fresh_ok = inputs.retail_chatter.filter(|c| {
        c.status == MetricStatus::Ok
            && is_optional_date_fresh(c.as_of.as_deref(), as_of_date, CROWD_TELEMETRY_MAX_AGE_DAYS)
    });
    let retail_fresh_any = inputs.retail_chatter.filter(|c| {
        matches!(c.status, MetricStatus::Ok | MetricStatus::Thin)
            && is_optional_date_fresh(c.as_of.as_deref(), as_of_date, CROWD_TELEMETRY_MAX_AGE_DAYS)
    });
    let news_ok = inputs
        .news_velocity
        .filter(|n| n.status == MetricStatus::Ok);

    // Day-over-day `mentions_24h_ratio` does NOT veto a valid 90-day percentile spike.
    let wiki_elevated = wiki_usable.is_some_and(|w| {
        finite(w.percentile_90d).is_some_and(|p| p >= t.crowd_wiki_pctl_min) || is_wiki_spiking(w)
    });
    let retail_elevated = retail_fresh_ok.is_some_and(|c| {
        finite(c.percentile_90d).is_some_and(|p| p >= t.crowd_retail_pctl_min)
            && c.mentions_24h
                .is_some_and(|m| m >= t.crowd_retail_mentions_min)
    });
    let news_elevated = news_ok.is_some_and(|n| {
        finite(n.percentile_90d).is_some_and(|p| p >= t.crowd_news_pctl_min)
            && n.unique_clusters_3d
                .is_some_and(|c| c >= t.crowd_news_clusters_min)
    });
    if wiki_elevated || retail_elevated || news_elevated {
        return CrowdState::Elevated;
    }

    let mut valid_baselines: Vec<f64> = Vec::with_capacity(3);
    let wiki_pctl = wiki_usable.and_then(|w| finite(w.percentile_90d));
    if let Some(p) = wiki_pctl {
        valid_baselines.push(p);
    }
    let retail_pctl = retail_fresh_ok.and_then(|c| finite(c.percentile_90d));
    if let Some(p) = retail_pctl {
        valid_baselines.push(p);
    }
    if let Some(p) = news_ok.and_then(|n| finite(n.percentile_90d)) {
        valid_baselines.push(p);
    }

    if valid_baselines.is_empty() {
        return CrowdState::Unconfirmed;
    }

    let cooling_retail_momentum = retail_fresh_any.is_some_and(|c| {
        finite(c.percentile_90d).is_none()
            && finite(c.mentions_24h_ratio).is_some_and(|r| r < t.crowd_cooling_ratio_lt)
            && wiki_pctl.unwrap_or(t.crowd_cooling_wiki_pctl_max) <= t.crowd_cooling_wiki_pctl_max
    });
    let all_baselines_muted = valid_baselines
        .iter()
        .all(|&p| p <= t.crowd_cooling_pctl_max);

    if cooling_retail_momentum || all_baselines_muted {
        CrowdState::Cooling
    } else {
        CrowdState::Baseline
    }
}

/// High-severity distress vocabulary in filing diffs capable of activating the hard forensic gate.
///
/// Both Tier 1 accounting/ICFR/distress/enforcement terms and Tier 2 context-dependent risk nouns
/// (`impairment`, `ransomware`, `default`, `cybersecurity incident`, `data breach`) are guarded at
/// extraction time by [`super::filing_diff::classify_paragraph_risk_keywords_in_section`] against
/// hypothetical/modal boilerplate, negation/remediation statements, and third-party counterparty
/// attribution. Tier 2 nouns promote here only via their explicit realized tags (`event of default`,
/// `notice of default`, `impairment charge`, `impairment loss`, `realized ransomware`, etc.).
#[must_use]
pub fn is_severe_filing_distress_keyword(kw: &str) -> bool {
    matches!(
        kw.trim().to_ascii_lowercase().as_str(),
        "going concern"
            | "material weakness"
            | "substantial doubt"
            | "restatement"
            | "non-reliance"
            | "auditor resignation"
            | "auditor dismissal"
            | "subpoena"
            | "wells notice"
            | "sec investigation"
            | "doj investigation"
            | "covenant violation"
            | "covenant breach"
            | "covenant default"
            | "covenant waiver"
            | "credit facility default"
            | "credit facility restriction"
            | "liquidity restriction"
            | "liquidity crisis"
            | "liquidity shortfall"
            | "bankruptcy"
            | "chapter 11"
            | "receivership"
            | "delisting"
            | "insolvency"
            | "event of default"
            | "notice of default"
            | "impairment charge"
            | "impairment loss"
            | "realized ransomware"
            | "realized cybersecurity incident"
            | "realized data breach"
    )
}

/// Returns `true` for accounting restatement or non-reliance disclosure keywords.
#[must_use]
pub fn is_restatement_disclosure_keyword(kw: &str) -> bool {
    matches!(
        kw.trim().to_ascii_lowercase().as_str(),
        "restatement" | "non-reliance"
    )
}

/// Returns `true` for unresolved internal-control (ICFR), enforcement, or restatement disclosures
/// that persist independently of whether an `NT 10-Q`/`NT 10-K` periodic filing has landed.
#[must_use]
pub fn is_icfr_or_enforcement_keyword(kw: &str) -> bool {
    matches!(
        kw.trim().to_ascii_lowercase().as_str(),
        "material weakness"
            | "subpoena"
            | "restatement"
            | "non-reliance"
            | "wells notice"
            | "sec investigation"
            | "doj investigation"
    )
}

const fn is_false(b: &bool) -> bool {
    !*b
}

/// Orthogonal SEC Rule 12b-25 late-filing lifecycle state for an `NT 10-Q` or `NT 10-K` notice.
///
/// A matching subsequent periodic report (`10-Q` / `10-K` with `filing_date >= nt_filing_date`)
/// always transitions `DelinquentActive` to `CuredTimely` (`filing_date <= deadline`) or
/// `CuredLate` (`filing_date > deadline`). Active restatement / non-reliance risk is carried and
/// gated independently via `has_restatement = true` rather than leaving a filed report marked
/// `DelinquentActive`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
#[schemars(
    description = "Orthogonal SEC Rule 12b-25 filing lifecycle state: none, delinquent_active, cured_timely, or cured_late (restatement risk carried independently via has_restatement)."
)]
pub enum NtFilingState {
    #[default]
    None,
    DelinquentActive {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        deadline: Option<String>,
        #[serde(default)]
        has_restatement: bool,
    },
    CuredTimely {
        filed_form: String,
        filed_date: String,
        grace_days: i64,
        #[serde(default, skip_serializing_if = "is_false")]
        has_restatement: bool,
    },
    CuredLate {
        filed_form: String,
        filed_date: String,
        grace_days: i64,
        #[serde(default, skip_serializing_if = "is_false")]
        has_restatement: bool,
    },
}

impl NtFilingState {
    /// Returns `true` when the event is not an `NT 10-Q`/`NT 10-K` notice.
    #[must_use]
    pub const fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    /// Returns `true` only while the delayed periodic filing is still missing.
    #[must_use]
    pub const fn is_delinquent_active(&self) -> bool {
        matches!(self, Self::DelinquentActive { .. })
    }

    /// Returns `true` once the delayed periodic filing has landed (regardless of `has_restatement`).
    #[must_use]
    pub const fn is_cured(&self) -> bool {
        matches!(self, Self::CuredTimely { .. } | Self::CuredLate { .. })
    }

    /// Returns `true` when active restatement / non-reliance risk accompanies this notice.
    #[must_use]
    pub const fn has_restatement(&self) -> bool {
        matches!(
            self,
            Self::DelinquentActive {
                has_restatement: true,
                ..
            } | Self::CuredTimely {
                has_restatement: true,
                ..
            } | Self::CuredLate {
                has_restatement: true,
                ..
            }
        )
    }

    /// Optional human-readable lifecycle status line for CLI and JSON surfaces.
    #[must_use]
    pub fn annotation(&self, nt_form: &str) -> Option<String> {
        match self {
            Self::CuredTimely {
                filed_date,
                has_restatement: false,
                ..
            } => Some(format!("{nt_form} cured {filed_date}")),
            Self::CuredTimely {
                filed_date,
                has_restatement: true,
                ..
            } => Some(format!(
                "{nt_form} cured {filed_date} (restatement / non-reliance active)"
            )),
            Self::CuredLate {
                filed_date,
                grace_days,
                has_restatement: false,
                ..
            } => Some(format!(
                "{nt_form} cured late {filed_date} (past {grace_days}d Rule 12b-25 window)"
            )),
            Self::CuredLate {
                filed_date,
                grace_days,
                has_restatement: true,
                ..
            } => Some(format!(
                "{nt_form} cured late {filed_date} (past {grace_days}d Rule 12b-25 window; restatement / non-reliance active)"
            )),
            Self::DelinquentActive {
                has_restatement: true,
                ..
            } => Some(format!(
                "{nt_form} delinquent (restatement / non-reliance active)"
            )),
            Self::DelinquentActive {
                deadline: Some(d),
                has_restatement: false,
            } => Some(format!("{nt_form} delinquent (Rule 12b-25 deadline {d})")),
            Self::DelinquentActive {
                deadline: None,
                has_restatement: false,
            }
            | Self::None => None,
        }
    }
}

/// Evaluates an SEC `NT 10-Q` / `NT 10-K` filing's orthogonal lifecycle state against matching
/// subsequent periodic filings (`10-Q` / `10-K` with `filing_date >= nt_filing_date`) and Rule
/// 12b-25 grace days (5d for `10-Q`, 15d for `10-K`, rolled past weekends/US federal holidays).
///
/// Only a missing periodic filing keeps `DelinquentActive`. A matching periodic filing on or after
/// `nt_filing_date` always transitions to `CuredTimely` (`filed_date <= deadline`) or `CuredLate`
/// (`filed_date > deadline`), while active restatement / non-reliance risk is carried and gated
/// independently via `has_restatement = true`. Unresolved ICFR (`material weakness`) or
/// enforcement (`subpoena`) disclosures likewise persist on their own flag.
#[must_use]
pub fn classify_nt_filing_state(
    event_kind: SecAcuteEventKind,
    nt_filing_date: &str,
    periodic_filings: &[super::forensics::PeriodicFilingRef],
    has_restatement: bool,
) -> NtFilingState {
    use chrono::{Datelike as _, Duration, Weekday};

    let (target_base, grace_days) = match event_kind {
        SecAcuteEventKind::LateFilingNt10q => ("10-Q", 5_i64),
        SecAcuteEventKind::LateFilingNt10k => ("10-K", 15_i64),
        _ => return NtFilingState::None,
    };
    let Ok(nt_date) = NaiveDate::parse_from_str(nt_filing_date.trim(), "%Y-%m-%d") else {
        return NtFilingState::DelinquentActive {
            deadline: None,
            has_restatement,
        };
    };

    let mut deadline = nt_date + Duration::days(grace_days);
    for _ in 0..7 {
        if !matches!(deadline.weekday(), Weekday::Sat | Weekday::Sun)
            && !super::macro_metrics::is_us_federal_holiday(deadline)
        {
            break;
        }
        deadline += Duration::days(1);
    }
    let deadline_str = deadline.format("%Y-%m-%d").to_string();

    let earliest_subsequent = periodic_filings
        .iter()
        .filter_map(|p| {
            let norm_raw = p.form.trim().to_ascii_uppercase();
            let norm = norm_raw.strip_prefix("FORM ").unwrap_or(&norm_raw);
            if norm != target_base {
                return None;
            }
            let filed = NaiveDate::parse_from_str(p.filing_date.trim(), "%Y-%m-%d").ok()?;
            (filed >= nt_date).then_some((filed, norm.to_string(), p.filing_date.trim()))
        })
        .min_by_key(|(filed, norm, _)| (*filed, norm.ends_with("/A")));

    let Some((filed_date_parsed, filed_form_norm, filed_date_str)) = earliest_subsequent else {
        return NtFilingState::DelinquentActive {
            deadline: Some(deadline_str),
            has_restatement,
        };
    };
    let filed_form = if filed_form_norm.is_empty() {
        target_base.to_string()
    } else {
        filed_form_norm
    };
    if filed_date_parsed <= deadline {
        NtFilingState::CuredTimely {
            filed_form,
            filed_date: filed_date_str.to_string(),
            grace_days,
            has_restatement,
        }
    } else {
        NtFilingState::CuredLate {
            filed_form,
            filed_date: filed_date_str.to_string(),
            grace_days,
            has_restatement,
        }
    }
}

const HYPERGROWTH_FCF_YIELD_MIN_PCT: f64 = 3.0;
const HYPERGROWTH_ROIC_MIN_PCT: f64 = 30.0;
const WC_HYPERGROWTH_MAX_STRETCH_PCT: f64 = 46.0;
const WC_HYPERGROWTH_GMI_MAX: f64 = 1.00;

fn beneish_non_growth_indices_clean(c: &BeneishComponents) -> bool {
    !finite(c.dsri).is_some_and(|x| x > BENEISH_CLEAN_DSRI_MAX)
        && !finite(c.gmi).is_some_and(|x| x > BENEISH_CLEAN_GMI_MAX)
        && !finite(c.aqi).is_some_and(|x| x > BENEISH_CLEAN_AQI_MAX)
        && !finite(c.depi).is_some_and(|x| x > BENEISH_CLEAN_DEPI_MAX)
}

fn sloan_cash_conversion(forensics: &ForensicsStats) -> Option<f64> {
    let s = forensics.sloan_accruals.as_value()?;
    let ni = finite_pos(Some(s.net_income_usd))?;
    let ocf = finite(Some(s.ocf_usd))?;
    let ratio = ocf / ni;
    ratio.is_finite().then_some(ratio)
}

/// Typed outcome of hypergrowth counterfactual evaluation for Beneish M-Score.
#[derive(Debug, Clone, PartialEq)]
pub enum BeneishCounterfactualOutcome {
    /// Hypergrowth counterfactual does not apply (SGI < 1.50, weak/missing FCF or cash conversion,
    /// or elevated non-growth distortion indices DSRI/GMI/AQI/DEPI).
    Ineligible,
    /// Counterfactual score `<= beneish_grey_gt` (-1.78): Beneish fully suppressed.
    Suppressed { m_ex: f64, reason: String },
    /// Counterfactual score in `(beneish_grey_gt, beneish_manipulation_gt]` (`(-1.78, -1.49]`):
    /// evaluated as soft `BeneishMGreyZone` instead of falling back to raw `m > -1.49`.
    DowngradedToGreyZone { m_ex: f64, reason: String },
    /// Counterfactual score remains `> beneish_manipulation_gt` (-1.49): hard gate stays active.
    RetainedManipulationWindow { m_ex: f64 },
}

struct HypergrowthCashContext<'a> {
    sgi: f64,
    fcf_yield: f64,
    ocf_to_ni: Option<f64>,
    components: &'a BeneishComponents,
}

fn hypergrowth_cash_context<'a>(
    forensics: &'a ForensicsStats,
    valuation: Option<&ValuationStats>,
    require_ocf_to_ni: bool,
) -> Option<HypergrowthCashContext<'a>> {
    let ocf_to_ni = sloan_cash_conversion(forensics);
    let sloan_ok = if require_ocf_to_ni {
        ocf_to_ni.is_some_and(|r| r >= BENEISH_HYPERGROWTH_OCF_TO_NI_MIN)
    } else {
        forensics.sloan_accruals.as_value().is_none()
            || ocf_to_ni.is_some_and(|r| r >= BENEISH_HYPERGROWTH_OCF_TO_NI_MIN)
    };
    if !sloan_ok {
        return None;
    }
    let sbc_fcf = forensics.sbc_fcf.as_value()?;
    if !sbc_fcf.sbc_adjusted_fcf_ttm_usd.is_finite() || sbc_fcf.sbc_adjusted_fcf_ttm_usd <= 0.0 {
        return None;
    }
    let fcf_yield = valuation.and_then(|v| finite(v.fcf_yield_pct))?;
    if fcf_yield < HYPERGROWTH_FCF_YIELD_MIN_PCT {
        return None;
    }
    let ben = forensics.beneish.as_value()?;
    let sgi = finite(ben.components.sgi)?;
    if sgi < BENEISH_HYPERGROWTH_SGI_MIN || !beneish_non_growth_indices_clean(&ben.components) {
        return None;
    }
    Some(HypergrowthCashContext {
        sgi,
        fcf_yield,
        ocf_to_ni,
        components: &ben.components,
    })
}

/// Evaluates hypergrowth SGI (+ cash-backed TATA) counterfactual for Beneish M-Score.
/// Prevents grey-zone counterfactuals (`-1.78 < m_ex <= -1.49`) from falling back to raw `m > -1.49`
/// and removes excess working-capital TATA distortion when `OCF / NI >= 0.70`, `sbc_adjusted_fcf > 0`,
/// `fcf_yield_pct >= 3.0`, and non-growth distortion indices (`DSRI`, `GMI`, `AQI`, `DEPI`) are clean.
#[must_use]
pub fn evaluate_beneish_counterfactual(
    forensics: &ForensicsStats,
    valuation: Option<&ValuationStats>,
    t: &RegimeThresholds,
) -> BeneishCounterfactualOutcome {
    let Some(ben) = forensics.beneish.as_value() else {
        return BeneishCounterfactualOutcome::Ineligible;
    };
    let Some(m) = finite(ben.m_score).filter(|&m| m > t.beneish_grey_gt) else {
        return BeneishCounterfactualOutcome::Ineligible;
    };
    let Some(ctx) = hypergrowth_cash_context(forensics, valuation, false) else {
        return BeneishCounterfactualOutcome::Ineligible;
    };
    let c = ctx.components;
    let sgi = ctx.sgi;
    let is_eight_var =
        finite(c.sgai).is_some() && finite(c.lvgi).is_some() && finite(c.tata).is_some();
    let sgi_coeff = if is_eight_var { 0.892 } else { 0.717 };
    let sgi_adj = sgi_coeff * (sgi - BENEISH_HYPERGROWTH_SGI_BASELINE).max(0.0);
    let tata_adj = if is_eight_var
        && ctx
            .ocf_to_ni
            .is_some_and(|r| r >= BENEISH_HYPERGROWTH_OCF_TO_NI_MIN)
    {
        finite(c.tata).map_or(0.0, |tata| {
            4.679 * (tata - BENEISH_HYPERGROWTH_TATA_CAP).max(0.0)
        })
    } else {
        0.0
    };
    let m_ex = super::round4(m - sgi_adj - tata_adj);
    let tata_note = if tata_adj > 0.0 {
        " and cash-backed TATA scaling"
    } else {
        ""
    };
    if m_ex <= t.beneish_grey_gt {
        BeneishCounterfactualOutcome::Suppressed {
            m_ex,
            reason: format!(
                "Beneish M-score ({m:.2}) suppressed: hypergrowth SGI ({sgi:.2}x){tata_note} counterfactual m_score_ex_hypergrowth={m_ex:.2} <= {cut:.2} with positive SBC-adjusted FCF and clean DSRI/GMI/AQI/DEPI",
                cut = t.beneish_grey_gt
            ),
        }
    } else if m_ex <= t.beneish_manipulation_gt {
        BeneishCounterfactualOutcome::DowngradedToGreyZone {
            m_ex,
            reason: format!(
                "Beneish M-score ({m:.2}) downgraded to grey zone: hypergrowth SGI ({sgi:.2}x){tata_note} counterfactual m_score_ex_hypergrowth={m_ex:.2} <= {cut:.2} with positive SBC-adjusted FCF and clean DSRI/GMI/AQI/DEPI",
                cut = t.beneish_manipulation_gt
            ),
        }
    } else {
        BeneishCounterfactualOutcome::RetainedManipulationWindow { m_ex }
    }
}

/// Counterfactual hypergrowth SGI ablation for Beneish M-Score.
/// When `SGI >= 1.50`, TTM SBC-adjusted FCF is positive with `fcf_yield_pct >= 3.0`,
/// growth-neutral `m_score_ex_hypergrowth <= -1.78`, and core non-growth distortion indices
/// (`DSRI`, `GMI`, `AQI`, `DEPI`) remain within clean benchmarks, suppresses Beneish triggers.
#[must_use]
pub fn beneish_hypergrowth_suppression(
    forensics: &ForensicsStats,
    valuation: Option<&ValuationStats>,
    t: &RegimeThresholds,
) -> Option<(f64, String)> {
    match evaluate_beneish_counterfactual(forensics, valuation, t) {
        BeneishCounterfactualOutcome::Suppressed { m_ex, reason } => Some((m_ex, reason)),
        _ => None,
    }
}

/// Counterfactual denominator-compression suppression for Sloan accruals on asset-light
/// hypergrowth compounders (`ROIC >= 30%`, `SGI >= 1.50`) whose earnings remain cash-backed
/// (`OCF / NI >= 0.70`, positive SBC-adjusted FCF, `fcf_yield_pct >= 3.0`) with clean non-growth
/// Beneish distortion indices (`DSRI`, `GMI`, `AQI`, `DEPI`).
#[must_use]
pub fn sloan_hypergrowth_suppression(
    forensics: &ForensicsStats,
    valuation: Option<&ValuationStats>,
    t: &RegimeThresholds,
) -> Option<String> {
    let sloan = forensics.sloan_accruals.as_value()?;
    if !sloan.ratio.is_finite() || sloan.ratio < t.sloan_elevated_min_ratio {
        return None;
    }
    let roic_med = forensics
        .roic
        .as_value()
        .and_then(|r| finite(r.roic_5y_median_pct))
        .filter(|&r| r >= HYPERGROWTH_ROIC_MIN_PCT)?;
    let ctx = hypergrowth_cash_context(forensics, valuation, true)?;
    let ocf_to_ni = ctx.ocf_to_ni?;
    Some(format!(
        "Sloan accruals ({:.1}%) suppressed: asset-light hypergrowth denominator compression (ROIC {:.1}%, SGI {:.2}x) with {:.0}% OCF/NI cash conversion, positive SBC-adjusted FCF, and {:.1}% FCF yield",
        sloan.ratio_pct,
        roic_med,
        ctx.sgi,
        ocf_to_ni * 100.0,
        ctx.fcf_yield
    ))
}

/// Suppresses `ArOutpacingRevenue` / `InventoryOutpacingRevenue` during steep revenue acceleration
/// (`SGI >= 1.50`) when gross margins are flat/expanding (`GMI <= 1.00`), cash conversion is high
/// (`OCF / NI >= 0.70`), post-SBC FCF is positive with `fcf_yield_pct >= 3.0`, stretch stays
/// bounded (`<= 46.0%`), and non-growth Beneish indices (`DSRI`, `AQI`, `DEPI`) are clean.
#[must_use]
pub fn wc_hypergrowth_suppression(
    forensics: &ForensicsStats,
    valuation: Option<&ValuationStats>,
    label: &str,
    stretch_pct: f64,
) -> Option<String> {
    if !stretch_pct.is_finite() || stretch_pct > WC_HYPERGROWTH_MAX_STRETCH_PCT {
        return None;
    }
    let ctx = hypergrowth_cash_context(forensics, valuation, true)?;
    let gmi = finite(ctx.components.gmi).filter(|&g| g <= WC_HYPERGROWTH_GMI_MAX)?;
    let ocf_to_ni = ctx.ocf_to_ni?;
    Some(format!(
        "{label} stretch (+{stretch_pct:.1}%) suppressed: hypergrowth scaling (SGI {:.2}x) with flat/expanding gross margin (GMI {gmi:.2}), {:.0}% OCF/NI cash conversion, positive SBC-adjusted FCF, and {:.1}% FCF yield",
        ctx.sgi,
        ocf_to_ni * 100.0,
        ctx.fcf_yield
    ))
}

/// Evaluates the valuation-agnostic SEC & accounting forensic gate.
#[must_use]
#[expect(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "legacy forensic gate evaluator predating complexity ratchet"
)]
pub fn evaluate_forensic_gate(
    inputs: &EmpiricalFlagInputs<'_>,
    t: &RegimeThresholds,
) -> ForensicGateAssessment {
    let mut triggers: Vec<ForensicTrigger> = Vec::new();
    let mut push = |tr: ForensicTrigger| {
        if !triggers.contains(&tr) {
            triggers.push(tr);
        }
    };

    let mut has_computed_forensics = false;
    let mut base_fcf_negative = false;
    let mut suppressed_metrics: Vec<SuppressedMetric> = Vec::new();

    if let Some(f) = inputs.forensics {
        if let MetricValue::Computed { value: ref v, .. } = f.sloan_accruals {
            has_computed_forensics = true;
            // Negative Sloan accruals (OCF > Net Income) are healthy cash conversion, never bloat.
            if v.ratio.is_finite() && v.ratio >= t.sloan_elevated_min_ratio {
                if let Some(reason) = sloan_hypergrowth_suppression(f, inputs.valuation, t) {
                    suppressed_metrics.push(SuppressedMetric {
                        metric: "forensics.sloan_accruals".to_string(),
                        reason,
                    });
                } else if v.ratio >= t.sloan_high_min_ratio {
                    push(ForensicTrigger::SloanAccrualsHigh);
                } else {
                    push(ForensicTrigger::SloanAccrualsElevated);
                }
            }
        }
        if let MetricValue::Computed { value: ref v, .. } = f.beneish
            && let Some(m) = finite(v.m_score)
        {
            has_computed_forensics = true;
            match evaluate_beneish_counterfactual(f, inputs.valuation, t) {
                BeneishCounterfactualOutcome::Suppressed { reason, .. } => {
                    suppressed_metrics.push(SuppressedMetric {
                        metric: "forensics.beneish".to_string(),
                        reason,
                    });
                }
                BeneishCounterfactualOutcome::DowngradedToGreyZone { reason, .. } => {
                    push(ForensicTrigger::BeneishMGreyZone);
                    if m > t.beneish_manipulation_gt {
                        suppressed_metrics.push(SuppressedMetric {
                            metric: "forensics.beneish_manipulation_window".to_string(),
                            reason,
                        });
                    }
                }
                BeneishCounterfactualOutcome::RetainedManipulationWindow { .. } => {
                    push(ForensicTrigger::BeneishMManipulationWindow);
                }
                BeneishCounterfactualOutcome::Ineligible => {
                    if m > t.beneish_manipulation_gt {
                        push(ForensicTrigger::BeneishMManipulationWindow);
                    } else if m > t.beneish_grey_gt {
                        push(ForensicTrigger::BeneishMGreyZone);
                    }
                }
            }
        }
        if let MetricValue::Computed { value: ref v, .. } = f.piotroski {
            has_computed_forensics = true;
            if is_piotroski_weak(v) {
                push(ForensicTrigger::PiotroskiWeak);
            }
        }
        if let MetricValue::Computed { value: ref v, .. } = f.sbc_fcf {
            has_computed_forensics = true;
            if v.fcf_ttm_usd.is_finite() && v.fcf_ttm_usd < 0.0 {
                base_fcf_negative = true;
            }
            if is_high_sbc_burn(v, inputs.valuation.and_then(|val| val.market_cap_usd)) {
                push(ForensicTrigger::HighSbcBurn);
            }
            if v.fcf_ttm_usd > 0.0 && v.sbc_adjusted_fcf_ttm_usd <= 0.0 {
                push(ForensicTrigger::SbcTurnsPositiveFcfNegative);
            } else if v.fcf_ttm_usd < 0.0
                || (v.fcf_ttm_usd <= 0.0 && v.sbc_adjusted_fcf_ttm_usd < 0.0)
            {
                push(ForensicTrigger::UnprofitableCashBurn);
            }
        }
        if let MetricValue::Computed { value: ref v, .. } = f.dilution
            && v.dilution_band == DilutionBand::ChronicDilution
        {
            push(ForensicTrigger::ChronicDilution);
        }
        if let MetricValue::Computed { value: ref v, .. } = f.working_capital_divergence {
            if super::forensics::is_ar_wc_divergent_vals(
                v.ar_stretch_pct,
                v.delta_dso_days,
                t.wc_divergence_min_pp,
                t.wc_divergence_min_days,
            ) {
                if let Some(reason) =
                    wc_hypergrowth_suppression(f, inputs.valuation, "Receivables", v.ar_stretch_pct)
                {
                    suppressed_metrics.push(SuppressedMetric {
                        metric: "forensics.working_capital_divergence.ar".to_string(),
                        reason,
                    });
                } else {
                    push(ForensicTrigger::ArOutpacingRevenue);
                }
            }
            if super::forensics::is_inv_wc_divergent_vals(
                v.inventory_stretch_vs_revenue_pct,
                v.delta_dio_days,
                t.wc_divergence_min_pp,
                t.wc_divergence_min_days,
            ) {
                if let Some(inv_stretch) = v.inventory_stretch_vs_revenue_pct
                    && let Some(reason) =
                        wc_hypergrowth_suppression(f, inputs.valuation, "Inventory", inv_stretch)
                {
                    suppressed_metrics.push(SuppressedMetric {
                        metric: "forensics.working_capital_divergence.inventory".to_string(),
                        reason,
                    });
                } else {
                    push(ForensicTrigger::InventoryOutpacingRevenue);
                }
            }
        }
        if let MetricValue::Computed { value: ref v, .. } = f.refinancing_cliff
            && v.refinancing_cliff
        {
            push(ForensicTrigger::RefinancingCliff);
        }
    }

    if let Some(cap) = inputs.capital {
        if let MetricValue::Computed { value: ref sy, .. } = cap.shareholder_yield {
            if sy.buyback_mirage {
                push(ForensicTrigger::BuybackMirage);
            }
            if sy.uncovered_payout {
                push(ForensicTrigger::UncoveredPayout);
            }
        }
        if let MetricValue::Computed {
            value: ref refi, ..
        } = cap.refinancing
            && refi.tier == RefinancingTier::Stressed
        {
            push(ForensicTrigger::RefinancingStressed);
        }
    }

    let mut severe_keywords: Vec<String> = Vec::new();
    let mut informational_keywords: Vec<String> = Vec::new();
    let mut max_churn: Option<f64> = None;
    let mut has_churn_or_info_kw = false;

    if let Some(diffs) = inputs.filing_diffs {
        for d in diffs.iter().filter(|d| d.is_material) {
            if let Some(churn) = finite(d.jaccard_churn) {
                max_churn = Some(max_churn.map_or(churn, |cur| cur.max(churn)));
                if matches!(d.item_code, "risk_factors" | "critical_accounting")
                    && churn >= t.high_risk_churn_min
                {
                    has_churn_or_info_kw = true;
                }
            }
        }
        for (kw_low, proxy_clawback_boilerplate) in material_filing_diff_keywords(diffs) {
            if proxy_clawback_boilerplate {
                if !informational_keywords.contains(&kw_low) {
                    informational_keywords.push(kw_low);
                }
            } else if is_severe_filing_distress_keyword(&kw_low) {
                if !severe_keywords.contains(&kw_low) {
                    severe_keywords.push(kw_low);
                }
            } else {
                has_churn_or_info_kw = true;
                if !informational_keywords.contains(&kw_low) {
                    informational_keywords.push(kw_low);
                }
            }
        }
    }
    severe_keywords.sort();
    informational_keywords.sort();

    let has_severe_filing_distress = !severe_keywords.is_empty();
    if has_severe_filing_distress {
        push(ForensicTrigger::SevereFilingDistressKeywords);
    }

    let as_of_date = inputs
        .as_of
        .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok());

    let is_nt_event = |kind: SecAcuteEventKind| {
        matches!(
            kind,
            SecAcuteEventKind::LateFilingNt10q | SecAcuteEventKind::LateFilingNt10k
        )
    };
    let mut has_non_nt_distress_shock = inputs.forensics.is_some_and(|f| {
        f.acute_sec_shocks_90d
            .iter()
            .any(|s| s.event_kind.is_distress_shock() && !is_nt_event(s.event_kind))
    });
    let mut has_restatement_event = inputs.forensics.is_some_and(|f| {
        f.acute_sec_shocks_90d
            .iter()
            .any(|s| s.event_kind == SecAcuteEventKind::Item402NonRelianceRestatement)
    });
    let mut has_recent_debt_203 = false;
    let mut max_debt_203_principal_usd: Option<f64> = None;
    let mut has_distress_debt_203 = false;
    if let Some(events) = inputs.acute_events {
        for ev in events {
            if ev.event_kind.is_distress_shock()
                && !is_nt_event(ev.event_kind)
                && is_date_within_age(&ev.filing_date, as_of_date, 90)
            {
                has_non_nt_distress_shock = true;
                if ev.event_kind == SecAcuteEventKind::Item402NonRelianceRestatement {
                    has_restatement_event = true;
                }
            }
            if ev.event_kind == SecAcuteEventKind::Item203DirectFinancialObligation
                && is_date_within_age(
                    &ev.filing_date,
                    as_of_date,
                    t.debt_obligation_acute_window_days,
                )
            {
                has_recent_debt_203 = true;
                if let Some(p) = finite_pos(ev.details.obligation_principal_usd) {
                    max_debt_203_principal_usd =
                        Some(max_debt_203_principal_usd.map_or(p, |cur| cur.max(p)));
                }
                if ev.details.obligation_distress_indicator == Some(true) {
                    has_distress_debt_203 = true;
                }
            }
        }
    }

    let has_restatement_disclosure = has_restatement_event
        || severe_keywords
            .iter()
            .any(|k| is_restatement_disclosure_keyword(k));
    let mut has_uncured_nt_shock = false;
    let mut has_restatement_nt_shock = false;

    if let Some(periodic) = inputs.periodic_filings {
        let mut nt_events: Vec<(SecAcuteEventKind, String, String)> = Vec::new();
        if let Some(events) = inputs.acute_events {
            for ev in events {
                if is_nt_event(ev.event_kind) && is_date_within_age(&ev.filing_date, as_of_date, 90)
                {
                    nt_events.push((ev.event_kind, ev.form.clone(), ev.filing_date.clone()));
                }
            }
        } else if let Some(f) = inputs.forensics {
            for ev in &f.acute_sec_events_90d {
                if is_nt_event(ev.event_kind) {
                    nt_events.push((ev.event_kind, ev.form.clone(), ev.filing_date.clone()));
                }
            }
        }
        for (kind, form, filing_date) in nt_events {
            let state =
                classify_nt_filing_state(kind, &filing_date, periodic, has_restatement_disclosure);
            if state.has_restatement() {
                has_restatement_nt_shock = true;
            }
            match state {
                NtFilingState::CuredTimely {
                    filed_form,
                    filed_date,
                    has_restatement,
                    ..
                } => {
                    if !has_restatement {
                        suppressed_metrics.push(super::valuation::SuppressedMetric {
                            metric: "nt_late_filing_cured".to_string(),
                            reason: format!(
                                "{form} ({filing_date}) cured by timely {filed_form} filed {filed_date}"
                            ),
                        });
                    }
                }
                NtFilingState::CuredLate {
                    filed_form,
                    filed_date,
                    grace_days,
                    has_restatement,
                } => {
                    if !has_restatement {
                        suppressed_metrics.push(super::valuation::SuppressedMetric {
                            metric: "nt_late_filing_cured".to_string(),
                            reason: format!(
                                "{form} ({filing_date}) cured late by {filed_form} filed {filed_date} (past {grace_days}d Rule 12b-25 window)"
                            ),
                        });
                    }
                }
                NtFilingState::DelinquentActive { .. } => {
                    has_uncured_nt_shock = true;
                }
                NtFilingState::None => {}
            }
        }
    } else {
        let mut cured_nt_keys: std::collections::BTreeSet<(String, String)> =
            std::collections::BTreeSet::new();
        if let Some(f) = inputs.forensics {
            if f.acute_sec_shocks_90d
                .iter()
                .any(|s| is_nt_event(s.event_kind))
            {
                has_uncured_nt_shock = true;
            }
            for ev in &f.acute_sec_events_90d {
                if is_nt_event(ev.event_kind) && ev.nt_filing_state.has_restatement() {
                    has_restatement_nt_shock = true;
                }
                if is_nt_event(ev.event_kind)
                    && ev.nt_filing_state.is_cured()
                    && !ev.nt_filing_state.has_restatement()
                {
                    cured_nt_keys.insert((ev.form.clone(), ev.filing_date.clone()));
                    if let Some(note) = ev
                        .cure_annotation
                        .as_deref()
                        .map(str::to_string)
                        .or_else(|| ev.nt_filing_state.annotation(&ev.form))
                    {
                        suppressed_metrics.push(super::valuation::SuppressedMetric {
                            metric: "nt_late_filing_cured".to_string(),
                            reason: format!("{} ({}) cured: {note}", ev.form, ev.filing_date),
                        });
                    }
                }
            }
        }
        if let Some(events) = inputs.acute_events {
            for ev in events {
                if is_nt_event(ev.event_kind)
                    && is_date_within_age(&ev.filing_date, as_of_date, 90)
                    && !cured_nt_keys.contains(&(ev.form.clone(), ev.filing_date.clone()))
                {
                    has_uncured_nt_shock = true;
                }
            }
        }
    }

    if has_non_nt_distress_shock || has_uncured_nt_shock || has_restatement_nt_shock {
        push(ForensicTrigger::AcuteAccountingOrDistressShock);
    }

    if has_recent_debt_203 {
        let principal_mat = max_debt_203_principal_usd
            .map(|p| assess_debt_obligation_materiality(inputs, Some(p), t));
        let distress_mat =
            has_distress_debt_203.then(|| assess_debt_obligation_materiality(inputs, None, t));
        let is_material = |m: &Option<DebtObligationMateriality>| {
            m.as_ref()
                .is_some_and(DebtObligationMateriality::is_material)
        };
        if is_material(&principal_mat) || is_material(&distress_mat) {
            push(ForensicTrigger::MaterialDebtShock);
        } else if let Some(reason) = [principal_mat, distress_mat]
            .into_iter()
            .flatten()
            .find_map(|m| match m {
                DebtObligationMateriality::DataUnavailable { reason } => Some(reason),
                _ => None,
            })
        {
            suppressed_metrics.push(super::valuation::SuppressedMetric {
                metric: "material_sec_debt_shock".to_string(),
                reason,
            });
        }
    }

    // Routine 10-Q/10-K churn or non-severe risk keywords corroborate existing quantitative
    // deterioration without activating the hard forensic gate standalone.
    drop(push);
    let has_quantitative_trigger =
        base_fcf_negative || triggers.iter().any(|tr| tr.is_quantitative());
    if has_churn_or_info_kw
        && has_quantitative_trigger
        && !triggers.contains(&ForensicTrigger::FilingRiskChurn)
    {
        triggers.push(ForensicTrigger::FilingRiskChurn);
    }

    let active = triggers.iter().any(|tr| tr.is_hard_gate());

    ForensicGateAssessment {
        active,
        has_computed_forensics,
        base_fcf_negative,
        triggers,
        severe_keywords,
        informational_keywords,
        max_filing_jaccard_churn: max_churn.map(super::round2),
        suppressed_metrics,
    }
}

/// Typed materiality evaluation for recent Form 8-K Item 2.03 direct financial obligations.
/// Fails closed when neither XBRL `gross_debt / enterprise_value` nor parsed Item 2.03 dollar
/// principal against `live_market_cap` (or `total_assets`) is available.
#[derive(Debug, Clone, PartialEq)]
pub enum DebtObligationMateriality {
    MaterialByBalanceSheetDebtToEv {
        debt_to_ev: f64,
    },
    MaterialByParsedPrincipal {
        principal_usd: f64,
        denominator_usd: f64,
        denominator_basis: &'static str,
        ratio: f64,
    },
    Immaterial,
    DataUnavailable {
        reason: String,
    },
}

impl DebtObligationMateriality {
    /// Returns `true` when Item 2.03 materiality is confirmed on hard XBRL or parsed principal inputs.
    #[must_use]
    pub const fn is_material(&self) -> bool {
        matches!(
            self,
            Self::MaterialByBalanceSheetDebtToEv { .. } | Self::MaterialByParsedPrincipal { .. }
        )
    }
}

/// Evaluates Item 2.03 materiality with strict principal precedence:
/// 1. When `parsed_principal_usd` is `Some(p)`, materiality is decided strictly by principal ratio
///    against `min(live_market_cap, total_assets)` or `enterprise_value` — baseline `gross_debt / EV`
///    never escalates a small parsed obligation.
/// 2. When `parsed_principal_usd` is `None`, `MaterialByBalanceSheetDebtToEv` applies solely when
///    the 8-K text carries an explicit distress/default/acceleration or credit-replacement indicator.
#[must_use]
pub fn assess_debt_obligation_materiality(
    inputs: &EmpiricalFlagInputs<'_>,
    parsed_principal_usd: Option<f64>,
    t: &RegimeThresholds,
) -> DebtObligationMateriality {
    if let Some(principal) = finite_pos(parsed_principal_usd) {
        let mc = inputs.valuation.and_then(|v| finite_pos(v.market_cap_usd));
        let ta_explicit = finite_pos(inputs.total_assets_usd);
        let sloan_ta = inputs
            .forensics
            .and_then(|f| f.sloan_accruals.as_value())
            .and_then(|s| finite_pos(Some(s.avg_total_assets_usd)));
        let min_mc_ta = match (mc, ta_explicit) {
            (Some(m), Some(a)) => Some((m.min(a), "min(live_market_cap,total_assets)")),
            (Some(m), None) => Some((m, "live_market_cap")),
            (None, Some(a)) => Some((a, "total_assets")),
            (None, None) => sloan_ta.map(|a| (a, "avg_total_assets")),
        };
        let ev_denom = inputs
            .valuation
            .and_then(|v| finite_pos(v.enterprise_value_usd))
            .map(|e| (e, "enterprise_value"));

        let best = [min_mc_ta, ev_denom]
            .into_iter()
            .flatten()
            .filter_map(|(denom, basis)| {
                let ratio = principal / denom;
                ratio.is_finite().then_some((denom, basis, ratio))
            })
            .max_by(|(_, _, r1), (_, _, r2)| r1.total_cmp(r2));

        return match best {
            Some((denominator_usd, denominator_basis, ratio)) => {
                if ratio >= t.material_debt_principal_ratio_min {
                    DebtObligationMateriality::MaterialByParsedPrincipal {
                        principal_usd: principal,
                        denominator_usd,
                        denominator_basis,
                        ratio,
                    }
                } else {
                    DebtObligationMateriality::Immaterial
                }
            }
            None => DebtObligationMateriality::DataUnavailable {
                reason: "8-K Item 2.03 principal extracted but market_cap, total_assets, and enterprise_value are unavailable".to_string(),
            },
        };
    }

    let as_of_date = inputs
        .as_of
        .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok());
    let has_distress_indicator = inputs.acute_events.is_some_and(|events| {
        events.iter().any(|ev| {
            ev.event_kind == SecAcuteEventKind::Item203DirectFinancialObligation
                && is_date_within_age(
                    &ev.filing_date,
                    as_of_date,
                    t.debt_obligation_acute_window_days,
                )
                && ev.details.obligation_distress_indicator == Some(true)
        })
    });
    if !has_distress_indicator {
        return DebtObligationMateriality::Immaterial;
    }

    let xbrl_debt = inputs
        .valuation
        .and_then(|v| v.ev_components.as_ref())
        .and_then(|ev| finite(ev.total_debt_usd))
        .filter(|d| *d >= 0.0);
    let ev_usd = inputs
        .valuation
        .and_then(|v| finite_pos(v.enterprise_value_usd));
    match (xbrl_debt, ev_usd) {
        (Some(debt), Some(ev)) => {
            let debt_to_ev = debt / ev;
            if !debt_to_ev.is_finite() {
                DebtObligationMateriality::DataUnavailable {
                    reason: "8-K Item 2.03 unparsed distress obligation materiality unverified: non-finite XBRL gross_debt/EV ratio".to_string(),
                }
            } else if debt_to_ev >= t.material_debt_to_ev_min {
                DebtObligationMateriality::MaterialByBalanceSheetDebtToEv { debt_to_ev }
            } else {
                DebtObligationMateriality::Immaterial
            }
        }
        _ => DebtObligationMateriality::DataUnavailable {
            reason: "8-K Item 2.03 unparsed distress obligation materiality unverified: XBRL gross_debt/EV unavailable".to_string(),
        },
    }
}

/// Evaluates whether a single 8-K Item 2.03 acute event qualifies as a material debt shock
/// on its own principal or distress indicator (never cross-contaminating sibling Item 2.03 events).
#[must_use]
pub fn is_item_203_event_material_debt_shock(
    ev: &super::forensics::AcuteSecEventSummary,
    inputs: &EmpiricalFlagInputs<'_>,
    t: &RegimeThresholds,
) -> bool {
    if ev.event_kind != SecAcuteEventKind::Item203DirectFinancialObligation {
        return false;
    }
    let as_of_date = inputs
        .as_of
        .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok());
    if !is_date_within_age(
        &ev.filing_date,
        as_of_date,
        t.debt_obligation_acute_window_days,
    ) {
        return false;
    }
    if finite_pos(ev.details.obligation_principal_usd)
        .is_some_and(|p| assess_debt_obligation_materiality(inputs, Some(p), t).is_material())
    {
        return true;
    }
    if ev.details.obligation_distress_indicator == Some(true) {
        let single_event = [crate::db::repo::SecAcuteEventRecord {
            event_kind: ev.event_kind,
            filing_date: ev.filing_date.clone(),
            details: crate::db::repo::AcuteEventDetails {
                obligation_principal_usd: ev.details.obligation_principal_usd,
                obligation_distress_indicator: ev.details.obligation_distress_indicator,
                ..Default::default()
            },
            ..Default::default()
        }];
        let single_inputs = EmpiricalFlagInputs {
            acute_events: Some(&single_event),
            ..*inputs
        };
        return assess_debt_obligation_materiality(&single_inputs, None, t).is_material();
    }
    false
}

#[must_use]
pub fn is_cash_generative_compounder(forensics: Option<&ForensicsStats>) -> bool {
    let Some(f) = forensics else {
        return false;
    };
    let has_compounding_moat = f.roic.as_value().is_some_and(|r| {
        let Some(median_5y) = finite(r.roic_5y_median_pct) else {
            return false;
        };
        if median_5y < 15.0 {
            return false;
        }
        let window_start = r.annual.len().saturating_sub(5);
        let last5: Vec<f64> = r.annual[window_start..]
            .iter()
            .filter_map(|(_, v)| finite(Some(*v)))
            .collect();
        if last5.len() < 4 {
            return false;
        }
        let Some(&latest_roic) = last5.last() else {
            return false;
        };
        let min_roic_5y = last5.iter().copied().fold(f64::INFINITY, f64::min);
        let max_roic_5y = last5.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        min_roic_5y >= 8.0 && latest_roic >= 0.70 * max_roic_5y
    });
    let has_positive_adj_fcf = f
        .sbc_fcf
        .as_value()
        .and_then(|s| finite(Some(s.sbc_adjusted_fcf_ttm_usd)))
        .is_some_and(|adj_fcf| adj_fcf > 0.0);
    has_compounding_moat && has_positive_adj_fcf
}

/// Pure, exhaustive orthogonal regime classifier.
#[must_use]
pub fn classify_regime(
    inputs: &EmpiricalFlagInputs<'_>,
    t: &RegimeThresholds,
) -> ContrarianRegimeAssessment {
    let valuation_state = classify_valuation_with_forensics(inputs.valuation, inputs.forensics, t);
    let crowd_state = classify_crowd(inputs, t);
    let forensic_gate = evaluate_forensic_gate(inputs, t);

    let as_of_date = inputs
        .as_of
        .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok());

    let neg_revisions = inputs
        .eps_revisions
        .filter(|r| r.status == MetricStatus::Ok)
        .is_some_and(|r| eps_revision_direction(r).1);

    let form_144_distinct_sellers = inputs.acute_events.map_or(0, |events| {
        super::positioning::summarize_form144_supply_90d(events, as_of_date).distinct_insiders
    });
    let discretionary_selling = inputs
        .insiders
        .filter(|i| i.status == MetricStatus::Ok)
        .is_some_and(|i| is_heavy_discretionary_selling(i, inputs.as_of))
        || form_144_distinct_sellers >= 2;

    let mut all_triggers = forensic_gate.triggers.clone();
    if neg_revisions && !all_triggers.contains(&ForensicTrigger::NegativeEpsRevisions) {
        all_triggers.push(ForensicTrigger::NegativeEpsRevisions);
    }
    if discretionary_selling
        && !all_triggers.contains(&ForensicTrigger::DiscretionaryInsiderSelling)
    {
        all_triggers.push(ForensicTrigger::DiscretionaryInsiderSelling);
    }

    let low_confidence = inputs.confidence_cap == Some(ConfidenceCap::Low);
    let has_any_disconfirmation = !all_triggers.is_empty();
    let disconfirmed = forensic_gate.active
        || (valuation_state == ValuationState::Cheap && has_any_disconfirmation);

    if disconfirmed {
        let mut confidence_capped = false;
        let compounder = is_cash_generative_compounder(inputs.forensics);
        let regime = match (valuation_state, crowd_state) {
            (ValuationState::Cheap, CrowdState::Elevated) => {
                if low_confidence {
                    confidence_capped = true;
                    if compounder {
                        ContrarianRegime::ContestedCompounder
                    } else {
                        ContrarianRegime::ValueTrap
                    }
                } else if compounder {
                    ContrarianRegime::CrowdedContestedCompounder
                } else {
                    ContrarianRegime::CrowdedValueTrap
                }
            }
            (ValuationState::Cheap, _) => {
                if low_confidence || crowd_state == CrowdState::Unconfirmed {
                    confidence_capped = true;
                }
                if compounder {
                    ContrarianRegime::ContestedCompounder
                } else {
                    ContrarianRegime::ValueTrap
                }
            }
            (ValuationState::Rich, CrowdState::Elevated) => {
                if low_confidence {
                    confidence_capped = true;
                    ContrarianRegime::RichMultipleDivergence
                } else {
                    ContrarianRegime::CrowdedRichDivergence
                }
            }
            (ValuationState::Rich, _) => {
                if low_confidence || crowd_state == CrowdState::Unconfirmed {
                    confidence_capped = true;
                }
                ContrarianRegime::RichMultipleDivergence
            }
            (ValuationState::Neutral, CrowdState::Elevated) => {
                if low_confidence {
                    confidence_capped = true;
                }
                ContrarianRegime::FundamentalDeterioration
            }
            (ValuationState::Neutral, _) => {
                if low_confidence {
                    confidence_capped = true;
                }
                ContrarianRegime::FundamentalDeterioration
            }
            (ValuationState::Unobservable, _) => {
                confidence_capped = true;
                ContrarianRegime::FundamentalDeterioration
            }
        };
        let reasons = all_triggers
            .iter()
            .map(|tr| tr.as_str().to_string())
            .collect();
        return ContrarianRegimeAssessment {
            regime: Some(regime),
            conviction_tier: None,
            valuation_state,
            crowd_state,
            forensic_triggers: all_triggers,
            confidence_capped,
            reasons,
        };
    }

    let neglect_eligible = valuation_state == ValuationState::Cheap
        && matches!(crowd_state, CrowdState::Cooling | CrowdState::Baseline)
        && !inputs.crowd_telemetry_degraded
        && forensic_gate.has_computed_forensics
        && !has_any_disconfirmation
        && !low_confidence;

    if neglect_eligible {
        let elevated = inputs
            .insiders
            .filter(|i| i.status == MetricStatus::Ok)
            .and_then(|i| i.discretionary_cluster_buy_30d.as_ref())
            .is_some_and(|c| {
                c.distinct_insiders >= 2
                    && is_optional_date_fresh(c.window_end.as_deref(), as_of_date, 30)
            });
        let mut reasons = vec![
            "compressed_or_depressed_valuation".to_string(),
            "intact_accrual_and_cash_forensics".to_string(),
            "zero_90d_acute_distress_shocks".to_string(),
            "muted_retail_chatter".to_string(),
        ];
        if elevated {
            reasons.push("discretionary_insider_buys_30d".to_string());
        }
        return ContrarianRegimeAssessment {
            regime: Some(ContrarianRegime::ContrarianNeglect),
            conviction_tier: Some(if elevated {
                ContrarianConvictionTier::Elevated
            } else {
                ContrarianConvictionTier::Standard
            }),
            valuation_state,
            crowd_state,
            forensic_triggers: Vec::new(),
            confidence_capped: false,
            reasons,
        };
    }

    ContrarianRegimeAssessment {
        regime: None,
        conviction_tier: None,
        valuation_state,
        crowd_state,
        forensic_triggers: all_triggers,
        confidence_capped: low_confidence,
        reasons: Vec::new(),
    }
}

#[cfg(test)]
#[expect(
    clippy::too_many_lines,
    reason = "test fixtures and scenario assertions exceed production line budget"
)]
mod tests {
    use super::*;
    use crate::db::repo::SecAcuteEventRecord;
    use crate::stats::capital::{BuybackEfficiency, CapitalStats, NetShareholderYield};
    use crate::stats::forensics::{
        BeneishComponents, BeneishProfile, DilutionProfile, ForensicsStats, PiotroskiComponents,
        PiotroskiProfile, RefinancingCliffProfile, RoicProfile, SbcFcfProfile, SloanProfile,
        WorkingCapitalDivergenceProfile,
    };
    use crate::stats::issuers::{IssuerClass, PeriodBasis};
    use crate::stats::retail_chatter::RetailChatterStats;
    use crate::stats::valuation::EvComponents;
    use crate::stats::{
        AccrualBand, BeneishZone, NewsVelocityStats, RefinancingStress, WikiSpikeContext, WikiStats,
    };

    fn empty_valuation() -> ValuationStats {
        ValuationStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-12-11".into()),
            sources: vec!["sec_xbrl".into(), "finnhub".into()],
            confidence_flag: None,
            market_cap_usd: None,
            enterprise_value_usd: None,
            pe_ttm: None,
            pe_ttm_5y_median: None,
            pe_ttm_5y_pctl: None,
            forward_pe: None,
            pb: None,
            pb_5y_median: None,
            pb_5y_pctl: None,
            ev_ebitda: None,
            ev_ebitda_5y_median: None,
            ev_ebitda_5y_pctl: None,
            fcf_yield_pct: None,
            operating_margin_ttm_pct: None,
            net_cash_pct_mcap: None,
            gross_buyback_yield_pct: None,
            net_diluted_share_chg_yoy_pct: None,
            week_52_high_usd: None,
            week_52_low_usd: None,
            ev_components: None,
            fcf_yield_basis: None,
            suppressed_multiples: Vec::new(),
            pe_5y_band: None,
            pb_5y_band: None,
            ev_ebitda_5y_band: None,
            fcf_yield_tone: None,
            buyback_yield_tone: None,
            pe_suppression_reason: None,
            earnings_yield_ttm_pct: None,
            pe_ttm_display: None,
            forward_earnings_yield_pct: None,
            forward_pe_display: None,
            valuation_history_basis: None,
            pit_history_null_reason: None,
        }
    }

    fn clean_forensics(sloan_ratio: f64, fcf: f64, sbc_adj_fcf: f64) -> ForensicsStats {
        let sbc = (fcf - sbc_adj_fcf).max(0.0);
        let rev = (sbc * 50.0).max(fcf.abs() * 5.0).max(10_000.0);
        let ocf = (fcf + 100.0).max(sbc * 10.0);
        ForensicsStats {
            issuer_class: IssuerClass::GeneralCorporate,
            sbc_fcf: MetricValue::computed(
                SbcFcfProfile {
                    ocf_ttm_usd: ocf,
                    capex_ttm_usd: 100.0,
                    sbc_ttm_usd: sbc,
                    revenue_ttm_usd: rev,
                    fcf_ttm_usd: fcf,
                    sbc_adjusted_fcf_ttm_usd: sbc_adj_fcf,
                    sbc_pct_ocf: Some(10.0),
                    sbc_pct_revenue: 2.0,
                    confidence_flags: Vec::new(),
                    period_basis: PeriodBasis::Ttm4Q,
                    fcf_negative: fcf <= 0.0,
                },
                None,
            ),
            dilution: MetricValue::computed(
                DilutionProfile {
                    diluted_share_cagr_3y_pct: Some(1.0),
                    diluted_share_cagr_5y_pct: Some(1.0),
                    net_share_change_5y_pct: Some(5.0),
                    gross_buybacks_5y_usd: None,
                    net_cost_per_share_retired_usd: None,
                    split_adjusted: true,
                    headline_cagr_pct: Some(1.0),
                    dilution_band: DilutionBand::Neutral,
                    headline_horizon_years: Some(5),
                },
                None,
            ),
            sloan_accruals: MetricValue::computed(
                SloanProfile {
                    ratio: sloan_ratio,
                    net_income_usd: 500.0,
                    ocf_usd: 500.0 - sloan_ratio * 10_000.0,
                    avg_total_assets_usd: 10_000.0,
                    ratio_pct: sloan_ratio * 100.0,
                    band: if sloan_ratio >= 0.10 {
                        AccrualBand::High
                    } else if sloan_ratio >= 0.05 {
                        AccrualBand::Elevated
                    } else {
                        AccrualBand::Normal
                    },
                    period_label: Some("FY25".into()),
                },
                None,
            ),
            piotroski: MetricValue::computed(
                PiotroskiProfile {
                    score: 6,
                    available_components: 9,
                    components: PiotroskiComponents::default(),
                    latest_period_end: "2025-12-31".into(),
                    prior_period_end: "2024-12-31".into(),
                    is_weak: false,
                },
                None,
            ),
            beneish: MetricValue::computed(
                BeneishProfile {
                    components: BeneishComponents::default(),
                    m_score: Some(-2.5),
                    m_score_ex_hypergrowth: None,
                    missing_components: Vec::new(),
                    restated_inputs: false,
                    zone: BeneishZone::Clean,
                    null_reason: None,
                },
                None,
            ),
            working_capital_divergence: MetricValue::computed(
                WorkingCapitalDivergenceProfile {
                    ar_stretch_pct: 1.0,
                    inventory_stretch_vs_revenue_pct: Some(1.0),
                    inventory_stretch_vs_cogs_pct: Some(1.0),
                    delta_dso_days: None,
                    delta_dio_days: None,
                    is_divergent: false,
                    period_basis: Some("FY25 YoY".into()),
                },
                None,
            ),
            roic: MetricValue::computed(
                RoicProfile {
                    annual: vec![("2025-12-31".into(), 18.0)],
                    roic_5y_median_pct: Some(18.0),
                    roiic_3y_pct: Some(15.0),
                    roiic_5y_pct: Some(16.0),
                    note: String::new(),
                    is_compounding_moat: true,
                },
                None,
            ),
            refinancing_cliff: MetricValue::computed(
                RefinancingCliffProfile {
                    period_basis: PeriodBasis::Ttm4Q,
                    total_debt_usd: 100.0,
                    near_term_debt_usd: 10.0,
                    near_term_debt_share_pct: 10.0,
                    effective_interest_rate_pct: 4.0,
                    benchmark_treasury_yield_pct: 4.5,
                    benchmark_credit_spread_pct: 1.0,
                    benchmark_refi_rate_pct: 5.5,
                    benchmark_rate_basis:
                        crate::stats::RefinancingRateBasis::LiveTreasuryAndCreditSpread,
                    used_fallback_rate: false,
                    trailing_interest_expense_usd: 4.0,
                    incremental_interest_usd: 0.15,
                    pro_forma_interest_usd: 4.15,
                    trailing_interest_coverage_x: 10.0,
                    pro_forma_interest_coverage_x: 9.6,
                    incremental_interest_pct_fcf: Some(0.1),
                    net_cash_balance_sheet: true,
                    retailer_leases_adjusted: false,
                    operating_leases_excluded_usd: Some(0.0),
                    refinancing_cliff: false,
                },
                None,
            ),
            balance_sheet_delta: MetricValue::unavailable(&["total_debt"]),
            acute_sec_shocks_90d: Vec::new(),
            acute_sec_events_90d: Vec::new(),
        }
    }

    fn wiki_sample(pctl: Option<f64>, ratio: Option<f64>) -> WikiStats {
        WikiStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-12-10".into()),
            slug: Some("Test_Co".into()),
            slug_verified: true,
            spike_context: Some(WikiSpikeContext::Normal),
            avg_7d_views_per_day: Some(1000.0),
            median_90d_views_per_day: Some(1000.0),
            ratio_7d_to_90d_median: ratio,
            percentile_90d: pctl,
            log_z_score: None,
            log_mad_z: None,
            sample_days: 90,
            percentile_band: None,
            is_possible_redirect: false,
        }
    }

    fn chatter_sample(
        status: MetricStatus,
        rank: Option<i64>,
        mentions: Option<i64>,
        pctl: Option<f64>,
        ratio: Option<f64>,
    ) -> RetailChatterStats {
        RetailChatterStats {
            status,
            reason: None,
            as_of: Some("2026-12-12".into()),
            source: Some("apewisdom".into()),
            sample_days: if pctl.is_some() { 35 } else { 8 },
            rank,
            rank_24h_ago: Some(7),
            mentions_24h: mentions,
            mentions_24h_ago: Some(67),
            upvotes_24h: Some(100),
            percentile_90d: pctl,
            mentions_log_mad_z: None,
            percentile_band: None,
            mentions_24h_ratio: ratio,
        }
    }

    #[test]
    fn prop_no_rich_value_trap() {
        let ev_ebitdas = [None, Some(15.0), Some(28.0), Some(132.1)];
        let pbs = [None, Some(3.0), Some(9.5), Some(15.4)];
        let fwd_pes = [None, Some(25.0), Some(55.0), Some(196.3)];
        let fcf_yields = [None, Some(0.2), Some(2.5)];
        let wiki_pcts = [None, Some(25.0), Some(40.0), Some(92.0)];
        let retail_pcts = [None, Some(30.0), Some(88.0)];
        let sloans = [-0.084, 0.0, 0.12];

        for &ev_eb in &ev_ebitdas {
            for &pb in &pbs {
                for &fpe in &fwd_pes {
                    for &fcf_y in &fcf_yields {
                        let mut val = empty_valuation();
                        val.ev_ebitda = ev_eb;
                        val.ev_ebitda_5y_pctl = ev_eb.map(|_| 80.0);
                        val.pb = pb;
                        val.pb_5y_pctl = pb.map(|_| 50.0);
                        val.forward_pe = fpe;
                        val.fcf_yield_pct = fcf_y;
                        if classify_valuation(Some(&val), &RegimeThresholds::DEFAULT)
                            != ValuationState::Rich
                        {
                            continue;
                        }
                        for &wp in &wiki_pcts {
                            for &rp in &retail_pcts {
                                for &sloan in &sloans {
                                    let wiki = wiki_sample(wp, Some(1.0));
                                    let chatter = chatter_sample(
                                        if rp.is_some() {
                                            MetricStatus::Ok
                                        } else {
                                            MetricStatus::Thin
                                        },
                                        Some(5),
                                        Some(40),
                                        rp,
                                        Some(1.0),
                                    );
                                    let forensics = clean_forensics(sloan, 3_300.0, -997.0);
                                    let inputs = EmpiricalFlagInputs {
                                        wiki: Some(&wiki),
                                        retail_chatter: Some(&chatter),
                                        valuation: Some(&val),
                                        forensics: Some(&forensics),
                                        as_of: Some("2026-12-12"),
                                        ..Default::default()
                                    };
                                    let res = classify_regime(&inputs, &RegimeThresholds::DEFAULT);
                                    assert!(
                                        !matches!(
                                            res.regime,
                                            Some(
                                                ContrarianRegime::ValueTrap
                                                    | ContrarianRegime::CrowdedValueTrap
                                                    | ContrarianRegime::ContestedCompounder
                                                    | ContrarianRegime::CrowdedContestedCompounder
                                            )
                                        ),
                                        "Rich valuation emitted value trap or contested compounder: {res:?}"
                                    );
                                    if let Some(headline) = res.display_headline() {
                                        assert!(
                                            !headline.to_ascii_lowercase().contains("value trap"),
                                            "Rich headline must never mention value trap: {headline}"
                                        );
                                    }
                                    let flags = super::super::evaluate_empirical_flags_with_regime(
                                        &inputs, &res,
                                    );
                                    assert!(
                                        !flags.iter().any(|f| f.as_str().contains("value_trap")),
                                        "Rich flags must never emit value_trap: {flags:?}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn prop_no_baselineless_crowding() {
        for rank in 1..=50 {
            for &wiki_pct in &[10.0, 40.3, 59.9] {
                for &mentions in &[0, 5, 36, 500] {
                    for &ratio in &[None, Some(0.3), Some(0.54), Some(1.2)] {
                        let wiki = wiki_sample(Some(wiki_pct), Some(1.1));
                        let chatter = chatter_sample(
                            MetricStatus::Thin,
                            Some(rank),
                            Some(mentions),
                            None,
                            ratio,
                        );
                        let news = NewsVelocityStats {
                            status: MetricStatus::Thin,
                            reason: None,
                            as_of: Some("2026-12-11".into()),
                            baseline_source: None,
                            sample_days: 30,
                            confidence_flag: None,
                            unique_clusters_3d: Some(120),
                            raw_articles_3d: Some(130),
                            syndication_ratio_3d: None,
                            distinct_publishers_3d: Some(3),
                            median_90d_3d_clusters: None,
                            ratio_3d_to_90d_median: None,
                            percentile_90d: None,
                            log_mad_z: None,
                            poisson_tail_p: None,
                            dominant_event_type: None,
                            catalyst_share_pct: None,
                            event_breakdown_3d: None,
                            percentile_band: None,
                            baseline_windows: None,
                        };
                        let inputs = EmpiricalFlagInputs {
                            wiki: Some(&wiki),
                            retail_chatter: Some(&chatter),
                            news_velocity: Some(&news),
                            as_of: Some("2026-12-12"),
                            ..Default::default()
                        };
                        let state = classify_crowd(&inputs, &RegimeThresholds::DEFAULT);
                        assert_ne!(
                            state,
                            CrowdState::Elevated,
                            "rank={rank}, wiki={wiki_pct}, mentions={mentions}, ratio={ratio:?} must never be Elevated without 90d baseline"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn prop_accrual_sign_fidelity() {
        for &sloan_ratio in &[-0.35, -0.084, -0.001, 0.0] {
            for &fcf_pair in &[(3_300.0, -997.0), (1_000.0, 500.0), (-200.0, -400.0)] {
                let mut val = empty_valuation();
                val.ev_ebitda = Some(132.1);
                val.forward_pe = Some(196.3);
                let forensics = clean_forensics(sloan_ratio, fcf_pair.0, fcf_pair.1);
                let inputs = EmpiricalFlagInputs {
                    valuation: Some(&val),
                    forensics: Some(&forensics),
                    as_of: Some("2026-12-12"),
                    ..Default::default()
                };
                let res = classify_regime(&inputs, &RegimeThresholds::DEFAULT);
                assert!(
                    !res.forensic_triggers
                        .contains(&ForensicTrigger::SloanAccrualsElevated)
                        && !res
                            .forensic_triggers
                            .contains(&ForensicTrigger::SloanAccrualsHigh),
                    "non-positive Sloan accruals ({sloan_ratio}) must never trigger AccrualBloat"
                );
                for lbl in res.dynamic_reason_labels() {
                    assert!(
                        !lbl.to_ascii_lowercase().contains("accrual"),
                        "non-positive accruals leaked into reason label '{lbl}'"
                    );
                }
            }
        }
    }

    #[test]
    fn prop_missing_data_monotonicity() {
        let rank_conviction = |res: &ContrarianRegimeAssessment| -> u8 {
            match res.regime {
                None => 0,
                Some(ContrarianRegime::FundamentalDeterioration) => 1,
                Some(
                    ContrarianRegime::ValueTrap
                    | ContrarianRegime::ContestedCompounder
                    | ContrarianRegime::RichMultipleDivergence
                    | ContrarianRegime::ContrarianNeglect,
                ) => 2,
                Some(
                    ContrarianRegime::CrowdedValueTrap
                    | ContrarianRegime::CrowdedContestedCompounder
                    | ContrarianRegime::CrowdedRichDivergence,
                ) => 3,
            }
        };

        // Start from neutral/partial baseline fixtures across clean vs disconfirmed states
        for &clean in &[true, false] {
            let mut val = empty_valuation();
            val.pb = Some(2.0);
            val.pb_5y_pctl = Some(50.0);
            val.ev_ebitda = Some(12.0);
            val.ev_ebitda_5y_pctl = Some(50.0);
            val.fcf_yield_pct = Some(4.0);
            let wiki = wiki_sample(Some(55.0), Some(1.0));
            let chatter =
                chatter_sample(MetricStatus::Ok, Some(40), Some(15), Some(55.0), Some(1.0));
            let forensics = if clean {
                clean_forensics(-0.02, 500.0, 450.0)
            } else {
                clean_forensics(0.12, 500.0, -50.0)
            };
            let base = classify_regime(
                &EmpiricalFlagInputs {
                    wiki: Some(&wiki),
                    retail_chatter: Some(&chatter),
                    valuation: Some(&val),
                    forensics: Some(&forensics),
                    as_of: Some("2026-12-12"),
                    confidence_cap: Some(ConfidenceCap::Moderate),
                    ..Default::default()
                },
                &RegimeThresholds::DEFAULT,
            );

            // Drop each dimension individually or lower cap to Low; conviction must never increase.
            let drop_val = empty_valuation();
            let drop_wiki = wiki_sample(None, None);
            let drop_chatter = chatter_sample(MetricStatus::Missing, None, None, None, None);
            let cases = [
                EmpiricalFlagInputs {
                    wiki: Some(&drop_wiki),
                    retail_chatter: Some(&chatter),
                    valuation: Some(&val),
                    forensics: Some(&forensics),
                    as_of: Some("2026-12-12"),
                    confidence_cap: Some(ConfidenceCap::Moderate),
                    ..Default::default()
                },
                EmpiricalFlagInputs {
                    wiki: Some(&wiki),
                    retail_chatter: Some(&drop_chatter),
                    valuation: Some(&val),
                    forensics: Some(&forensics),
                    as_of: Some("2026-12-12"),
                    confidence_cap: Some(ConfidenceCap::Moderate),
                    ..Default::default()
                },
                EmpiricalFlagInputs {
                    wiki: Some(&wiki),
                    retail_chatter: Some(&chatter),
                    valuation: Some(&drop_val),
                    forensics: Some(&forensics),
                    as_of: Some("2026-12-12"),
                    confidence_cap: Some(ConfidenceCap::Low),
                    ..Default::default()
                },
                EmpiricalFlagInputs {
                    wiki: Some(&wiki),
                    retail_chatter: Some(&chatter),
                    valuation: Some(&val),
                    forensics: None,
                    as_of: Some("2026-12-12"),
                    confidence_cap: Some(ConfidenceCap::Low),
                    ..Default::default()
                },
            ];
            for c in cases {
                let degraded = classify_regime(&c, &RegimeThresholds::DEFAULT);
                assert!(
                    rank_conviction(&degraded) <= rank_conviction(&base),
                    "missing data upgraded conviction from {base:?} to {degraded:?}"
                );
            }
        }
    }

    #[test]
    fn archetype_fixture_a_tsla_2026_12_12() {
        let mut val = empty_valuation();
        val.market_cap_usd = Some(1_380_000_000_000.0);
        val.enterprise_value_usd = Some(1_342_646_600_000.0);
        val.pe_ttm = None;
        val.pe_suppression_reason = Some(PeSuppressionReason::OutlierGt200);
        val.forward_pe = Some(196.34);
        val.pb = Some(15.45);
        val.pb_5y_pctl = Some(50.0);
        val.ev_ebitda = Some(132.12);
        val.ev_ebitda_5y_pctl = Some(80.0);
        val.fcf_yield_pct = Some(0.24);
        val.net_cash_pct_mcap = Some(2.72);
        val.ev_components = Some(EvComponents {
            market_cap_usd: Some(1_380_000_000_000.0),
            total_debt_usd: Some(7_956_000_000.0),
            cash_st_inv_usd: Some(45_447_000_000.0),
            preferred_stock_usd: Some(0.0),
            minority_interest_usd: Some(546_000_000.0),
            operating_lease_liability_usd: Some(6_922_000_000.0),
        });

        let wiki = wiki_sample(Some(40.34), Some(0.94));
        let chatter = chatter_sample(MetricStatus::Thin, Some(15), Some(36), None, Some(0.54));
        let forensics = clean_forensics(-0.084, 3_303_000_000.0, -997_000_000.0);
        let events = vec![SecAcuteEventRecord {
            symbol: "TSLA".into(),
            accession_no: "0001628280-26-063820".into(),
            event_kind: SecAcuteEventKind::Item203DirectFinancialObligation,
            form: "8-K".into(),
            item_code: Some("2.03".into()),
            filing_date: "2026-09-29".into(),
            acceptance_datetime: None,
            updated_at: 0,
            ..Default::default()
        }];
        let diffs = vec![
            FilingDiffGateInput {
                form: "10-Q",
                item_code: "liquidity",
                is_material: true,
                jaccard_churn: Some(0.733),
                risk_keywords: None,
            },
            FilingDiffGateInput {
                form: "DEF 14A",
                item_code: "clawback",
                is_material: true,
                jaccard_churn: Some(1.0),
                risk_keywords: Some("restatement"),
            },
            FilingDiffGateInput {
                form: "10-K",
                item_code: "risk_factors",
                is_material: true,
                jaccard_churn: Some(0.778),
                risk_keywords: None,
            },
        ];

        let res = classify_regime(
            &EmpiricalFlagInputs {
                wiki: Some(&wiki),
                retail_chatter: Some(&chatter),
                valuation: Some(&val),
                forensics: Some(&forensics),
                acute_events: Some(&events),
                filing_diffs: Some(&diffs),
                as_of: Some("2026-12-12"),
                confidence_cap: Some(ConfidenceCap::Moderate),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert_eq!(
            res.valuation_state,
            ValuationState::Rich,
            "TSLA must be Rich"
        );
        assert_eq!(res.crowd_state, CrowdState::Cooling, "TSLA must be Cooling");
        assert_eq!(
            res.regime,
            Some(ContrarianRegime::RichMultipleDivergence),
            "TSLA must be RichMultipleDivergence"
        );
        assert_eq!(
            res.forensic_triggers,
            vec![
                ForensicTrigger::SbcTurnsPositiveFcfNegative,
                ForensicTrigger::FilingRiskChurn,
            ],
            "TSLA must only report SBC flip + corroborating churn"
        );
        assert_eq!(
            res.display_headline().as_deref(),
            Some("Rich multiple / fundamental divergence"),
            "unexpected TSLA headline"
        );
    }

    #[test]
    fn archetype_fixtures_b_through_f() {
        // Fixture B: True Crowded Value Trap
        let mut val_b = empty_valuation();
        val_b.ev_ebitda = Some(6.5);
        val_b.ev_ebitda_5y_pctl = Some(15.0);
        val_b.forward_pe = Some(7.5);
        val_b.net_cash_pct_mcap = Some(-35.0);
        val_b.enterprise_value_usd = Some(10_000.0);
        val_b.ev_components = Some(EvComponents {
            market_cap_usd: Some(6_000.0),
            total_debt_usd: Some(4_500.0),
            cash_st_inv_usd: Some(500.0),
            preferred_stock_usd: None,
            minority_interest_usd: None,
            operating_lease_liability_usd: None,
        });
        let for_b = clean_forensics(0.12, 100.0, -50.0);
        let events_b = vec![SecAcuteEventRecord {
            symbol: "TRPB".into(),
            accession_no: "0001".into(),
            event_kind: SecAcuteEventKind::Item203DirectFinancialObligation,
            form: "8-K".into(),
            item_code: Some("2.03".into()),
            filing_date: "2026-12-01".into(),
            acceptance_datetime: None,
            details: crate::db::repo::AcuteEventDetails {
                obligation_distress_indicator: Some(true),
                ..Default::default()
            },
            updated_at: 0,
            ..Default::default()
        }];
        let wiki_hi = wiki_sample(Some(92.0), Some(1.9));
        let retail_hi = chatter_sample(MetricStatus::Ok, Some(10), Some(40), Some(88.0), Some(1.4));
        let res_b = classify_regime(
            &EmpiricalFlagInputs {
                wiki: Some(&wiki_hi),
                retail_chatter: Some(&retail_hi),
                valuation: Some(&val_b),
                forensics: Some(&for_b),
                acute_events: Some(&events_b),
                as_of: Some("2026-12-12"),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert_eq!(
            res_b.regime,
            Some(ContrarianRegime::CrowdedValueTrap),
            "Fixture B"
        );
        assert!(
            res_b
                .forensic_triggers
                .contains(&ForensicTrigger::SloanAccrualsHigh)
                && res_b
                    .forensic_triggers
                    .contains(&ForensicTrigger::MaterialDebtShock),
            "Fixture B must include SloanAccrualsHigh + MaterialDebtShock"
        );

        // Fixture C: Quiet Value Trap
        let wiki_lo = wiki_sample(Some(25.0), Some(0.8));
        let retail_lo = chatter_sample(MetricStatus::Ok, Some(120), Some(2), Some(30.0), Some(0.9));
        let res_c = classify_regime(
            &EmpiricalFlagInputs {
                wiki: Some(&wiki_lo),
                retail_chatter: Some(&retail_lo),
                valuation: Some(&val_b),
                forensics: Some(&for_b),
                acute_events: Some(&events_b),
                as_of: Some("2026-12-12"),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert_eq!(res_c.regime, Some(ContrarianRegime::ValueTrap), "Fixture C");
        assert_eq!(
            res_c.display_headline().as_deref(),
            Some("Value trap"),
            "Fixture C label"
        );

        // Fixture D: Crowded Hype / Fundamental Divergence
        let mut val_d = empty_valuation();
        val_d.ev_ebitda = Some(40.0);
        val_d.ev_ebitda_5y_pctl = Some(92.0);
        val_d.forward_pe = Some(65.0);
        let for_d = clean_forensics(0.01, 200.0, -40.0);
        let res_d = classify_regime(
            &EmpiricalFlagInputs {
                wiki: Some(&wiki_hi),
                retail_chatter: Some(&retail_hi),
                valuation: Some(&val_d),
                forensics: Some(&for_d),
                as_of: Some("2026-12-12"),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert_eq!(
            res_d.regime,
            Some(ContrarianRegime::CrowdedRichDivergence),
            "Fixture D"
        );
        assert_eq!(
            res_d.display_headline().as_deref(),
            Some("Crowded hype / fundamental divergence"),
            "Fixture D label"
        );

        // Fixture E: Cold-Start / Thin Cache Ticker
        let mut val_e = empty_valuation();
        val_e.status = MetricStatus::Thin;
        let wiki_e = wiki_sample(None, None);
        let chatter_e = chatter_sample(MetricStatus::Thin, Some(12), Some(30), None, None);
        let clean_for = clean_forensics(-0.02, 500.0, 400.0);
        let res_e = classify_regime(
            &EmpiricalFlagInputs {
                wiki: Some(&wiki_e),
                retail_chatter: Some(&chatter_e),
                valuation: Some(&val_e),
                forensics: Some(&clean_for),
                as_of: Some("2026-12-12"),
                confidence_cap: Some(ConfidenceCap::Low),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert_eq!(
            res_e.valuation_state,
            ValuationState::Unobservable,
            "Fixture E val"
        );
        assert_eq!(
            res_e.crowd_state,
            CrowdState::Unconfirmed,
            "Fixture E crowd"
        );
        assert_eq!(
            res_e.regime, None,
            "Fixture E clean cold-start must be None"
        );

        // Fixture F1: Cyclical trough (P/B 0.8x + Fwd P/E 65x) -> Neutral (not Rich);
        // with trailing P/E 65x at 0.8x P/B -> Cheap.
        let mut val_cyc = empty_valuation();
        val_cyc.pb = Some(0.8);
        val_cyc.forward_pe = Some(65.0);
        assert_eq!(
            classify_valuation(Some(&val_cyc), &RegimeThresholds::DEFAULT),
            ValuationState::Neutral,
            "Cyclical trough at 0.8x P/B + 65x Fwd P/E must not classify Rich (and !Cheap under fwd_pe > 25 guard)"
        );
        let mut val_cyc_ttm = empty_valuation();
        val_cyc_ttm.pb = Some(0.8);
        val_cyc_ttm.pe_ttm = Some(65.0);
        assert_eq!(
            classify_valuation(Some(&val_cyc_ttm), &RegimeThresholds::DEFAULT),
            ValuationState::Cheap,
            "Cyclical trough at 0.8x P/B + 65x trailing P/E must classify Cheap, not Rich"
        );

        // Fixture F2: Low-multiple self-percentile (P/E 7.5x at 80th 5y pctl, EV/EBITDA 6.0x) -> Cheap, not Rich
        let mut val_self = empty_valuation();
        val_self.pe_ttm = Some(7.5);
        val_self.pe_ttm_5y_pctl = Some(80.0);
        val_self.ev_ebitda = Some(6.0);
        assert_eq!(
            classify_valuation(Some(&val_self), &RegimeThresholds::DEFAULT),
            ValuationState::Cheap,
            "7.5x P/E at 80th self-percentile must not classify Rich"
        );

        // Fixture F3: Day-2 post-spike (0.60x DoD at 99th 90d pctl) -> Elevated
        let chatter_day2 =
            chatter_sample(MetricStatus::Ok, Some(4), Some(25), Some(99.0), Some(0.60));
        assert_eq!(
            classify_crowd(
                &EmpiricalFlagInputs {
                    wiki: Some(&wiki_lo),
                    retail_chatter: Some(&chatter_day2),
                    as_of: Some("2026-12-12"),
                    ..Default::default()
                },
                &RegimeThresholds::DEFAULT
            ),
            CrowdState::Elevated,
            "Day-2 post-spike with 99th 90d pctl must not be vetoed by DoD ratio"
        );

        // Fixture F4: Routine 10-Q churn + non-severe keyword with clean forensics -> gate inactive
        let routine_diffs = vec![FilingDiffGateInput {
            form: "10-Q",
            item_code: "risk_factors",
            is_material: true,
            jaccard_churn: Some(0.70),
            risk_keywords: Some("impairment"),
        }];
        let gate_f4 = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                forensics: Some(&clean_for),
                filing_diffs: Some(&routine_diffs),
                as_of: Some("2026-12-12"),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            !gate_f4.active,
            "Routine 10-Q churn must not activate gate standalone"
        );
        assert!(
            gate_f4.triggers.is_empty(),
            "Clean forensics + routine churn must emit zero triggers"
        );

        // Suppress unused warning on CapitalStats helper fields if any
        let _cap_unused = CapitalStats {
            issuer_class: IssuerClass::GeneralCorporate,
            waterfall_ttm: MetricValue::unavailable(&["ocf"]),
            waterfall_period_basis: None,
            buyback_efficiency: MetricValue::<BuybackEfficiency>::unavailable(&["buybacks"]),
            shareholder_yield: MetricValue::<NetShareholderYield>::unavailable(&["ocf"]),
            refinancing: MetricValue::<RefinancingStress>::unavailable(&["debt"]),
        };
    }

    #[test]
    fn test_derated_bubble_not_cheap() {
        let mut val = empty_valuation();
        val.ev_ebitda = Some(24.0);
        val.ev_ebitda_5y_median = Some(67.0);
        val.ev_ebitda_5y_pctl = Some(10.0);
        val.forward_pe = Some(42.0);
        val.pb = Some(3.9);
        val.fcf_yield_pct = Some(1.5);
        assert_eq!(
            classify_valuation(Some(&val), &RegimeThresholds::DEFAULT),
            ValuationState::Neutral,
            "De-rated bubble at 24x EV/EBITDA (10th 5y pctl), 42x Fwd P/E, 3.9x P/B must classify Neutral, never Cheap"
        );

        let mut outlier_val = empty_valuation();
        outlier_val.ev_ebitda = Some(6.0);
        outlier_val.pe_suppression_reason = Some(PeSuppressionReason::OutlierGt200);
        assert_ne!(
            classify_valuation(Some(&outlier_val), &RegimeThresholds::DEFAULT),
            ValuationState::Cheap,
            "pe_outlier_gt_200 without deep book or forward P/E support must not classify Cheap"
        );
    }

    #[test]
    fn test_cyclical_ebitda_trough_deep_book_is_cheap() {
        let mut book_trough = empty_valuation();
        book_trough.pb = Some(0.6);
        book_trough.forward_pe = Some(9.0);
        book_trough.ev_ebitda = Some(32.0);
        assert_eq!(
            classify_valuation(Some(&book_trough), &RegimeThresholds::DEFAULT),
            ValuationState::Cheap,
            "Cyclical at 0.6x P/B and 9.0x Fwd P/E during an EBITDA trough (32x EV/EBITDA) must classify Cheap"
        );

        let mut fcf_trough = empty_valuation();
        fcf_trough.forward_pe = Some(9.0);
        fcf_trough.fcf_yield_pct = Some(8.5);
        fcf_trough.ev_ebitda = Some(32.0);
        assert_eq!(
            classify_valuation(Some(&fcf_trough), &RegimeThresholds::DEFAULT),
            ValuationState::Cheap,
            "Cyclical with 9.0x forward P/E and 8.5% FCF yield at 32x trailing EV/EBITDA must classify Cheap"
        );

        let mut cyclical_outlier = empty_valuation();
        cyclical_outlier.pb = Some(0.8);
        cyclical_outlier.ev_ebitda = Some(6.0);
        cyclical_outlier.pe_suppression_reason = Some(PeSuppressionReason::OutlierGt200);
        assert_eq!(
            classify_valuation(Some(&cyclical_outlier), &RegimeThresholds::DEFAULT),
            ValuationState::Cheap,
            "Deep-book cyclical (0.8x P/B) with >200x trailing trough P/E must remain Cheap"
        );
    }

    #[test]
    fn prop_dupont_high_roic_pb_never_overrides_compressed_flow_multiples() {
        for pb in [8.0, 10.5, 12.0, 15.0, 22.0, 35.0, 60.0] {
            let mut val = empty_valuation();
            val.pe_ttm = Some(14.2);
            val.forward_pe = Some(14.5);
            val.ev_ebitda = Some(13.1);
            val.pb = Some(pb);
            val.fcf_yield_pct = Some(4.7);
            val.pe_ttm_5y_pctl = Some(0.0);
            val.ev_ebitda_5y_pctl = Some(0.0);
            val.pb_5y_pctl = Some(15.0);

            let state = classify_valuation(Some(&val), &RegimeThresholds::DEFAULT);
            assert_eq!(
                state,
                ValuationState::Cheap,
                "High DuPont P/B ({pb}x) with compressed P/E/FwdPE/EV-EBITDA must stay Cheap, never Rich"
            );

            // Even with pb_5y_pctl >= 75 and no pctl cheapness, flow compression prevents Rich.
            val.pe_ttm_5y_pctl = None;
            val.ev_ebitda_5y_pctl = None;
            val.pb_5y_pctl = Some(82.0);
            assert_ne!(
                classify_valuation(Some(&val), &RegimeThresholds::DEFAULT),
                ValuationState::Rich,
                "Elevated P/B percentile alone must not trigger Rich when flow multiples are compressed (pb={pb})"
            );
        }
    }

    #[test]
    fn test_gaap_pe_windfall_does_not_mask_rich_forward_and_ev_ebitda() {
        let mut val = empty_valuation();
        val.pe_ttm = Some(10.0);
        val.forward_pe = Some(55.0);
        val.ev_ebitda = Some(40.0);
        val.pb = Some(7.5);
        val.fcf_yield_pct = Some(-1.0);
        assert_eq!(
            classify_valuation(Some(&val), &RegimeThresholds::DEFAULT),
            ValuationState::Rich,
            "One-time GAAP trailing P/E 10x must not shield 55x Fwd P/E and 40x EV/EBITDA from Rich"
        );
    }

    #[test]
    fn test_beneish_counterfactual_sgi_ablation() {
        let mut val = empty_valuation();
        val.pe_ttm = Some(14.2);
        val.forward_pe = Some(14.5);
        val.ev_ebitda = Some(13.1);
        val.pb = Some(12.0);
        val.fcf_yield_pct = Some(4.7);

        let mut clean_hyper = clean_forensics(-0.02, 150.0e9, 141.05e9);
        clean_hyper.beneish = MetricValue::Computed {
            value: BeneishProfile {
                components: BeneishComponents {
                    dsri: Some(1.05),
                    gmi: Some(0.95),
                    aqi: Some(1.00),
                    sgi: Some(2.00),
                    depi: Some(1.00),
                    sgai: Some(0.90),
                    lvgi: Some(0.95),
                    tata: Some(0.02),
                },
                m_score: Some(-1.35),
                m_score_ex_hypergrowth: Some(-2.019),
                missing_components: Vec::new(),
                restated_inputs: false,
                zone: BeneishZone::ManipulationWindow,
                null_reason: None,
            },
            provenance: None,
        };

        let gate_clean = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                valuation: Some(&val),
                forensics: Some(&clean_hyper),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            !gate_clean.active
                && !gate_clean
                    .triggers
                    .contains(&ForensicTrigger::BeneishMManipulationWindow),
            "Clean hypergrowth (SGI=2.0, ex-SGI=-2.02, +4.7% FCF yield) should suppress Beneish: {gate_clean:?}"
        );
        assert!(
            gate_clean
                .suppressed_metrics
                .iter()
                .any(|s| s.metric == "forensics.beneish"
                    && s.reason.contains("m_score_ex_hypergrowth")),
            "Suppression reason must be recorded in suppressed_metrics: {:?}",
            gate_clean.suppressed_metrics
        );

        // Dirty DSRI (> 1.46) blocks counterfactual ablation even when m_score_ex_hypergrowth <= -1.78.
        let mut dirty_dsri = clean_hyper.clone();
        if let MetricValue::Computed { ref mut value, .. } = dirty_dsri.beneish {
            value.components.dsri = Some(1.60);
        }
        let gate_dirty_dsri = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                valuation: Some(&val),
                forensics: Some(&dirty_dsri),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            gate_dirty_dsri.active
                && gate_dirty_dsri
                    .triggers
                    .contains(&ForensicTrigger::BeneishMManipulationWindow),
            "Elevated DSRI (1.60 > 1.46) must keep Beneish active: {gate_dirty_dsri:?}"
        );

        // Counterfactual ex-SGI above -1.78 or elevated AQI keeps Beneish active.
        let mut residual_aqi = clean_hyper;
        if let MetricValue::Computed { ref mut value, .. } = residual_aqi.beneish {
            value.components.aqi = Some(1.52);
            value.m_score_ex_hypergrowth = Some(-1.52);
        }
        let gate_residual = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                valuation: Some(&val),
                forensics: Some(&residual_aqi),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            gate_residual.active
                && gate_residual
                    .triggers
                    .contains(&ForensicTrigger::BeneishMManipulationWindow),
            "Residual m_score_ex_hypergrowth > -1.78 must keep Beneish active: {gate_residual:?}"
        );
    }

    #[test]
    fn test_nt_10q_ordering_and_cure_states() {
        let nt_events = vec![SecAcuteEventRecord {
            symbol: "TEST".into(),
            accession_no: "0001-26-000010".into(),
            event_kind: SecAcuteEventKind::LateFilingNt10q,
            form: "NT 10-Q".into(),
            item_code: None,
            filing_date: "2026-12-04".into(),
            acceptance_datetime: None,
            updated_at: 0,
            ..Default::default()
        }];
        let clean_for = clean_forensics(-0.02, 100.0, 80.0);

        // 1. Prior Q2 10-Q (2026-09-01 < 2026-12-04) never cures newer Q3 NT 10-Q.
        let older_periodic = vec![super::super::forensics::PeriodicFilingRef {
            form: "10-Q".into(),
            filing_date: "2026-09-01".into(),
        }];
        let gate_older = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                forensics: Some(&clean_for),
                acute_events: Some(&nt_events),
                periodic_filings: Some(&older_periodic),
                as_of: Some("2026-12-12"),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            gate_older
                .triggers
                .contains(&ForensicTrigger::AcuteAccountingOrDistressShock),
            "Earlier Q2 10-Q must NOT cure newer NT 10-Q: {gate_older:?}"
        );

        // 2. Timely clean Q3 10-Q (2026-12-09 within 5d Rule 12b-25 window) cures NT 10-Q.
        let timely_periodic = vec![super::super::forensics::PeriodicFilingRef {
            form: "10-Q".into(),
            filing_date: "2026-12-09".into(),
        }];
        let clean_diffs = vec![FilingDiffGateInput {
            form: "10-Q",
            item_code: "risk_factors",
            is_material: true,
            jaccard_churn: Some(0.12),
            risk_keywords: Some("impairment, ransomware, default"),
        }];
        let gate_cured = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                forensics: Some(&clean_for),
                acute_events: Some(&nt_events),
                periodic_filings: Some(&timely_periodic),
                filing_diffs: Some(&clean_diffs),
                as_of: Some("2026-12-12"),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            !gate_cured.active
                && !gate_cured
                    .triggers
                    .contains(&ForensicTrigger::AcuteAccountingOrDistressShock),
            "Timely clean 10-Q with only modal Tier-2 terms must cure NT 10-Q: {gate_cured:?}"
        );
        assert!(
            gate_cured
                .suppressed_metrics
                .iter()
                .any(|s| s.metric == "nt_late_filing_cured"),
            "Cured NT 10-Q must be recorded in suppressed_metrics: {:?}",
            gate_cured.suppressed_metrics
        );

        // 3. Subsequent 10-Q carrying unresolved ICFR/enforcement keywords (without restatement)
        // clears NT filing-delinquency shock while keeping SevereFilingDistressKeywords active.
        let dirty_diffs = vec![FilingDiffGateInput {
            form: "10-Q",
            item_code: "risk_factors",
            is_material: true,
            jaccard_churn: Some(0.25),
            risk_keywords: Some("Material weakness, impairment, ransomware, default, subpoena"),
        }];
        let gate_unresolved = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                forensics: Some(&clean_for),
                acute_events: Some(&nt_events),
                periodic_filings: Some(&timely_periodic),
                filing_diffs: Some(&dirty_diffs),
                as_of: Some("2026-12-12"),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            gate_unresolved.active
                && !gate_unresolved
                    .triggers
                    .contains(&ForensicTrigger::AcuteAccountingOrDistressShock)
                && gate_unresolved
                    .triggers
                    .contains(&ForensicTrigger::SevereFilingDistressKeywords),
            "Timely 10-Q with ICFR/subpoena (no restatement) must clear NT delinquency while keeping SevereFilingDistressKeywords active: {gate_unresolved:?}"
        );
        assert_eq!(
            gate_unresolved.severe_keywords,
            vec!["material weakness".to_string(), "subpoena".to_string()],
            "Tier-1 keywords only in severe_keywords"
        );
        assert_eq!(
            gate_unresolved.informational_keywords,
            vec![
                "default".to_string(),
                "impairment".to_string(),
                "ransomware".to_string()
            ],
            "Bare Tier-2 boilerplate relegated to informational_keywords"
        );
        let state_timely = classify_nt_filing_state(
            SecAcuteEventKind::LateFilingNt10q,
            "2026-12-04",
            &timely_periodic,
            false,
        );
        assert_eq!(
            state_timely,
            NtFilingState::CuredTimely {
                filed_form: "10-Q".into(),
                filed_date: "2026-12-09".into(),
                grace_days: 5,
                has_restatement: false,
            },
            "Filing on exact Rule 12b-25 deadline (filing_date == deadline) without restatement must cure timely"
        );
        assert_eq!(
            state_timely.annotation("NT 10-Q").as_deref(),
            Some("NT 10-Q cured 2026-12-09"),
            "Annotation must document cured timely filing"
        );
        let state_restated = classify_nt_filing_state(
            SecAcuteEventKind::LateFilingNt10q,
            "2026-12-04",
            &timely_periodic,
            true,
        );
        assert_eq!(
            state_restated,
            NtFilingState::CuredTimely {
                filed_form: "10-Q".into(),
                filed_date: "2026-12-09".into(),
                grace_days: 5,
                has_restatement: true,
            },
            "Filing on exact deadline with active restatement must cure delinquency while preserving has_restatement=true"
        );
        assert!(!state_restated.is_delinquent_active());
        assert!(state_restated.is_cured());
        assert!(state_restated.has_restatement());
        assert_eq!(
            state_restated.annotation("NT 10-Q").as_deref(),
            Some("NT 10-Q cured 2026-12-09 (restatement / non-reliance active)"),
            "Annotation must record timely cure alongside active restatement"
        );
    }

    #[test]
    fn contested_compounder_vs_value_trap_boundaries() {
        let mut val_cheap = empty_valuation();
        val_cheap.pe_ttm = Some(10.0);
        val_cheap.pe_ttm_5y_pctl = Some(10.0);
        val_cheap.ev_ebitda = Some(7.0);
        val_cheap.ev_ebitda_5y_pctl = Some(10.0);

        let wiki_neutral = wiki_sample(Some(50.0), Some(1.0));
        let chatter_neutral =
            chatter_sample(MetricStatus::Ok, Some(40), Some(15), Some(50.0), Some(1.0));
        let wiki_hi = wiki_sample(Some(92.0), Some(1.9));
        let chatter_hi = chatter_sample(MetricStatus::Ok, Some(5), Some(40), Some(90.0), Some(1.4));

        let mk_forensics = |roic_med: Option<f64>, adj_fcf: f64| {
            let mut f = clean_forensics(0.12, 100.0 + adj_fcf.abs(), adj_fcf);
            f.roic = match roic_med {
                Some(r) => MetricValue::computed(
                    RoicProfile {
                        annual: vec![
                            ("2022-12-31".into(), r),
                            ("2023-12-31".into(), r),
                            ("2024-12-31".into(), r),
                            ("2025-12-31".into(), r),
                        ],
                        roic_5y_median_pct: Some(r),
                        roiic_3y_pct: Some(r),
                        roiic_5y_pct: Some(r),
                        note: String::new(),
                        is_compounding_moat: r >= 15.0,
                    },
                    None,
                ),
                None => MetricValue::unavailable(&["operating_income"]),
            };
            f
        };

        // 1. Cheap + forensic gate active + ROIC == 15.0% + adj_fcf > 0 -> ContestedCompounder
        let f_boundary = mk_forensics(Some(15.0), 1.0);
        let inputs_neutral = EmpiricalFlagInputs {
            wiki: Some(&wiki_neutral),
            retail_chatter: Some(&chatter_neutral),
            valuation: Some(&val_cheap),
            forensics: Some(&f_boundary),
            as_of: Some("2026-12-12"),
            confidence_cap: Some(ConfidenceCap::Moderate),
            ..Default::default()
        };
        let res_neutral = classify_regime(&inputs_neutral, &RegimeThresholds::DEFAULT);
        let gate_neutral = evaluate_forensic_gate(&inputs_neutral, &RegimeThresholds::DEFAULT);
        assert_eq!(
            res_neutral.regime,
            Some(ContrarianRegime::ContestedCompounder),
            "ROIC=15.0% and adj_fcf>0 under cheap+forensic gate must emit ContestedCompounder"
        );
        assert!(
            gate_neutral.active
                && res_neutral
                    .forensic_triggers
                    .contains(&ForensicTrigger::SloanAccrualsHigh),
            "Forensic gate and triggers must remain untouched: {res_neutral:?}"
        );

        // 2. Elevated crowd (not low-confidence capped) -> CrowdedContestedCompounder;
        //    with Low confidence cap -> downgrades to ContestedCompounder.
        let res_crowded = classify_regime(
            &EmpiricalFlagInputs {
                wiki: Some(&wiki_hi),
                retail_chatter: Some(&chatter_hi),
                valuation: Some(&val_cheap),
                forensics: Some(&f_boundary),
                as_of: Some("2026-12-12"),
                confidence_cap: Some(ConfidenceCap::High),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert_eq!(
            res_crowded.regime,
            Some(ContrarianRegime::CrowdedContestedCompounder),
            "Confirmed crowd on ContestedCompounder must emit CrowdedContestedCompounder"
        );

        let res_low_cap = classify_regime(
            &EmpiricalFlagInputs {
                wiki: Some(&wiki_hi),
                retail_chatter: Some(&chatter_hi),
                valuation: Some(&val_cheap),
                forensics: Some(&f_boundary),
                as_of: Some("2026-12-12"),
                confidence_cap: Some(ConfidenceCap::Low),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert_eq!(
            res_low_cap.regime,
            Some(ContrarianRegime::ContestedCompounder),
            "Low confidence cap must prevent CrowdedContestedCompounder"
        );

        // 3. Failures that must fall back to ValueTrap:
        //    (a) ROIC 14.99 < 15.0, (b) missing ROIC, (c) adj_fcf == 0.0, (d) adj_fcf < 0.0
        for (label, roic, adj_fcf) in [
            ("roic_below_15", Some(14.99), 100.0),
            ("roic_missing", None, 100.0),
            ("adj_fcf_zero", Some(120.0), 0.0),
            ("adj_fcf_negative", Some(120.0), -1.0),
        ] {
            let f_case = mk_forensics(roic, adj_fcf);
            let res_case = classify_regime(
                &EmpiricalFlagInputs {
                    wiki: Some(&wiki_neutral),
                    retail_chatter: Some(&chatter_neutral),
                    valuation: Some(&val_cheap),
                    forensics: Some(&f_case),
                    as_of: Some("2026-12-12"),
                    confidence_cap: Some(ConfidenceCap::Moderate),
                    ..Default::default()
                },
                &RegimeThresholds::DEFAULT,
            );
            assert_eq!(
                res_case.regime,
                Some(ContrarianRegime::ValueTrap),
                "Case {label} must emit ValueTrap, not ContestedCompounder"
            );
        }
    }

    #[test]
    fn nt_lifecycle_decouples_from_icfr_and_cures_late() {
        let nt_events = vec![SecAcuteEventRecord {
            symbol: "TEST".into(),
            accession_no: "0001-26-000010".into(),
            event_kind: SecAcuteEventKind::LateFilingNt10q,
            form: "NT 10-Q".into(),
            item_code: None,
            filing_date: "2026-12-04".into(),
            acceptance_datetime: None,
            updated_at: 0,
            ..Default::default()
        }];
        let clean_for = clean_forensics(-0.02, 100.0, 80.0);

        // 1. DelinquentActive when no subsequent 10-Q has been filed.
        let unfiled_state =
            classify_nt_filing_state(SecAcuteEventKind::LateFilingNt10q, "2026-12-04", &[], false);
        assert_eq!(
            unfiled_state,
            NtFilingState::DelinquentActive {
                deadline: Some("2026-12-09".into()),
                has_restatement: false,
            },
            "Unfiled NT 10-Q must stay DelinquentActive with 5d deadline"
        );
        let unfiled_inputs = EmpiricalFlagInputs {
            forensics: Some(&clean_for),
            acute_events: Some(&nt_events),
            as_of: Some("2026-12-12"),
            ..Default::default()
        };
        let unfiled_regime = classify_regime(&unfiled_inputs, &RegimeThresholds::DEFAULT);
        let unfiled_flags =
            super::super::evaluate_empirical_flags_with_regime(&unfiled_inputs, &unfiled_regime);
        assert!(
            unfiled_regime
                .forensic_triggers
                .contains(&ForensicTrigger::AcuteAccountingOrDistressShock)
                && unfiled_flags.contains(&super::super::EmpiricalFlag::SecAcuteDistressShock),
            "Active delinquency must emit both AcuteAccountingOrDistressShock and sec_acute_distress_shock"
        );

        // 2. Timely 10-Q + ICFR material weakness / subpoena (no restatement):
        //    CuredTimely clears NT delinquency flags, while UnresolvedIcfrOrEnforcementShock persists.
        let timely_periodic = vec![super::super::forensics::PeriodicFilingRef {
            form: "10-Q".into(),
            filing_date: "2026-12-09".into(),
        }];
        let icfr_diffs = vec![FilingDiffGateInput {
            form: "10-Q",
            item_code: "risk_factors",
            is_material: true,
            jaccard_churn: Some(0.20),
            risk_keywords: Some("Material weakness, subpoena"),
        }];
        let icfr_inputs = EmpiricalFlagInputs {
            forensics: Some(&clean_for),
            acute_events: Some(&nt_events),
            periodic_filings: Some(&timely_periodic),
            filing_diffs: Some(&icfr_diffs),
            as_of: Some("2026-12-12"),
            ..Default::default()
        };
        let icfr_regime = classify_regime(&icfr_inputs, &RegimeThresholds::DEFAULT);
        let icfr_gate = evaluate_forensic_gate(&icfr_inputs, &RegimeThresholds::DEFAULT);
        let icfr_flags =
            super::super::evaluate_empirical_flags_with_regime(&icfr_inputs, &icfr_regime);
        assert!(
            !icfr_regime
                .forensic_triggers
                .contains(&ForensicTrigger::AcuteAccountingOrDistressShock)
                && !icfr_flags.contains(&super::super::EmpiricalFlag::SecAcuteDistressShock),
            "Cured NT 10-Q without restatement must clear sec_acute_distress_shock: {icfr_flags:?}"
        );
        assert!(
            icfr_gate.active
                && icfr_regime
                    .forensic_triggers
                    .contains(&ForensicTrigger::SevereFilingDistressKeywords)
                && icfr_flags
                    .contains(&super::super::EmpiricalFlag::UnresolvedIcfrOrEnforcementShock),
            "ICFR / subpoena must persist via UnresolvedIcfrOrEnforcementShock: {icfr_flags:?}"
        );

        // 3. CuredLate (10-Q filed 2026-12-15, past 5d deadline, no restatement) also clears NT shock.
        let late_periodic = vec![super::super::forensics::PeriodicFilingRef {
            form: "10-Q".into(),
            filing_date: "2026-12-15".into(),
        }];
        let late_state = classify_nt_filing_state(
            SecAcuteEventKind::LateFilingNt10q,
            "2026-12-04",
            &late_periodic,
            false,
        );
        assert_eq!(
            late_state,
            NtFilingState::CuredLate {
                filed_form: "10-Q".into(),
                filed_date: "2026-12-15".into(),
                grace_days: 5,
                has_restatement: false,
            },
            "Filing after Rule 12b-25 deadline without restatement must classify CuredLate"
        );
        let late_gate = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                forensics: Some(&clean_for),
                acute_events: Some(&nt_events),
                periodic_filings: Some(&late_periodic),
                as_of: Some("2026-12-20"),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            !late_gate.active
                && !late_gate
                    .triggers
                    .contains(&ForensicTrigger::AcuteAccountingOrDistressShock),
            "CuredLate without restatement must clear AcuteAccountingOrDistressShock: {late_gate:?}"
        );

        // 4. Active restatement (either 10-Q diff keyword or 8-K Item 4.02) blocks cure;
        //    DEF 14A clawback `restatement` does NOT block cure.
        let restate_diffs = vec![FilingDiffGateInput {
            form: "10-Q",
            item_code: "mda",
            is_material: true,
            jaccard_churn: Some(0.15),
            risk_keywords: Some("restatement"),
        }];
        let restate_gate = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                forensics: Some(&clean_for),
                acute_events: Some(&nt_events),
                periodic_filings: Some(&timely_periodic),
                filing_diffs: Some(&restate_diffs),
                as_of: Some("2026-12-12"),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            restate_gate
                .triggers
                .contains(&ForensicTrigger::AcuteAccountingOrDistressShock),
            "Restatement disclosure in 10-Q diff must keep AcuteAccountingOrDistressShock active: {restate_gate:?}"
        );
        assert!(
            !restate_gate
                .suppressed_metrics
                .iter()
                .any(|s| s.metric == "nt_late_filing_cured"),
            "Restatement disclosure must not emit nt_late_filing_cured suppression: {:?}",
            restate_gate.suppressed_metrics
        );

        let clawback_diffs = vec![FilingDiffGateInput {
            form: "DEF 14A",
            item_code: "clawback",
            is_material: true,
            jaccard_churn: Some(1.0),
            risk_keywords: Some("restatement"),
        }];
        let clawback_gate = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                forensics: Some(&clean_for),
                acute_events: Some(&nt_events),
                periodic_filings: Some(&timely_periodic),
                filing_diffs: Some(&clawback_diffs),
                as_of: Some("2026-12-12"),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            !clawback_gate.active
                && !clawback_gate
                    .triggers
                    .contains(&ForensicTrigger::AcuteAccountingOrDistressShock),
            "DEF 14A clawback boilerplate must never block NT cure: {clawback_gate:?}"
        );
    }

    #[test]
    fn item_203_materiality_removes_net_cash_fallback_and_uses_principal() {
        let mk_203 = |principal_usd: Option<f64>| {
            vec![SecAcuteEventRecord {
                symbol: "DEBT".into(),
                accession_no: "0001-26-000203".into(),
                event_kind: SecAcuteEventKind::Item203DirectFinancialObligation,
                form: "8-K".into(),
                item_code: Some("2.03".into()),
                filing_date: "2026-12-01".into(),
                acceptance_datetime: None,
                updated_at: 0,
                details: crate::db::repo::AcuteEventDetails {
                    obligation_principal_usd: principal_usd,
                    obligation_distress_indicator: principal_usd.is_none().then_some(true),
                    ..Default::default()
                },
                ..Default::default()
            }]
        };
        let clean_for = clean_forensics(-0.02, 100.0, 80.0);

        // 1. Missing XBRL debt/EV + deeply negative vendor net_cash_pct_mcap (-40%) + no principal:
        //    must FAIL CLOSED and log data-limitation SuppressedMetric instead of using vendor net_cash fallback.
        let mut vendor_only_val = empty_valuation();
        vendor_only_val.net_cash_pct_mcap = Some(-40.0);
        let gate_fail_closed = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                valuation: Some(&vendor_only_val),
                forensics: Some(&clean_for),
                acute_events: Some(&mk_203(None)),
                as_of: Some("2026-12-12"),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            !gate_fail_closed
                .triggers
                .contains(&ForensicTrigger::MaterialDebtShock),
            "Missing XBRL debt/EV and missing parsed principal must fail closed despite negative vendor net_cash_pct_mcap"
        );
        assert!(
            gate_fail_closed
                .suppressed_metrics
                .iter()
                .any(|s| s.metric == "material_sec_debt_shock"),
            "Fail-closed Item 2.03 must record SuppressedMetric data-limitation note: {:?}",
            gate_fail_closed.suppressed_metrics
        );

        // 2. Missing XBRL EV + positive vendor net_cash (+10%), but parsed principal $1.5B / $10B market cap (0.15 >= 0.10):
        //    must trigger MaterialDebtShock.
        let mut net_cash_with_mcap = empty_valuation();
        net_cash_with_mcap.net_cash_pct_mcap = Some(10.0);
        net_cash_with_mcap.market_cap_usd = Some(10_000_000_000.0);
        let gate_principal_mat = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                valuation: Some(&net_cash_with_mcap),
                forensics: Some(&clean_for),
                acute_events: Some(&mk_203(Some(1_500_000_000.0))),
                as_of: Some("2026-12-12"),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            gate_principal_mat
                .triggers
                .contains(&ForensicTrigger::MaterialDebtShock),
            "Parsed principal $1.5B on $10B market cap (15% >= 10%) must emit MaterialDebtShock"
        );

        // 3. Parsed principal $900M / $10B market cap (0.09 < 0.10) -> immaterial.
        let gate_principal_immat = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                valuation: Some(&net_cash_with_mcap),
                forensics: Some(&clean_for),
                acute_events: Some(&mk_203(Some(900_000_000.0))),
                as_of: Some("2026-12-12"),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            !gate_principal_immat
                .triggers
                .contains(&ForensicTrigger::MaterialDebtShock),
            "Parsed principal $900M on $10B market cap (9% < 10%) must be immaterial"
        );

        // 4. Fallback denominator to total_assets when market_cap is None ($1.0B / $10.0B = 0.10 >= 0.10).
        let gate_assets_denom = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                valuation: None,
                forensics: Some(&clean_for),
                acute_events: Some(&mk_203(Some(1_000_000_000.0))),
                total_assets_usd: Some(10_000_000_000.0),
                as_of: Some("2026-12-12"),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            gate_assets_denom
                .triggers
                .contains(&ForensicTrigger::MaterialDebtShock),
            "Parsed principal $1.0B on $10.0B total_assets (10% >= 10%) must emit MaterialDebtShock"
        );
    }

    #[test]
    fn item_203_multi_event_unparsed_distress_not_masked_and_cash_burn_boundaries() {
        // 1. A small routine parsed Item 2.03 event must NOT mask a separate unparsed distress Item 2.03 event.
        let mut high_debt_val = empty_valuation();
        high_debt_val.market_cap_usd = Some(6_500_000_000.0);
        high_debt_val.enterprise_value_usd = Some(10_000_000_000.0);
        high_debt_val.ev_components = Some(EvComponents {
            market_cap_usd: Some(6_500_000_000.0),
            total_debt_usd: Some(3_500_000_000.0),
            cash_st_inv_usd: Some(0.0),
            preferred_stock_usd: None,
            minority_interest_usd: None,
            operating_lease_liability_usd: None,
        });
        let events = vec![
            SecAcuteEventRecord {
                symbol: "MULTI".into(),
                accession_no: "0001-26-000001".into(),
                event_kind: SecAcuteEventKind::Item203DirectFinancialObligation,
                form: "8-K".into(),
                item_code: Some("2.03".into()),
                filing_date: "2026-12-01".into(),
                details: crate::db::repo::AcuteEventDetails {
                    obligation_principal_usd: Some(25_000_000.0), // immaterial (0.38%)
                    obligation_distress_indicator: Some(false),
                    ..Default::default()
                },
                updated_at: 0,
                ..Default::default()
            },
            SecAcuteEventRecord {
                symbol: "MULTI".into(),
                accession_no: "0001-26-000002".into(),
                event_kind: SecAcuteEventKind::Item203DirectFinancialObligation,
                form: "8-K".into(),
                item_code: Some("2.03".into()),
                filing_date: "2026-12-05".into(),
                details: crate::db::repo::AcuteEventDetails {
                    obligation_principal_usd: None,
                    obligation_distress_indicator: Some(true),
                    ..Default::default()
                },
                updated_at: 0,
                ..Default::default()
            },
        ];
        let clean_for = clean_forensics(-0.02, 100.0, 80.0);
        let multi_gate = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                valuation: Some(&high_debt_val),
                forensics: Some(&clean_for),
                acute_events: Some(&events),
                as_of: Some("2026-12-12"),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            multi_gate
                .triggers
                .contains(&ForensicTrigger::MaterialDebtShock),
            "unparsed distress Item 2.03 event must not be masked by a separate small parsed Item 2.03 event"
        );

        // 2. UnprofitableCashBurn boundary: (fcf=0, sbc=0) must not trigger; (fcf=-50, sbc_adj=-60) must trigger.
        let breakeven_for = clean_forensics(-0.02, 0.0, 0.0);
        let breakeven_gate = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                forensics: Some(&breakeven_for),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            !breakeven_gate
                .triggers
                .contains(&ForensicTrigger::UnprofitableCashBurn),
            "exact zero-FCF zero-SBC breakeven must not trigger UnprofitableCashBurn"
        );

        let neg_for = clean_forensics(-0.02, -50.0, -60.0);
        let neg_gate = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                forensics: Some(&neg_for),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            neg_gate
                .triggers
                .contains(&ForensicTrigger::UnprofitableCashBurn),
            "negative FCF must trigger UnprofitableCashBurn"
        );
    }

    #[test]
    fn finra_short_top_decile_is_neutral_and_non_bearish_while_corroborating_wiki_spikes() {
        use crate::db::repo::DailyMetricRow;
        use crate::stats::attention::{apply_wiki_spike_filter, detect_financial_co_movement};
        use crate::stats::classifications::{PercentileBand, SignalTone};
        use crate::stats::eps_revisions::EpsRevisionStats;
        use crate::stats::flags::{describe_flag, evaluate_empirical_flags};
        use crate::stats::news_velocity::compute_news_velocity_stats;
        use crate::stats::positioning::FinraShortStats;

        assert_eq!(
            describe_flag("finra_short_top_decile").tone,
            SignalTone::Plain
        );
        assert_eq!(
            describe_flag("finra_short_bottom_decile").tone,
            SignalTone::Plain
        );

        let finra = FinraShortStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-12-10".into()),
            avg_10d_short_pct: Some(52.0),
            median_90d_short_pct: Some(41.0),
            latest_short_pct: Some(54.0),
            latest_vs_10d_avg_pp: Some(2.0),
            latest_short_vol_shares: Some(5_400_000.0),
            latest_total_vol_shares: Some(10_000_000.0),
            percentile_90d: Some(95.0),
            sample_days: 90,
            percentile_band: Some(PercentileBand::TopDecile),
        };
        let clean_for = clean_forensics(-0.02, 500.0, 450.0);
        let wiki_neutral = wiki_sample(Some(50.0), Some(1.0));
        let chatter_neutral =
            chatter_sample(MetricStatus::Ok, Some(40), Some(15), Some(50.0), Some(1.0));

        // 1. Neutral valuation + finra_short_top_decile alone: no bearish regime/disconfirmation.
        let mut val_neutral = empty_valuation();
        val_neutral.pb = Some(2.0);
        val_neutral.pb_5y_pctl = Some(50.0);
        val_neutral.ev_ebitda = Some(12.0);
        val_neutral.ev_ebitda_5y_pctl = Some(50.0);
        val_neutral.fcf_yield_pct = Some(4.0);
        let neutral_inputs = EmpiricalFlagInputs {
            wiki: Some(&wiki_neutral),
            retail_chatter: Some(&chatter_neutral),
            finra: Some(&finra),
            valuation: Some(&val_neutral),
            forensics: Some(&clean_for),
            as_of: Some("2026-12-12"),
            ..Default::default()
        };
        let neutral_res = classify_regime(&neutral_inputs, &RegimeThresholds::DEFAULT);
        assert_eq!(neutral_res.regime, None);
        assert!(neutral_res.forensic_triggers.is_empty());
        let neutral_flags = evaluate_empirical_flags(&neutral_inputs);
        assert!(neutral_flags.contains(&"finra_short_top_decile".to_string()));

        // 2. Cheap valuation + clean forensics + finra_short_top_decile alone -> ContrarianNeglect (not ValueTrap).
        let mut val_cheap = empty_valuation();
        val_cheap.pe_ttm = Some(10.0);
        val_cheap.pe_ttm_5y_pctl = Some(10.0);
        val_cheap.ev_ebitda = Some(7.0);
        val_cheap.ev_ebitda_5y_pctl = Some(10.0);
        let cheap_inputs = EmpiricalFlagInputs {
            wiki: Some(&wiki_neutral),
            retail_chatter: Some(&chatter_neutral),
            finra: Some(&finra),
            valuation: Some(&val_cheap),
            forensics: Some(&clean_for),
            as_of: Some("2026-12-12"),
            confidence_cap: Some(ConfidenceCap::High),
            ..Default::default()
        };
        let cheap_res = classify_regime(&cheap_inputs, &RegimeThresholds::DEFAULT);
        assert_eq!(cheap_res.regime, Some(ContrarianRegime::ContrarianNeglect));

        // 3. With negative EPS revisions also active, disconfirmation still fires.
        let neg_eps = EpsRevisionStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-12-10".into()),
            target_period: Some("2027Q1".into()),
            eps_current_usd: Some(1.80),
            rev_30d_pct: Some(-10.0),
            rev_90d_pct: Some(-12.0),
            confidence_flag: Some("high".into()),
            snapshot_days: 35,
        };
        let disconfirmed = classify_regime(
            &EmpiricalFlagInputs {
                eps_revisions: Some(&neg_eps),
                ..cheap_inputs
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            disconfirmed
                .forensic_triggers
                .contains(&ForensicTrigger::NegativeEpsRevisions)
        );
        assert_ne!(
            disconfirmed.regime,
            Some(ContrarianRegime::ContrarianNeglect)
        );

        // 4. FINRA total-volume surge still corroborates Wikipedia attention spikes.
        let mut daily = Vec::new();
        for i in 0..25 {
            let d = NaiveDate::from_ymd_opt(2026, 11, 16).unwrap() + chrono::Duration::days(i);
            daily.push(DailyMetricRow {
                symbol: "TEST".into(),
                trade_date: d.format("%Y-%m-%d").to_string(),
                wiki_views: Some(1_000),
                finra_short_vol: Some(if i == 24 { 1_200_000.0 } else { 400_000.0 }),
                finra_total_vol: Some(if i == 24 { 2_000_000.0 } else { 1_000_000.0 }),
                finra_short_ratio: Some(if i == 24 { 0.60 } else { 0.40 }),
                updated_at: 1,
            });
        }
        let mut spiking_wiki = wiki_sample(Some(95.0), Some(2.5));
        spiking_wiki.as_of = Some("2026-12-10".into());
        let empty_news = compute_news_velocity_stats(&[], "finnhub", "TEST", "Test", &[], 0, None);
        let has_co_movement = detect_financial_co_movement(
            &daily,
            None,
            &empty_news,
            &[],
            None,
            spiking_wiki.as_of.as_deref(),
        );
        assert!(
            has_co_movement,
            "FINRA volume surge >= 1.5x median must corroborate wiki spike"
        );
        apply_wiki_spike_filter(&mut spiking_wiki, None, has_co_movement);
        assert_eq!(
            spiking_wiki.spike_context,
            Some(WikiSpikeContext::ConfirmedFinancial)
        );
    }

    #[test]
    fn cyclical_peak_roic_filter_blocks_rolling_over_cyclicals_from_contested_compounder() {
        let mut val_cheap = empty_valuation();
        val_cheap.pe_ttm = Some(10.0);
        val_cheap.pe_ttm_5y_pctl = Some(10.0);
        val_cheap.ev_ebitda = Some(7.0);
        val_cheap.ev_ebitda_5y_pctl = Some(10.0);

        let wiki_neutral = wiki_sample(Some(50.0), Some(1.0));
        let chatter_neutral =
            chatter_sample(MetricStatus::Ok, Some(40), Some(15), Some(50.0), Some(1.0));

        let mk_series_forensics = |series: &[f64]| {
            let mut f = clean_forensics(0.12, 200.0, 100.0);
            let annual: Vec<(String, f64)> = series
                .iter()
                .enumerate()
                .map(|(idx, &v)| (format!("{}-12-31", 2021 + idx), v))
                .collect();
            let mut sorted = series.to_vec();
            sorted.sort_by(f64::total_cmp);
            let med = if sorted.is_empty() {
                None
            } else if sorted.len() % 2 == 1 {
                Some(sorted[sorted.len() / 2])
            } else {
                Some((sorted[sorted.len() / 2 - 1] + sorted[sorted.len() / 2]) / 2.0)
            };
            f.roic = MetricValue::computed(
                RoicProfile {
                    annual,
                    roic_5y_median_pct: med,
                    roiic_3y_pct: Some(15.0),
                    roiic_5y_pct: Some(15.0),
                    note: String::new(),
                    is_compounding_moat: med.is_some_and(|m| m >= 15.0),
                },
                None,
            );
            f
        };

        // 1. Peak-earnings cyclical rolling over: [9%, 14%, 22%, 35%, 21%] -> fails latest >= 0.70 * 35% (24.5%)
        let cyclical = mk_series_forensics(&[9.0, 14.0, 22.0, 35.0, 21.0]);
        assert!(!is_cash_generative_compounder(Some(&cyclical)));
        let cyclical_res = classify_regime(
            &EmpiricalFlagInputs {
                wiki: Some(&wiki_neutral),
                retail_chatter: Some(&chatter_neutral),
                valuation: Some(&val_cheap),
                forensics: Some(&cyclical),
                as_of: Some("2026-12-12"),
                confidence_cap: Some(ConfidenceCap::Moderate),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert_eq!(cyclical_res.regime, Some(ContrarianRegime::ValueTrap));

        // 2. Durable compounder: [15%, 19%, 25%, 33%, 41%] -> passes
        let compounder = mk_series_forensics(&[15.0, 19.0, 25.0, 33.0, 41.0]);
        assert!(is_cash_generative_compounder(Some(&compounder)));
        let compounder_res = classify_regime(
            &EmpiricalFlagInputs {
                wiki: Some(&wiki_neutral),
                retail_chatter: Some(&chatter_neutral),
                valuation: Some(&val_cheap),
                forensics: Some(&compounder),
                as_of: Some("2026-12-12"),
                confidence_cap: Some(ConfidenceCap::Moderate),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert_eq!(
            compounder_res.regime,
            Some(ContrarianRegime::ContestedCompounder)
        );

        // 3. Too few annual points (< 4) or trough ROIC < 8% must fail.
        let short_hist = mk_series_forensics(&[20.0, 22.0, 25.0]);
        assert!(!is_cash_generative_compounder(Some(&short_hist)));
        let trough_low = mk_series_forensics(&[7.5, 20.0, 22.0, 24.0, 25.0]);
        assert!(!is_cash_generative_compounder(Some(&trough_low)));
    }

    #[test]
    fn def14a_clawback_boilerplate_and_form_prefix_nt_cure() {
        // Legacy DEF 14A clawback "restatement" must not trigger SevereFilingDistressKeywords
        // OR FilingRiskChurn even when a quantitative trigger is present.
        let quant_for = clean_forensics(0.18, 100.0, 80.0); // triggers SloanAccrualsHigh
        let clawback_diff = vec![FilingDiffGateInput {
            form: "DEF 14A",
            item_code: "clawback",
            is_material: true,
            jaccard_churn: Some(0.80),
            risk_keywords: Some("restatement"),
        }];
        let gate = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                forensics: Some(&quant_for),
                filing_diffs: Some(&clawback_diff),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            !gate
                .triggers
                .contains(&ForensicTrigger::SevereFilingDistressKeywords),
            "DEF 14A clawback boilerplate must not trigger SevereFilingDistressKeywords: {gate:?}"
        );
        assert!(
            !gate.triggers.contains(&ForensicTrigger::FilingRiskChurn),
            "DEF 14A clawback boilerplate must not trigger FilingRiskChurn: {gate:?}"
        );

        // NT 10-Q cure matching must accept "Form 10-Q" prefix while rejecting "Form 10-Q/A".
        let amended_only = vec![super::super::forensics::PeriodicFilingRef {
            form: "Form 10-Q/A".into(),
            filing_date: "2026-12-08".into(),
        }];
        assert!(
            classify_nt_filing_state(
                SecAcuteEventKind::LateFilingNt10q,
                "2026-12-04",
                &amended_only,
                false,
            )
            .is_delinquent_active(),
            "Form 10-Q/A amendment must not cure missing initial 10-Q"
        );

        let form_prefixed = vec![super::super::forensics::PeriodicFilingRef {
            form: "Form 10-Q".into(),
            filing_date: "2026-12-08".into(),
        }];
        assert_eq!(
            classify_nt_filing_state(
                SecAcuteEventKind::LateFilingNt10q,
                "2026-12-04",
                &form_prefixed,
                false,
            ),
            NtFilingState::CuredTimely {
                filed_form: "10-Q".into(),
                filed_date: "2026-12-08".into(),
                grace_days: 5,
                has_restatement: false,
            },
            "Form-prefixed timely 10-Q must cure NT 10-Q"
        );
    }

    #[test]
    fn nt_10q_cured_on_deadline_with_restatement_keeps_independent_shock() {
        let nt_events = vec![crate::db::repo::SecAcuteEventRecord {
            symbol: "TEST".into(),
            accession_no: "0001234567-26-000101".into(),
            form: "NT 10-Q".into(),
            item_code: None,
            event_kind: SecAcuteEventKind::LateFilingNt10q,
            filing_date: "2026-12-04".into(),
            acceptance_datetime: None,
            updated_at: 0,
            ..Default::default()
        }];
        let timely_periodic = vec![super::super::forensics::PeriodicFilingRef {
            form: "10-Q".into(),
            filing_date: "2026-12-09".into(),
        }];
        let as_of = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
        let summaries = super::super::forensics::summarize_acute_sec_events_90d(
            &nt_events,
            as_of,
            Some("0001234567"),
            &timely_periodic,
            true,
        );
        assert_eq!(summaries.len(), 1);
        assert_eq!(
            summaries[0].nt_filing_state,
            NtFilingState::CuredTimely {
                filed_form: "10-Q".into(),
                filed_date: "2026-12-09".into(),
                grace_days: 5,
                has_restatement: true,
            }
        );
        assert!(!summaries[0].nt_filing_state.is_delinquent_active());
        assert!(summaries[0].nt_filing_state.is_cured());
        assert!(summaries[0].nt_filing_state.has_restatement());
        assert!(
            summaries[0].is_distress_shock,
            "is_distress_shock must stay true while has_restatement=true even after timely cure"
        );
        let serialized = serde_json::to_value(&summaries[0].nt_filing_state).unwrap();
        assert_eq!(serialized["state"], "cured_timely");
        assert_eq!(serialized["has_restatement"], true);

        let clean_for = clean_forensics(-0.02, 100.0, 80.0);
        let restate_diffs = vec![FilingDiffGateInput {
            form: "10-Q",
            item_code: "mda",
            is_material: true,
            jaccard_churn: Some(0.15),
            risk_keywords: Some("restatement"),
        }];
        let gate = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                forensics: Some(&clean_for),
                acute_events: Some(&nt_events),
                periodic_filings: Some(&timely_periodic),
                filing_diffs: Some(&restate_diffs),
                as_of: Some("2026-12-12"),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            gate.triggers
                .contains(&ForensicTrigger::AcuteAccountingOrDistressShock),
            "Active restatement must keep AcuteAccountingOrDistressShock active after timely 10-Q cure"
        );
        assert!(
            !gate
                .suppressed_metrics
                .iter()
                .any(|s| s.metric == "nt_late_filing_cured"),
            "Restatement-active NT cure must not emit nt_late_filing_cured suppression"
        );
    }

    #[test]
    fn stage2_beneish_grey_zone_counterfactual_never_falls_back_to_raw_manipulation_window() {
        let mut val = empty_valuation();
        val.fcf_yield_pct = Some(4.5);

        let mut nvda_grey = clean_forensics(-0.02, 145.0e9, 141.047e9);
        nvda_grey.beneish = MetricValue::computed(
            BeneishProfile {
                components: BeneishComponents {
                    dsri: Some(1.19),
                    gmi: Some(0.96),
                    aqi: Some(1.00),
                    sgi: Some(1.6547),
                    depi: Some(1.00),
                    sgai: Some(0.90),
                    lvgi: Some(0.95),
                    tata: Some(0.02),
                },
                m_score: Some(-1.1589),
                m_score_ex_hypergrowth: Some(-1.5199),
                missing_components: Vec::new(),
                restated_inputs: false,
                zone: BeneishZone::ManipulationWindow,
                null_reason: None,
            },
            None,
        );

        let outcome = evaluate_beneish_counterfactual(
            &nvda_grey,
            Some(&val),
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            matches!(
                outcome,
                BeneishCounterfactualOutcome::DowngradedToGreyZone { m_ex, .. }
                    if (m_ex - (-1.5199)).abs() < 1e-3
            ),
            "grey-zone counterfactual (-1.5199) must return DowngradedToGreyZone, got {outcome:?}"
        );

        let inputs = EmpiricalFlagInputs {
            valuation: Some(&val),
            forensics: Some(&nvda_grey),
            ..Default::default()
        };
        let gate = evaluate_forensic_gate(&inputs, &RegimeThresholds::DEFAULT);
        let flags = super::super::evaluate_empirical_flags(&inputs);
        assert!(
            !gate.active
                && !gate
                    .triggers
                    .contains(&ForensicTrigger::BeneishMManipulationWindow)
                && gate.triggers.contains(&ForensicTrigger::BeneishMGreyZone),
            "grey-zone counterfactual must emit soft BeneishMGreyZone (not hard gate): {gate:?}"
        );
        assert!(
            gate.suppressed_metrics
                .iter()
                .any(|s| s.metric == "forensics.beneish_manipulation_window"),
            "downgrade from raw manipulation window must be recorded in suppressed_metrics: {:?}",
            gate.suppressed_metrics
        );
        assert!(
            flags.contains(&"beneish_m_grey_zone".to_string())
                && !flags.contains(&"beneish_m_manipulation_window".to_string()),
            "empirical flags must mirror grey-zone downgrade: {flags:?}"
        );

        // High cash-backed TATA (0.14 with OCF/NI >= 0.70) ablates excess TATA and suppresses completely.
        let mut with_tata = nvda_grey.clone();
        if let MetricValue::Computed { ref mut value, .. } = with_tata.beneish {
            value.components.tata = Some(0.14);
        }
        let gate_tata = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                valuation: Some(&val),
                forensics: Some(&with_tata),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            !gate_tata.active && gate_tata.triggers.is_empty(),
            "cash-backed hypergrowth TATA ablation must clear Beneish triggers: {gate_tata:?}"
        );

        // Weak cash conversion (OCF/NI = 0.50 < 0.70) blocks counterfactual relief -> hard gate fires.
        let mut mirage_weak_ocf = with_tata;
        if let MetricValue::Computed { ref mut value, .. } = mirage_weak_ocf.sloan_accruals {
            value.net_income_usd = 1_000.0;
            value.ocf_usd = 500.0;
            value.ratio = 0.04;
        }
        let gate_mirage = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                valuation: Some(&val),
                forensics: Some(&mirage_weak_ocf),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            gate_mirage.active
                && gate_mirage
                    .triggers
                    .contains(&ForensicTrigger::BeneishMManipulationWindow),
            "weak OCF/NI (0.50 < 0.70) must block counterfactual relief and trigger hard gate: {gate_mirage:?}"
        );
    }

    #[test]
    fn stage2_sloan_and_wc_hypergrowth_gating_boundaries() {
        let mut val = empty_valuation();
        val.fcf_yield_pct = Some(4.5);

        let mut compounder = clean_forensics(0.2527, 145.0e9, 141.047e9);
        compounder.sloan_accruals = MetricValue::computed(
            SloanProfile {
                ratio: 0.2527,
                net_income_usd: 100.0e9,
                ocf_usd: 78.0e9, // OCF/NI = 0.78 >= 0.70
                avg_total_assets_usd: 87.06e9,
                ratio_pct: 25.27,
                band: AccrualBand::High,
                period_label: Some("TTM".into()),
            },
            None,
        );
        compounder.roic = MetricValue::computed(
            RoicProfile {
                annual: vec![
                    ("2022-12-31".into(), 95.0),
                    ("2023-12-31".into(), 115.0),
                    ("2024-12-31".into(), 120.35),
                    ("2025-12-31".into(), 132.0),
                ],
                roic_5y_median_pct: Some(120.35),
                roiic_3y_pct: Some(150.0),
                roiic_5y_pct: Some(140.0),
                note: String::new(),
                is_compounding_moat: true,
            },
            None,
        );
        compounder.beneish = MetricValue::computed(
            BeneishProfile {
                components: BeneishComponents {
                    dsri: Some(1.19),
                    gmi: Some(0.96), // expanding gross margin
                    aqi: Some(1.00),
                    sgi: Some(2.03), // +103% YoY
                    depi: Some(1.00),
                    sgai: Some(0.85),
                    lvgi: Some(0.90),
                    tata: Some(0.14),
                },
                m_score: Some(-1.1589),
                m_score_ex_hypergrowth: Some(-2.40),
                missing_components: Vec::new(),
                restated_inputs: false,
                zone: BeneishZone::ManipulationWindow,
                null_reason: None,
            },
            None,
        );
        compounder.working_capital_divergence = MetricValue::computed(
            WorkingCapitalDivergenceProfile {
                ar_stretch_pct: 19.42,
                inventory_stretch_vs_revenue_pct: Some(18.0),
                inventory_stretch_vs_cogs_pct: Some(20.0),
                delta_dso_days: Some(10.38),
                delta_dio_days: Some(7.5),
                is_divergent: true,
                period_basis: Some("Q3'26 YoY".into()),
            },
            None,
        );

        let inputs = EmpiricalFlagInputs {
            valuation: Some(&val),
            forensics: Some(&compounder),
            ..Default::default()
        };
        let gate = evaluate_forensic_gate(&inputs, &RegimeThresholds::DEFAULT);
        let flags = super::super::evaluate_empirical_flags(&inputs);
        assert!(
            !gate.active && gate.triggers.is_empty(),
            "asset-light cash-backed hypergrowth compounder must clear Sloan, Beneish, and WC hard gates: {gate:?}"
        );
        assert!(
            gate.suppressed_metrics
                .iter()
                .any(|s| s.metric == "forensics.sloan_accruals")
                && gate
                    .suppressed_metrics
                    .iter()
                    .any(|s| s.metric == "forensics.working_capital_divergence.ar")
                && gate
                    .suppressed_metrics
                    .iter()
                    .any(|s| s.metric == "forensics.working_capital_divergence.inventory"),
            "all suppressed metrics must be explicitly audited: {:?}",
            gate.suppressed_metrics
        );
        assert!(
            !flags.contains(&"sloan_accruals_high".to_string())
                && !flags.contains(&"ar_outpacing_revenue".to_string())
                && !flags.contains(&"inventory_outpacing_revenue".to_string()),
            "empirical flags must mirror Sloan and WC suppression: {flags:?}"
        );

        // Negative control 1: OCF/NI = 0.69 (< 0.70) trips SloanAccrualsHigh and ArOutpacingRevenue.
        let mut low_conv = compounder.clone();
        if let MetricValue::Computed { ref mut value, .. } = low_conv.sloan_accruals {
            value.ocf_usd = 69.0e9;
        }
        let g_low_conv = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                valuation: Some(&val),
                forensics: Some(&low_conv),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            g_low_conv.active
                && g_low_conv
                    .triggers
                    .contains(&ForensicTrigger::SloanAccrualsHigh)
                && g_low_conv
                    .triggers
                    .contains(&ForensicTrigger::ArOutpacingRevenue),
            "OCF/NI = 0.69 must fire SloanAccrualsHigh and ArOutpacingRevenue: {g_low_conv:?}"
        );

        // Negative control 2: Margin compression (GMI = 1.05 > 1.00) fires WC triggers (channel-stuffing/demand-cliff).
        let mut margin_drop = compounder.clone();
        if let MetricValue::Computed { ref mut value, .. } = margin_drop.beneish {
            value.components.gmi = Some(1.05);
        }
        let g_margin = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                valuation: Some(&val),
                forensics: Some(&margin_drop),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            g_margin.active
                && g_margin
                    .triggers
                    .contains(&ForensicTrigger::ArOutpacingRevenue)
                && g_margin
                    .triggers
                    .contains(&ForensicTrigger::InventoryOutpacingRevenue),
            "gross margin deterioration (GMI = 1.05) must keep AR/Inventory hard gates active: {g_margin:?}"
        );

        // Negative control 3: Non-asset-light ROIC (29.9% < 30%) keeps SloanAccrualsHigh active.
        let mut low_roic = compounder.clone();
        if let MetricValue::Computed { ref mut value, .. } = low_roic.roic {
            value.roic_5y_median_pct = Some(29.9);
        }
        let g_roic = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                valuation: Some(&val),
                forensics: Some(&low_roic),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            g_roic.active
                && g_roic
                    .triggers
                    .contains(&ForensicTrigger::SloanAccrualsHigh),
            "ROIC < 30% must keep SloanAccrualsHigh active: {g_roic:?}"
        );

        // Negative control 4: Extreme AR stretch (47.0% > 46.0%) keeps ArOutpacingRevenue active.
        let mut extreme_ar = compounder;
        if let MetricValue::Computed { ref mut value, .. } = extreme_ar.working_capital_divergence {
            value.ar_stretch_pct = 47.0;
        }
        let g_extreme_ar = evaluate_forensic_gate(
            &EmpiricalFlagInputs {
                valuation: Some(&val),
                forensics: Some(&extreme_ar),
                ..Default::default()
            },
            &RegimeThresholds::DEFAULT,
        );
        assert!(
            g_extreme_ar.active
                && g_extreme_ar
                    .triggers
                    .contains(&ForensicTrigger::ArOutpacingRevenue),
            "AR stretch > 46% must never be suppressed: {g_extreme_ar:?}"
        );
    }
}
