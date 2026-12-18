use std::collections::BTreeMap;

use chrono::{Duration, NaiveDate};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::db::repo::{EpsEstimateSnapshotRecord, EquityDailyPriceRecord};

use super::forensics::{build_split_factor_map, split_factor_for_date};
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
        None,
    )
}

/// Computes longitudinal consensus EPS revision velocity while quarantining per-share
/// estimates when Finnhub per-share anchors diverge from the quoted share class.
#[must_use]
pub fn compute_eps_revision_stats_with_alignment(
    snapshots: &[EpsEstimateSnapshotRecord],
    target_period: Option<&str>,
    alignment: ShareClassAlignment,
    quote_price_usd: Option<f64>,
) -> EpsRevisionStats {
    compute_eps_revision_stats_with_splits(
        snapshots,
        target_period,
        alignment,
        quote_price_usd,
        &[],
    )
}

/// Computes longitudinal consensus EPS revision velocity while quarantining share-class
/// mismatches and normalizing prior snapshots across intervening stock splits.
#[must_use]
pub fn compute_eps_revision_stats_with_splits(
    snapshots: &[EpsEstimateSnapshotRecord],
    target_period: Option<&str>,
    alignment: ShareClassAlignment,
    quote_price_usd: Option<f64>,
    daily_prices: &[EquityDailyPriceRecord],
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

    let find_prior = |days_ago: i64| -> Option<(NaiveDate, &EpsEstimateSnapshotRecord)> {
        let target = latest_date - Duration::days(days_ago);
        deduped
            .iter()
            .filter_map(|(d, s)| {
                let diff = (*d - target).num_days().abs();
                if diff <= 7 && *d < latest_date {
                    Some((diff, *d, *s))
                } else {
                    None
                }
            })
            .min_by_key(|(diff, _, _)| *diff)
            .map(|(_, d, s)| (d, s))
    };

    let split_map = build_split_factor_map(daily_prices);
    let latest_sf = if split_map.is_empty() {
        1.0
    } else {
        split_factor_for_date(&split_map, latest_date)
    };

    let is_fy = latest
        .target_period
        .trim()
        .to_ascii_uppercase()
        .contains("FY");
    let floor = if is_fy { 0.0050 } else { 0.00125 };
    let fallback_abs_floor = if is_fy { 0.40 } else { 0.10 };
    let price = quote_price_usd.filter(|p| p.is_finite() && *p > 0.0);

    let mut near_zero_guard = false;
    let calc_rev =
        |prior: Option<(NaiveDate, &EpsEstimateSnapshotRecord)>, guard: &mut bool| -> Option<f64> {
            let (prior_date, prior_rec) = prior?;
            let raw_p = prior_rec.eps_estimate;
            let p = if split_map.is_empty() {
                raw_p
            } else {
                let prior_sf = split_factor_for_date(&split_map, prior_date);
                if latest_sf.is_finite()
                    && prior_sf.is_finite()
                    && latest_sf > 0.0
                    && prior_sf > 0.0
                {
                    raw_p * (latest_sf / prior_sf)
                } else {
                    raw_p
                }
            };
            let curr = latest.eps_estimate;
            let below_floor = match price {
                Some(px) => p.abs() / px < floor,
                None => p.abs() < fallback_abs_floor,
            };
            if !p.is_finite() || curr * p <= 0.0 || p.abs() < 0.02 || below_floor {
                *guard = true;
                return None;
            }
            let pct = ((curr - p) / p.abs()) * 100.0;
            if !pct.is_finite() {
                *guard = true;
                return None;
            }
            Some(round2(pct))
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
                "prior EPS estimate near zero/below price-scaled floor or crossed zero; revision % nulled"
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

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(
        target_period: &str,
        captured_date: &str,
        eps_estimate: f64,
    ) -> EpsEstimateSnapshotRecord {
        EpsEstimateSnapshotRecord {
            symbol: "TEST".into(),
            target_period: target_period.into(),
            captured_date: captured_date.into(),
            eps_estimate,
            revenue_est: None,
        }
    }

    #[test]
    fn eps_revisions_price_scaled_floor_quarterly_fy_and_missing_price_fallback() {
        // 1. Quarterly $0.05 -> $0.06 on $4.00 stock (0.05 / 4 = 0.0125 >= 0.00125) emits revision.
        let low_px = compute_eps_revision_stats_with_alignment(
            &[
                snap("2027Q1", "2026-11-04", 0.05),
                snap("2027Q1", "2026-12-04", 0.06),
            ],
            Some("2027Q1"),
            ShareClassAlignment::Aligned,
            Some(4.0),
        );
        assert_eq!(low_px.rev_30d_pct, Some(20.0));
        assert_eq!(low_px.confidence_flag.as_deref(), Some("high"));

        // 2. Quarterly $0.08 -> $0.10 on $500.00 stock (0.08 / 500 = 0.00016 < 0.00125) suppresses.
        let high_px = compute_eps_revision_stats_with_alignment(
            &[
                snap("2027Q1", "2026-11-04", 0.08),
                snap("2027Q1", "2026-12-04", 0.10),
            ],
            Some("2027Q1"),
            ShareClassAlignment::Aligned,
            Some(500.0),
        );
        assert_eq!(high_px.rev_30d_pct, None);
        assert_eq!(
            high_px.confidence_flag.as_deref(),
            Some("near_zero_eps_denominator")
        );

        // 3. FY target uses 0.0050 floor on $100 stock ($0.30 suppresses, $0.60 emits).
        let fy_suppress = compute_eps_revision_stats_with_alignment(
            &[
                snap("FY2027", "2026-11-04", 0.30),
                snap("FY2027", "2026-12-04", 0.36),
            ],
            Some("FY2027"),
            ShareClassAlignment::Aligned,
            Some(100.0),
        );
        assert_eq!(fy_suppress.rev_30d_pct, None);
        assert_eq!(
            fy_suppress.confidence_flag.as_deref(),
            Some("near_zero_eps_denominator")
        );

        let fy_emit = compute_eps_revision_stats_with_alignment(
            &[
                snap("FY2027", "2026-11-04", 0.60),
                snap("FY2027", "2026-12-04", 0.72),
            ],
            Some("FY2027"),
            ShareClassAlignment::Aligned,
            Some(100.0),
        );
        assert_eq!(fy_emit.rev_30d_pct, Some(20.0));
        assert_eq!(fy_emit.confidence_flag.as_deref(), Some("high"));

        // 4. Missing quote price falls back to $0.10 (quarterly) / $0.40 (FY).
        let no_px_q = compute_eps_revision_stats_with_alignment(
            &[
                snap("2027Q1", "2026-11-04", 0.09),
                snap("2027Q1", "2026-12-04", 0.11),
            ],
            Some("2027Q1"),
            ShareClassAlignment::Aligned,
            None,
        );
        assert_eq!(no_px_q.rev_30d_pct, None);

        let no_px_fy = compute_eps_revision_stats_with_alignment(
            &[
                snap("FY2027", "2026-11-04", 0.35),
                snap("FY2027", "2026-12-04", 0.42),
            ],
            Some("FY2027"),
            ShareClassAlignment::Aligned,
            None,
        );
        assert_eq!(no_px_fy.rev_30d_pct, None);

        // 5. Absolute floor ($0.02) and zero-crossing/zero-current (current * prior <= 0.0) always suppress.
        let sub_two_cents = compute_eps_revision_stats_with_alignment(
            &[
                snap("2027Q1", "2026-11-04", 0.015),
                snap("2027Q1", "2026-12-04", 0.03),
            ],
            Some("2027Q1"),
            ShareClassAlignment::Aligned,
            Some(1.0),
        );
        assert_eq!(sub_two_cents.rev_30d_pct, None);

        let zero_curr = compute_eps_revision_stats_with_alignment(
            &[
                snap("2027Q1", "2026-11-04", 0.50),
                snap("2027Q1", "2026-12-04", 0.0),
            ],
            Some("2027Q1"),
            ShareClassAlignment::Aligned,
            Some(10.0),
        );
        assert_eq!(zero_curr.rev_30d_pct, None);
    }

    #[test]
    fn eps_revisions_normalizes_prior_snapshot_across_intervening_stock_split() {
        // 10-for-1 forward split between 2026-11-04 (pre-split EPS $10.00, split_factor=10.0)
        // and 2026-12-04 (post-split EPS $1.10, split_factor=1.0) -> true revision is +10.0%, not -89.0%.
        let prices = vec![
            EquityDailyPriceRecord {
                symbol: "TEST".into(),
                trade_date: "2026-11-04".into(),
                close_usd: 100.0,
                adj_close_usd: Some(100.0),
                split_factor: 10.0,
                source: "yahoo".into(),
                updated_at: 0,
            },
            EquityDailyPriceRecord {
                symbol: "TEST".into(),
                trade_date: "2026-12-04".into(),
                close_usd: 110.0,
                adj_close_usd: Some(110.0),
                split_factor: 1.0,
                source: "yahoo".into(),
                updated_at: 0,
            },
        ];
        let stats = compute_eps_revision_stats_with_splits(
            &[
                snap("2027Q1", "2026-11-04", 10.00),
                snap("2027Q1", "2026-12-04", 1.10),
            ],
            Some("2027Q1"),
            ShareClassAlignment::Aligned,
            Some(110.0),
            &prices,
        );
        assert_eq!(stats.rev_30d_pct, Some(10.0));
        assert_eq!(stats.status, MetricStatus::Ok);
    }
}
