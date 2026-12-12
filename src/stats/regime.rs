//! Orthogonal contrarian regime and forensic-gate state machine.
//!
//! Decomposes classification into four pure, independently testable axes:
//! 1. [`ValuationState`] (multi-metric with partial-data fallback; no drawdown/consensus override)
//! 2. [`CrowdState`] (strictly baseline-relative 90-day telemetry; raw rank never triggers crowding)
//! 3. [`ForensicGateAssessment`] (valuation-agnostic accounting, SBC/FCF, dilution, debt, and filing gate)
//! 4. [`ConfidenceCap`] (monotonic ceiling when telemetry is missing or degraded)

use chrono::NaiveDate;

use crate::db::repo::SecAcuteEventKind;

use super::classifications::{
    ConfidenceCap, ContrarianConvictionTier, ContrarianRegime, ContrarianRegimeAssessment,
    CrowdState, ForensicTrigger, ValuationState,
};
use super::flags::{
    CROWD_TELEMETRY_MAX_AGE_DAYS, EmpiricalFlagInputs, eps_revision_direction, is_date_within_age,
    is_exercise_financed_selling, is_high_sbc_burn, is_optional_date_fresh, is_piotroski_weak,
    is_wiki_spiking, is_wiki_suppressed, selling_window_stale,
};
use super::forensics::ForensicsStats;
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
        wc_divergence_min_pp: 15.0,
        wc_divergence_min_days: 5.0,
        high_risk_churn_min: 0.35,
        debt_obligation_acute_window_days: 45,
        material_debt_to_ev_min: 0.15,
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
    let pe_outlier_gt_200 = v.pe_suppression_reason == Some(PeSuppressionReason::OutlierGt200);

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
        || (pe_outlier_gt_200 && !pb.is_some_and(|x| x <= 1.0))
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
    let retail_pctl = retail_fresh_ok.and_then(|c| {
        finite(c.percentile_90d).or_else(|| {
            (c.sample_days >= super::RETAIL_CHATTER_MIN_SAMPLE_DAYS && c.mentions_24h == Some(0))
                .then_some(0.0)
        })
    });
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
/// Tier 1 includes concrete accounting, ICFR, distress, and enforcement disclosures.
/// Tier 2 context-dependent risk nouns (`impairment`, `ransomware`, `default`,
/// `cybersecurity incident`, `data breach`) qualify only via their explicit realized tags emitted
/// by [`super::filing_diff::classify_paragraph_risk_keywords`] (`event of default`,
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
            | "subpoena"
            | "wells notice"
            | "sec investigation"
            | "doj investigation"
            | "covenant violation"
            | "covenant default"
            | "covenant waiver"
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

/// SEC Rule 12b-25 subsequent-filing cure status for an `NT 10-Q` or `NT 10-K` late-filing notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NtCureOutcome {
    FiledTimelyClean {
        filed_form: String,
        filed_date: String,
        grace_days: i64,
    },
    FiledWithUnresolvedDistress {
        filed_form: String,
        filed_date: String,
        timely: bool,
    },
    FiledLatePastWindow {
        filed_form: String,
        filed_date: String,
        grace_days: i64,
    },
    Unfiled,
    NotNtEvent,
}

impl NtCureOutcome {
    /// Returns `true` when this NT event should keep `AcuteAccountingOrDistressShock` active.
    #[must_use]
    pub fn keeps_distress_shock(&self) -> bool {
        matches!(
            self,
            Self::FiledWithUnresolvedDistress { .. }
                | Self::FiledLatePastWindow { .. }
                | Self::Unfiled
        )
    }

    /// Optional human-readable annotation describing the subsequent periodic filing status.
    #[must_use]
    pub fn annotation(&self) -> Option<String> {
        match self {
            Self::FiledTimelyClean {
                filed_form,
                filed_date,
                ..
            } => Some(format!(
                "{filed_form} filed {filed_date}, clean (Rule 12b-25 cured)"
            )),
            Self::FiledWithUnresolvedDistress {
                filed_form,
                filed_date,
                ..
            } => Some(format!(
                "{filed_form} filed {filed_date}, unresolved distress disclosure"
            )),
            Self::FiledLatePastWindow {
                filed_form,
                filed_date,
                grace_days,
            } => Some(format!(
                "{filed_form} filed {filed_date}, past {grace_days}d Rule 12b-25 window"
            )),
            Self::Unfiled | Self::NotNtEvent => None,
        }
    }
}

