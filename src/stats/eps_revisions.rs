use std::collections::BTreeMap;

use chrono::{Duration, NaiveDate};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::db::repo::EpsEstimateSnapshotRecord;

use super::{EPS_REVISION_MIN_SPAN_DAYS, MetricStatus, ShareClassAlignment, round2, round4};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Longitudinal consensus EPS estimate revision velocity derived from locally cached Finnhub calendar snapshots."
)]
pub struct EpsRevisionStats {
    #[schemars(
        description = "Hygiene status: ok (>=23d snapshot span with matched 30d/90d prior), thin (<23d span or no prior snapshot in window), or missing."
    )]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest ISO capture date (YYYY-MM-DD) of consensus EPS snapshot.")]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Target fiscal quarter/period being tracked (e.g. '2027Q1').")]
    pub target_period: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest consensus EPS estimate (USD/share).")]
    pub eps_current_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "30-day percentage change in consensus EPS estimate (null when |prior| < $0.10 or insufficient history)."
    )]
    pub rev_30d_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "90-day percentage change in consensus EPS estimate (null when |prior| < $0.10 or insufficient history)."
    )]
    pub rev_90d_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Categorical hygiene flag ('high', 'near_zero_eps_denominator', 'accumulating_history')."
    )]
    pub confidence_flag: Option<String>,
    #[schemars(description = "Number of daily EPS snapshots stored for this target period.")]
    pub snapshot_days: usize,
}

/// Computes longitudinal consensus EPS revision velocity from locally persisted Finnhub calendar snapshots.
pub fn compute_eps_revision_stats(
    snapshots: &[EpsEstimateSnapshotRecord],
    target_period: Option<&str>,
) -> EpsRevisionStats {
    compute_eps_revision_stats_with_alignment(
        snapshots,
        target_period,
        ShareClassAlignment::Aligned,
    )
}

/// Computes longitudinal consensus EPS revision velocity while quarantining per-share
/// estimates when Finnhub per-share anchors diverge from the quoted share class.
#[must_use]
pub fn compute_eps_revision_stats_with_alignment(
    snapshots: &[EpsEstimateSnapshotRecord],
    target_period: Option<&str>,
    alignment: ShareClassAlignment,
) -> EpsRevisionStats {
    let resolved_period: Option<String> = target_period
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| {
            snapshots
                .iter()
                .filter(|s| s.eps_estimate.is_finite())
                .filter_map(|s| {
                    NaiveDate::parse_from_str(&s.captured_date, "%Y-%m-%d")
                        .ok()
                        .map(|d| (d, s.target_period.as_str()))
                })
                .max_by_key(|(d, _)| *d)
                .map(|(_, tp)| tp.to_string())
        });
    let by_date: BTreeMap<NaiveDate, &EpsEstimateSnapshotRecord> = snapshots
        .iter()
        .filter(|s| {
            s.eps_estimate.is_finite()
                && resolved_period
                    .as_deref()
                    .is_none_or(|tp| s.target_period == tp)
        })
        .filter_map(|s| {
            NaiveDate::parse_from_str(&s.captured_date, "%Y-%m-%d")
                .ok()
                .map(|d| (d, s))
        })
        .collect();
    let deduped: Vec<(NaiveDate, &EpsEstimateSnapshotRecord)> = by_date.into_iter().collect();

    let Some(&(latest_date, latest)) = deduped.last() else {
        return EpsRevisionStats {
            status: MetricStatus::Missing,
            reason: Some("no consensus EPS snapshots cached yet".to_string()),
            as_of: None,
            target_period: target_period.map(String::from),
            eps_current_usd: None,
            rev_30d_pct: None,
            rev_90d_pct: None,
            confidence_flag: None,
            snapshot_days: 0,
        };
    };

    if alignment.is_vendor_per_share_mismatched() {
        return EpsRevisionStats {
            status: MetricStatus::Thin,
            reason: alignment.reason(),
            as_of: Some(latest.captured_date.clone()),
            target_period: Some(latest.target_period.clone()),
            eps_current_usd: None,
            rev_30d_pct: None,
            rev_90d_pct: None,
            confidence_flag: Some("share_class_or_adr_mismatch".to_string()),
            snapshot_days: deduped.len(),
        };
    }

    let earliest_date = deduped.first().map_or(latest_date, |(d, _)| *d);
    let span_days =
        usize::try_from((latest_date - earliest_date).num_days().max(0)).unwrap_or(usize::MAX);

    let find_prior = |days_ago: i64| -> Option<&EpsEstimateSnapshotRecord> {
        let target = latest_date - Duration::days(days_ago);
        deduped
            .iter()
            .filter_map(|(d, s)| {
                let diff = (*d - target).num_days().abs();
                if diff <= 7 && *d < latest_date {
                    Some((diff, *s))
                } else {
                    None
                }
            })
            .min_by_key(|(diff, _)| *diff)
            .map(|(_, s)| s)
    };

    let mut near_zero_guard = false;
    let calc_rev = |prior: Option<&EpsEstimateSnapshotRecord>, guard: &mut bool| -> Option<f64> {
        let p = prior?.eps_estimate;
        if !p.is_finite() || p.abs() < 0.10 || p * latest.eps_estimate < 0.0 {
            *guard = true;
            return None;
        }
        Some(round2(((latest.eps_estimate - p) / p.abs()) * 100.0))
    };

    let rev_30d_pct = calc_rev(find_prior(30), &mut near_zero_guard);
    let rev_90d_pct = calc_rev(find_prior(90), &mut near_zero_guard);

    let (status, reason, conf) = if span_days < EPS_REVISION_MIN_SPAN_DAYS {
        (
            MetricStatus::Thin,
            Some(format!(
                "local EPS revision history accumulating ({span_days}d span; requires >={EPS_REVISION_MIN_SPAN_DAYS}d)"
            )),
            "accumulating_history",
        )
    } else if near_zero_guard {
        (
            MetricStatus::Ok,
            Some(
                "prior EPS estimate near zero (<$0.10) or crossed zero; revision % nulled"
                    .to_string(),
            ),
            "near_zero_eps_denominator",
        )
    } else if rev_30d_pct.is_none() && rev_90d_pct.is_none() {
        (
            MetricStatus::Thin,
            Some("no prior EPS snapshot within 30d±7d or 90d±7d window".to_string()),
            "accumulating_history",
        )
    } else {
        (MetricStatus::Ok, None, "high")
    };

    EpsRevisionStats {
        status,
        reason,
        as_of: Some(latest.captured_date.clone()),
        target_period: Some(latest.target_period.clone()),
        eps_current_usd: Some(round4(latest.eps_estimate)),
        rev_30d_pct,
        rev_90d_pct,
        confidence_flag: Some(conf.to_string()),
        snapshot_days: deduped.len(),
    }
}
