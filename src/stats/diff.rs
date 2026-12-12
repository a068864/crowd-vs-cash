use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::service::{FilingTextDiffSummary, TickerSnapshot};

use super::MetricUnit;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct DiffThresholds {
    pub valuation_relative_pct: f64,
    pub insider_net_30d_usd_delta: f64,
    pub z_score_delta: f64,
    pub prediction_probability_pp: f64,
}

impl Default for DiffThresholds {
    fn default() -> Self {
        Self {
            valuation_relative_pct: 5.0,
            insider_net_30d_usd_delta: 100_000.0,
            z_score_delta: 0.75,
            prediction_probability_pp: 8.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiffSeverity {
    Actionable,
    Minor,
    Unchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MetricMoveKind {
    Relative,
    Absolute,
    NewlyAvailable,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MetricMove {
    /// Stable snapshot metric key; prediction keys include the ordered market identifier.
    pub metric: String,
    /// Relative, absolute, newly available, or unavailable movement classification.
    pub kind: MetricMoveKind,
    /// Baseline value, or null when the metric was unavailable.
    pub previous_value: Option<f64>,
    /// Current value, or null when the metric became unavailable.
    pub current_value: Option<f64>,
    /// Current minus previous value in the metric's native units.
    pub delta: Option<f64>,
    /// Percentage movement relative to the absolute baseline for valuation metrics.
    pub relative_change_pct: Option<f64>,
    #[serde(default)]
    #[schemars(
        description = "Display unit for snapshot diff formatting (usd, pct, ratio, z_score, probability_pct, or raw)."
    )]
    pub unit: MetricUnit,
}

fn metric_unit_for(metric: &str) -> MetricUnit {
    if metric.ends_with("_usd") {
        MetricUnit::Usd
    } else if metric.starts_with("prediction_probability:") {
        MetricUnit::ProbabilityPct
    } else if metric.ends_with("_pct") || metric == "net_cash_pct_mcap" {
        MetricUnit::Pct
    } else if metric.ends_with("_z_score") {
        MetricUnit::ZScore
    } else if matches!(metric, "pe_ttm" | "ev_ebitda") {
        MetricUnit::Ratio
    } else {
        MetricUnit::Raw
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PrimaryEventChange {
    /// Filing event type: form4, 10q, or 10k.
    pub event: String,
    /// Baseline stable filing identifier, or null when no filing was reported.
    pub previous_identifier: Option<String>,
    /// Current stable filing identifier, or null when no filing is reported.
    pub current_identifier: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SnapshotDiff {
    /// Normalized ticker symbol shared by both snapshots.
    pub symbol: String,
    /// ISO date of the strictly earlier or selected lookback baseline.
    pub previous_snapshot_date: String,
    /// ISO date of the latest captured daily snapshot.
    pub current_snapshot_date: String,
    /// Actionable, minor, or unchanged deterministic materiality classification.
    pub severity: DiffSeverity,
    /// Empirical flags present now but absent from the baseline, in sorted order.
    pub added_flags: Vec<String>,
    /// Empirical flags cleared since the baseline, in sorted order.
    pub removed_flags: Vec<String>,
    /// Latest Form 4, 10-Q, or 10-K identifier transitions.
    pub new_primary_events: Vec<PrimaryEventChange>,
    /// Metric movements meeting the configured materiality or availability thresholds.
    pub material_metric_moves: Vec<MetricMove>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotDiffStatus {
    Ready,
    NoSnapshots,
    NoBaseline,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SnapshotDiffReport {
    /// Normalized ticker symbol.
    pub symbol: String,
    /// Canonical requested baseline: last, Nd, or YYYY-MM-DD.
    pub since: String,
    /// Ready, `no_snapshots`, or `no_baseline` read result.
    pub status: SnapshotDiffStatus,
    /// Latest stored snapshot date when one exists.
    pub current_snapshot_date: Option<String>,
    /// Resolved stored baseline date when one exists.
    pub baseline_snapshot_date: Option<String>,
    /// Deterministic snapshot diff when both sides are available.
    pub diff: Option<SnapshotDiff>,
    /// Prioritized thesis-drift filing diff highlights (10-K/10-Q/DEF 14A/8-K) for `cvc diff`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filing_text_highlights: Vec<FilingTextDiffSummary>,
}

#[must_use]
pub fn diff_snapshots(previous: &TickerSnapshot, current: &TickerSnapshot) -> SnapshotDiff {
    diff_snapshots_with_thresholds(previous, current, DiffThresholds::default())
}

#[must_use]
pub(super) fn diff_snapshots_with_thresholds(
    previous: &TickerSnapshot,
    current: &TickerSnapshot,
    thresholds: DiffThresholds,
) -> SnapshotDiff {
    let mut diff = SnapshotDiff {
        symbol: current.symbol.clone(),
        previous_snapshot_date: previous.snapshot_date.clone(),
        current_snapshot_date: current.snapshot_date.clone(),
        severity: DiffSeverity::Unchanged,
        added_flags: Vec::new(),
        removed_flags: Vec::new(),
        new_primary_events: Vec::new(),
        material_metric_moves: Vec::new(),
    };

    if previous.fingerprint == current.fingerprint {
        return diff;
    }

    diff.added_flags = current
        .active_flags
        .difference(&previous.active_flags)
        .cloned()
        .collect();
    diff.removed_flags = previous
        .active_flags
        .difference(&current.active_flags)
        .cloned()
        .collect();

    push_primary_event(
        &mut diff,
        "form4",
        &previous.metrics.latest_form4_accession,
        &current.metrics.latest_form4_accession,
    );
    push_primary_event(
        &mut diff,
        "10q",
        &previous.metrics.latest_10q_accession,
        &current.metrics.latest_10q_accession,
    );
    push_primary_event(
        &mut diff,
        "10k",
        &previous.metrics.latest_10k_accession,
        &current.metrics.latest_10k_accession,
    );

    for (name, previous_value, current_value) in [
        ("pe_ttm", previous.metrics.pe_ttm, current.metrics.pe_ttm),
        (
            "ev_ebitda",
            previous.metrics.ev_ebitda,
            current.metrics.ev_ebitda,
        ),
    ] {
        push_relative_move(
            &mut diff,
            name,
            previous_value,
            current_value,
            thresholds.valuation_relative_pct,
        );
    }

    // Signed percentage-point metrics can cross zero; use absolute pp deltas
    // instead of relative % changes to avoid near-zero false alarms and zero blind spots.
    for (name, previous_value, current_value) in [
        (
            "fcf_yield_pct",
            previous.metrics.fcf_yield_pct,
            current.metrics.fcf_yield_pct,
        ),
        (
            "operating_margin_ttm_pct",
            previous.metrics.operating_margin_ttm_pct,
            current.metrics.operating_margin_ttm_pct,
        ),
        (
            "net_cash_pct_mcap",
            previous.metrics.net_cash_pct_mcap,
            current.metrics.net_cash_pct_mcap,
        ),
        (
            "yoy_revenue_growth_pct",
            previous.metrics.yoy_revenue_growth_pct,
            current.metrics.yoy_revenue_growth_pct,
        ),
    ] {
        push_absolute_move(&mut diff, name, previous_value, current_value, 2.0);
    }

    push_absolute_move(
        &mut diff,
        "insider_net_30d_usd",
        previous.metrics.insider_net_30d_usd,
        current.metrics.insider_net_30d_usd,
        thresholds.insider_net_30d_usd_delta,
    );

    for (name, previous_value, current_value) in [
        (
            "attention_z_score",
            previous.metrics.attention_z_score,
            current.metrics.attention_z_score,
        ),
        (
            "retail_chatter_z_score",
            previous.metrics.retail_chatter_z_score,
            current.metrics.retail_chatter_z_score,
        ),
        (
            "news_velocity_z_score",
            previous.metrics.news_velocity_z_score,
            current.metrics.news_velocity_z_score,
        ),
    ] {
        push_absolute_move(
            &mut diff,
            name,
            previous_value,
            current_value,
            thresholds.z_score_delta,
        );
    }

    let market_keys: BTreeSet<&String> = previous
        .metrics
        .prediction_probabilities
        .keys()
        .chain(current.metrics.prediction_probabilities.keys())
        .collect();
    for key in market_keys {
        push_absolute_move(
            &mut diff,
            &format!("prediction_probability:{key}"),
            previous.metrics.prediction_probabilities.get(key).copied(),
            current.metrics.prediction_probabilities.get(key).copied(),
            thresholds.prediction_probability_pp,
        );
    }

    diff.severity = if !diff.added_flags.is_empty()
        || !diff.removed_flags.is_empty()
        || !diff.new_primary_events.is_empty()
        || !diff.material_metric_moves.is_empty()
    {
        DiffSeverity::Actionable
    } else {
        DiffSeverity::Minor
    };
    diff
}

fn push_primary_event(
    diff: &mut SnapshotDiff,
    event: &str,
    previous: &Option<String>,
    current: &Option<String>,
) {
    if current.is_some() && previous != current {
        diff.new_primary_events.push(PrimaryEventChange {
            event: event.to_string(),
            previous_identifier: previous.clone(),
            current_identifier: current.clone(),
        });
    }
}

/// Minimum strictly positive baseline required before emitting a percentage relative move.
/// Smaller or negative bases fall back to an absolute delta check so multiples near zero
/// never explode into spurious five-figure percentage swings.
const MIN_RELATIVE_BASE: f64 = 0.5;
/// Minimum absolute delta (in multiple units) required when falling back from relative to
/// absolute moves for non-positive, sign-flipped, or near-zero valuation baselines.
const VALUATION_ABSOLUTE_FALLBACK_FLOOR: f64 = 1.0;

fn push_relative_move(
    diff: &mut SnapshotDiff,
    metric: &str,
    previous: Option<f64>,
    current: Option<f64>,
    threshold_pct: f64,
) {
    let (previous, current) = match availability_move(diff, metric, previous, current) {
        Some(values) => values,
        None => return,
    };
    let delta = crate::stats::math::round4(current - previous);
    if delta == 0.0 {
        return;
    }
    if previous >= MIN_RELATIVE_BASE && current > 0.0 {
        let relative_change_pct = delta / previous * 100.0;
        if relative_change_pct.abs() >= threshold_pct {
            diff.material_metric_moves.push(MetricMove {
                metric: metric.to_string(),
                kind: MetricMoveKind::Relative,
                previous_value: Some(previous),
                current_value: Some(current),
                delta: Some(delta),
                relative_change_pct: Some(relative_change_pct),
                unit: metric_unit_for(metric),
            });
        }
    } else if delta.abs() >= VALUATION_ABSOLUTE_FALLBACK_FLOOR {
        diff.material_metric_moves.push(MetricMove {
            metric: metric.to_string(),
            kind: MetricMoveKind::Absolute,
            previous_value: Some(previous),
            current_value: Some(current),
            delta: Some(delta),
            relative_change_pct: None,
            unit: metric_unit_for(metric),
        });
    }
}

fn push_absolute_move(
    diff: &mut SnapshotDiff,
    metric: &str,
    previous: Option<f64>,
    current: Option<f64>,
    threshold: f64,
) {
    let (previous, current) = match availability_move(diff, metric, previous, current) {
        Some(values) => values,
        None => return,
    };
    let delta = crate::stats::math::round4(current - previous);
    if delta.abs() >= threshold {
        diff.material_metric_moves.push(MetricMove {
            metric: metric.to_string(),
            kind: MetricMoveKind::Absolute,
            previous_value: Some(previous),
            current_value: Some(current),
            delta: Some(delta),
            relative_change_pct: None,
            unit: metric_unit_for(metric),
        });
    }
}

fn availability_move(
    diff: &mut SnapshotDiff,
    metric: &str,
    previous: Option<f64>,
    current: Option<f64>,
) -> Option<(f64, f64)> {
    let previous = finite(previous);
    let current = finite(current);
    match (previous, current) {
        (None, None) => None,
        (None, Some(current)) => {
            diff.material_metric_moves.push(MetricMove {
                metric: metric.to_string(),
                kind: MetricMoveKind::NewlyAvailable,
                previous_value: None,
                current_value: Some(current),
                delta: None,
                relative_change_pct: None,
                unit: metric_unit_for(metric),
            });
            None
        }
        (Some(previous), None) => {
            diff.material_metric_moves.push(MetricMove {
                metric: metric.to_string(),
                kind: MetricMoveKind::Unavailable,
                previous_value: Some(previous),
                current_value: None,
                delta: None,
                relative_change_pct: None,
                unit: metric_unit_for(metric),
            });
            None
        }
        (Some(previous), Some(current)) => Some((previous, current)),
    }
}

fn finite(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite())
}