/// Evaluates whether an SEC `NT 10-Q` / `NT 10-K` filing was cured by a matching subsequent
/// periodic filing (`10-Q` / `10-K`) with `filing_date >= nt_filing_date` within Rule 12b-25
/// grace days (5d for `10-Q`, 15d for `10-K`, rolled past weekends/US federal holidays).
#[must_use]
pub fn classify_nt_filing_cure(
    event_kind: SecAcuteEventKind,
    nt_filing_date: &str,
    periodic_filings: &[super::forensics::PeriodicFilingRef],
    has_unresolved_distress: bool,
) -> NtCureOutcome {
    use chrono::{Datelike as _, Duration, Weekday};

    let (target_base, grace_days) = match event_kind {
        SecAcuteEventKind::LateFilingNt10q => ("10-Q", 5_i64),
        SecAcuteEventKind::LateFilingNt10k => ("10-K", 15_i64),
        _ => return NtCureOutcome::NotNtEvent,
    };
    let Ok(nt_date) = NaiveDate::parse_from_str(nt_filing_date.trim(), "%Y-%m-%d") else {
        return NtCureOutcome::Unfiled;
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

    let earliest_subsequent = periodic_filings
        .iter()
        .filter_map(|p| {
            let norm = p.form.trim().to_ascii_uppercase();
            let matches_family = norm == target_base;
            if !matches_family {
                return None;
            }
            let filed = NaiveDate::parse_from_str(p.filing_date.trim(), "%Y-%m-%d").ok()?;
            (filed >= nt_date).then_some((filed, norm, p.form.trim(), p.filing_date.trim()))
        })
        .min_by_key(|(filed, norm, _, _)| (*filed, norm.ends_with("/A")));

    let Some((filed_date_parsed, _, filed_form_raw, filed_date_str)) = earliest_subsequent else {
        return NtCureOutcome::Unfiled;
    };
    let filed_form = if filed_form_raw.is_empty() {
        target_base.to_string()
    } else {
        filed_form_raw.to_string()
    };
    let timely = filed_date_parsed <= deadline;
    if has_unresolved_distress {
        NtCureOutcome::FiledWithUnresolvedDistress {
            filed_form,
            filed_date: filed_date_str.to_string(),
            timely,
        }
    } else if timely {
        NtCureOutcome::FiledTimelyClean {
            filed_form,
            filed_date: filed_date_str.to_string(),
            grace_days,
        }
    } else {
        NtCureOutcome::FiledLatePastWindow {
            filed_form,
            filed_date: filed_date_str.to_string(),
            grace_days,
        }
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
    let ben = forensics.beneish.as_value()?;
    let m = finite(ben.m_score)?;
    if m <= t.beneish_grey_gt {
        return None;
    }
    let sgi = finite(ben.components.sgi)?;
    if sgi < 1.50 {
        return None;
    }
    let sbc_fcf = forensics.sbc_fcf.as_value()?;
    if !sbc_fcf.sbc_adjusted_fcf_ttm_usd.is_finite() || sbc_fcf.sbc_adjusted_fcf_ttm_usd <= 0.0 {
        return None;
    }
    let fcf_yield = valuation.and_then(|v| finite(v.fcf_yield_pct))?;
    if fcf_yield < 3.0 {
        return None;
    }
    let c = &ben.components;
    if finite(c.dsri).is_some_and(|x| x > 1.46)
        || finite(c.gmi).is_some_and(|x| x > 1.19)
        || finite(c.aqi).is_some_and(|x| x > 1.25)
        || finite(c.depi).is_some_and(|x| x > 1.07)
    {
        return None;
    }
    let m_ex = super::round4(m - 0.892 * (sgi - 1.25).max(0.0));
    if m_ex > t.beneish_grey_gt {
        return None;
    }
    Some((
        m_ex,
        format!(
            "Beneish M-score ({m:.2}) suppressed: hypergrowth SGI ({sgi:.2}x) counterfactual m_score_ex_hypergrowth={m_ex:.2} <= {cut:.2} with positive SBC-adjusted FCF and clean DSRI/GMI/AQI/DEPI",
            cut = t.beneish_grey_gt
        ),
    ))
}

/// Evaluates the valuation-agnostic SEC & accounting forensic gate.
#[must_use]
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
            if v.ratio.is_finite() {
                if v.ratio >= t.sloan_high_min_ratio {
                    push(ForensicTrigger::SloanAccrualsHigh);
                } else if v.ratio >= t.sloan_elevated_min_ratio {
                    push(ForensicTrigger::SloanAccrualsElevated);
                }
            }
        }
        if let MetricValue::Computed { value: ref v, .. } = f.beneish
            && let Some(m) = finite(v.m_score)
        {
            has_computed_forensics = true;
            if let Some((_, reason)) = beneish_hypergrowth_suppression(f, inputs.valuation, t) {
                suppressed_metrics.push(SuppressedMetric {
                    metric: "forensics.beneish".to_string(),
                    reason,
                });
            } else if m > t.beneish_manipulation_gt {
                push(ForensicTrigger::BeneishMManipulationWindow);
            } else if m > t.beneish_grey_gt {
                push(ForensicTrigger::BeneishMGreyZone);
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
            if is_high_sbc_burn(v) {
                push(ForensicTrigger::HighSbcBurn);
            }
            if v.fcf_ttm_usd > 0.0 && v.sbc_adjusted_fcf_ttm_usd <= 0.0 {
                push(ForensicTrigger::SbcTurnsPositiveFcfNegative);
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
                push(ForensicTrigger::ArOutpacingRevenue);
            }
            if super::forensics::is_inv_wc_divergent_vals(
                v.inventory_stretch_vs_revenue_pct,
                v.delta_dio_days,
                t.wc_divergence_min_pp,
                t.wc_divergence_min_days,
            ) {
                push(ForensicTrigger::InventoryOutpacingRevenue);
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
            if let Some(raw_kw) = d.risk_keywords {
                for kw in raw_kw
                    .split([',', ';'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let kw_low = kw.to_ascii_lowercase();
                    // SEC Rule 10D-1 clawback policy prose in DEF 14A routinely references
                    // "restatement" in hypothetical recoupment terms, not an accounting restatement.
                    let proxy_clawback_boilerplate =
                        d.form == "DEF 14A" && d.item_code == "clawback" && kw_low == "restatement";
                    if !proxy_clawback_boilerplate && is_severe_filing_distress_keyword(&kw_low) {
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
            .any(|s| !is_nt_event(s.event_kind))
    });
    let mut has_recent_debt_203 = false;
    if let Some(events) = inputs.acute_events {
        for ev in events {
            if ev.event_kind.is_distress_shock()
                && !is_nt_event(ev.event_kind)
                && is_date_within_age(&ev.filing_date, as_of_date, 90)
            {
                has_non_nt_distress_shock = true;
            }
            if ev.event_kind == SecAcuteEventKind::Item203DirectFinancialObligation
                && is_date_within_age(
                    &ev.filing_date,
                    as_of_date,
                    t.debt_obligation_acute_window_days,
                )
            {
                has_recent_debt_203 = true;
            }
        }
    }

    let has_unresolved_distress = has_non_nt_distress_shock || has_severe_filing_distress;
    let mut has_uncured_nt_shock = false;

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
            let outcome =
                classify_nt_filing_cure(kind, &filing_date, periodic, has_unresolved_distress);
            match outcome {
                NtCureOutcome::FiledTimelyClean {
                    filed_form,
                    filed_date,
                    ..
                } => {
                    suppressed_metrics.push(super::valuation::SuppressedMetric {
                        metric: "nt_late_filing_cured".to_string(),
                        reason: format!(
                            "{form} ({filing_date}) cured by timely clean {filed_form} filed {filed_date}"
                        ),
                    });
                }
                other if other.keeps_distress_shock() => {
                    has_uncured_nt_shock = true;
                }
                _ => {}
            }
        }
    } else if let Some(f) = inputs.forensics {
        if f.acute_sec_shocks_90d
            .iter()
            .any(|s| is_nt_event(s.event_kind))
        {
            has_uncured_nt_shock = true;
        }
        for ev in &f.acute_sec_events_90d {
            if is_nt_event(ev.event_kind)
                && !ev.is_distress_shock
                && let Some(note) = &ev.cure_annotation
            {
                suppressed_metrics.push(super::valuation::SuppressedMetric {
                    metric: "nt_late_filing_cured".to_string(),
                    reason: format!("{} ({}) cured: {note}", ev.form, ev.filing_date),
                });
            }
        }
    } else if let Some(events) = inputs.acute_events {
        for ev in events {
            if is_nt_event(ev.event_kind) && is_date_within_age(&ev.filing_date, as_of_date, 90) {
                has_uncured_nt_shock = true;
            }
        }
    }

    if has_non_nt_distress_shock || has_uncured_nt_shock {
        push(ForensicTrigger::AcuteAccountingOrDistressShock);
    }

    if has_recent_debt_203 && is_debt_obligation_material(inputs.valuation, t) {
        push(ForensicTrigger::MaterialDebtShock);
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

fn is_debt_obligation_material(valuation: Option<&ValuationStats>, t: &RegimeThresholds) -> bool {
    let Some(v) = valuation else {
        return false;
    };
    let net_debt_confirmed = finite(v.net_cash_pct_mcap).is_some_and(|nc| nc < 0.0)
        || v.ev_components.as_ref().is_some_and(|ev| {
            matches!(
                (finite(ev.cash_st_inv_usd), finite(ev.total_debt_usd)),
                (Some(c), Some(d)) if c < d
            )
        });
    if !net_debt_confirmed {
        return false;
    }
    match (
        v.ev_components
            .as_ref()
            .and_then(|ev| finite(ev.total_debt_usd))
            .filter(|d| *d >= 0.0),
        finite_pos(v.enterprise_value_usd),
    ) {
        (Some(debt), Some(ev)) => (debt / ev) >= t.material_debt_to_ev_min,
        _ => finite(v.net_cash_pct_mcap).is_some_and(|nc| -nc >= t.material_debt_to_ev_min * 100.0),
    }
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
        .is_some_and(|i| {
            i.other_sells.tx_count >= 3
                && i.other_sells.distinct_insiders >= 2
                && i.discretionary_buys.tx_count == 0
                && !selling_window_stale(
                    i.latest_discretionary_sell_date
                        .as_deref()
                        .or(i.net_30d_window_end.as_deref()),
                    inputs.as_of,
                )
                && !is_exercise_financed_selling(i)
        })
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
        let regime = match (valuation_state, crowd_state) {
            (ValuationState::Cheap, CrowdState::Elevated) => {
                if low_confidence {
                    confidence_capped = true;
                    ContrarianRegime::ValueTrap
                } else {
                    ContrarianRegime::CrowdedValueTrap
                }
            }
            (ValuationState::Cheap, _) => {
                if low_confidence || crowd_state == CrowdState::Unconfirmed {
                    confidence_capped = true;
                }
                ContrarianRegime::ValueTrap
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
        }
    }

    fn clean_forensics(sloan_ratio: f64, fcf: f64, sbc_adj_fcf: f64) -> ForensicsStats {
        ForensicsStats {
            issuer_class: IssuerClass::GeneralCorporate,
            sbc_fcf: MetricValue::computed(
                SbcFcfProfile {
                    ocf_ttm_usd: fcf + 100.0,
                    capex_ttm_usd: 100.0,
                    sbc_ttm_usd: fcf - sbc_adj_fcf,
                    revenue_ttm_usd: 10_000.0,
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
                                            )
                                        ),
                                        "Rich valuation emitted value trap: {res:?}"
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
                                        !flags.iter().any(|f| f.contains("value_trap")),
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
                    | ContrarianRegime::RichMultipleDivergence
                    | ContrarianRegime::ContrarianNeglect,
                ) => 2,
                Some(
                    ContrarianRegime::CrowdedValueTrap | ContrarianRegime::CrowdedRichDivergence,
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

        // 3. Subsequent 10-Q carrying concrete Tier-1 distress keeps NT shock active + annotated.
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
            gate_unresolved
                .triggers
                .contains(&ForensicTrigger::AcuteAccountingOrDistressShock)
                && gate_unresolved
                    .triggers
                    .contains(&ForensicTrigger::SevereFilingDistressKeywords),
            "Unresolved Tier-1 filing distress must keep NT shock active: {gate_unresolved:?}"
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
        let outcome = classify_nt_filing_cure(
            SecAcuteEventKind::LateFilingNt10q,
            "2026-12-04",
            &timely_periodic,
            true,
        );
        assert_eq!(
            outcome.annotation().as_deref(),
            Some("10-Q filed 2026-12-09, unresolved distress disclosure"),
            "Annotation must document subsequent filing and unresolved distress"
        );
    }
}
