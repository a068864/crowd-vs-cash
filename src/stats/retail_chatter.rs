use std::collections::{BTreeMap, BTreeSet};

use chrono::{Duration, NaiveDate, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::db::repo::RetailChatterRecord;

use super::{
    MetricStatus, PercentileBand, RETAIL_CHATTER_MIN_SAMPLE_DAYS, classify_percentile_band,
    empirical_percentile, round2,
};

const MIN_POSITIVE_CHATTER_DAYS: usize = 5;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Zero-key finance-native retail discussion rank and mention velocity from ApeWisdom (Reddit + 4chan /biz)."
)]
pub struct RetailChatterStats {
    #[schemars(
        description = "Hygiene status: ok, thin, or missing (if upstream failed). Absence from top-200 is ok with explicit reason."
    )]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when quiet/absent or degraded.")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Latest ISO date (YYYY-MM-DD) of ApeWisdom retail chatter observation."
    )]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Upstream source identifier ('apewisdom').")]
    pub source: Option<String>,
    #[schemars(
        description = "Number of daily observations stored in SQLite over the 90-day window."
    )]
    pub sample_days: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Current ApeWisdom mention rank across all discussed stocks (1 = most discussed)."
    )]
    pub rank: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "ApeWisdom rank 24 hours prior.")]
    pub rank_24h_ago: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Mentions counted over the trailing 24 hours.")]
    pub mentions_24h: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Mentions counted in the prior 24-hour window.")]
    pub mentions_24h_ago: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Aggregate upvotes over the trailing 24 hours.")]
    pub upvotes_24h: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Guarded 90-day empirical percentile (0..100) of mentions_24h; null when sample_days < 30."
    )]
    pub percentile_90d: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Robust log1p median-absolute-deviation z-score of the latest 24h mentions against the trailing 90-day window."
    )]
    pub mentions_log_mad_z: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "90-day empirical percentile band of ApeWisdom 24h mentions.")]
    pub percentile_band: Option<PercentileBand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Ratio of 24h mentions to prior-24h mentions when prior > 0.")]
    pub mentions_24h_ratio: Option<f64>,
}

/// Computes `ApeWisdom` retail chatter statistics with guarded 90-day empirical percentile.
/// Any date present in `global_sync_dates` without a row for this ticker is treated as
/// `mentions_24h = 0` (outside the top-200), preventing stalled `sample_days`, survivorship bias,
/// and stale spike flags once chatter subsides.
pub fn compute_retail_chatter_stats(
    rows: &[RetailChatterRecord],
    global_sync_dates: &[String],
    sync_succeeded: bool,
) -> RetailChatterStats {
    let mut parsed_dates: BTreeSet<NaiveDate> = BTreeSet::new();
    for d in global_sync_dates {
        if let Ok(dt) = NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d") {
            parsed_dates.insert(dt);
        }
    }
    let mut by_date: BTreeMap<NaiveDate, &RetailChatterRecord> = BTreeMap::new();
    for r in rows {
        if let Ok(dt) = NaiveDate::parse_from_str(r.trade_date.trim(), "%Y-%m-%d") {
            parsed_dates.insert(dt);
            by_date.insert(dt, r);
        }
    }

    let Some(&latest_date) = parsed_dates.iter().next_back() else {
        return if sync_succeeded {
            RetailChatterStats {
                status: MetricStatus::Ok,
                reason: Some("not in ApeWisdom top-200 discussed stocks".to_string()),
                as_of: Some(Utc::now().format("%Y-%m-%d").to_string()),
                source: Some("apewisdom".to_string()),
                sample_days: 0,
                rank: None,
                rank_24h_ago: None,
                mentions_24h: Some(0),
                mentions_24h_ago: None,
                upvotes_24h: None,
                percentile_90d: None,
                mentions_log_mad_z: None,
                percentile_band: None,
                mentions_24h_ratio: None,
            }
        } else {
            RetailChatterStats {
                status: MetricStatus::Missing,
                reason: Some("no ApeWisdom retail chatter cached".to_string()),
                as_of: None,
                source: Some("apewisdom".to_string()),
                sample_days: 0,
                rank: None,
                rank_24h_ago: None,
                mentions_24h: None,
                mentions_24h_ago: None,
                upvotes_24h: None,
                percentile_90d: None,
                mentions_log_mad_z: None,
                percentile_band: None,
                mentions_24h_ratio: None,
            }
        };
    };

    // Enforce the trailing 90-calendar-day window ending on `latest_date`.
    let window_start = latest_date - Duration::days(89);
    let window_dates: Vec<NaiveDate> = parsed_dates
        .range(window_start..=latest_date)
        .copied()
        .collect();
    let mentions_series: Vec<f64> = window_dates
        .iter()
        .filter_map(|d| match by_date.get(d) {
            Some(r) => r.mentions_24h.map(|m| m.max(0) as f64),
            // Absent from top-200 on a synced date means 0 mentions by design (rank data).
            None => Some(0.0),
        })
        .collect();
    let sample_days = mentions_series.len();
    let positive_days = mentions_series.iter().filter(|&&m| m > 0.0).count();
    let has_sufficient_positive_days = positive_days >= MIN_POSITIVE_CHATTER_DAYS;
    let latest_mentions_opt: Option<f64> = match by_date.get(&latest_date) {
        Some(row) => row.mentions_24h.map(|m| m.max(0) as f64),
        // Absent from top-200 on a synced date means 0 mentions by design (rank data).
        None => Some(0.0),
    };
    let mentions_log_mad_z =
        if sample_days >= RETAIL_CHATTER_MIN_SAMPLE_DAYS && has_sufficient_positive_days {
            latest_mentions_opt
                .and_then(|latest_m| {
                    crate::stats::math::log_mad_z_with_fallback(&mentions_series, latest_m)
                })
                .map(round2)
        } else {
            None
        };

    if let Some(latest) = by_date.get(&latest_date) {
        let percentile_90d =
            if sample_days >= RETAIL_CHATTER_MIN_SAMPLE_DAYS && has_sufficient_positive_days {
                latest
                    .mentions_24h
                    .and_then(|m| empirical_percentile(&mentions_series, m.max(0) as f64))
            } else {
                None
            };

        let reason = if sample_days < RETAIL_CHATTER_MIN_SAMPLE_DAYS {
            Some(format!(
                "rank/mentions live; 90d percentile nulled until {RETAIL_CHATTER_MIN_SAMPLE_DAYS} daily snapshots accumulate ({sample_days}d)"
            ))
        } else if positive_days == 0 {
            Some("no positive ApeWisdom mentions recorded in trailing 90d".to_string())
        } else if !has_sufficient_positive_days {
            Some(format!(
                "sparse ApeWisdom coverage ({positive_days} positive day(s) in trailing 90d; requires >= {MIN_POSITIVE_CHATTER_DAYS} for 90d percentile)"
            ))
        } else {
            None
        };

        let mentions_24h_ratio = match (latest.mentions_24h, latest.mentions_24h_ago) {
            (Some(cur), Some(n)) if cur >= 0 && n > 0 => Some(round2(cur as f64 / n as f64)),
            _ => None,
        };
        let status = if sample_days < RETAIL_CHATTER_MIN_SAMPLE_DAYS && percentile_90d.is_none() {
            MetricStatus::Thin
        } else {
            MetricStatus::Ok
        };
        RetailChatterStats {
            status,
            reason,
            as_of: Some(latest.trade_date.clone()),
            source: Some(latest.source.clone()),
            sample_days,
            rank: latest.rank,
            rank_24h_ago: latest.rank_24h_ago,
            mentions_24h: latest.mentions_24h,
            mentions_24h_ago: latest.mentions_24h_ago,
            upvotes_24h: latest.upvotes_24h,
            percentile_90d,
            mentions_log_mad_z,
            percentile_band: classify_percentile_band(percentile_90d),
            mentions_24h_ratio,
        }
    } else {
        let percentile_90d =
            if sample_days >= RETAIL_CHATTER_MIN_SAMPLE_DAYS && has_sufficient_positive_days {
                empirical_percentile(&mentions_series, 0.0)
            } else {
                None
            };
        let reason = if sample_days < RETAIL_CHATTER_MIN_SAMPLE_DAYS {
            Some(format!(
                "not in ApeWisdom top-200 discussed stocks; 90d percentile nulled until {RETAIL_CHATTER_MIN_SAMPLE_DAYS} daily snapshots accumulate ({sample_days}d)"
            ))
        } else if positive_days == 0 {
            Some(
                "not in ApeWisdom top-200 discussed stocks (no appearances in trailing 90d)"
                    .to_string(),
            )
        } else if !has_sufficient_positive_days {
            Some(format!(
                "not in ApeWisdom top-200 discussed stocks; sparse coverage ({positive_days} positive day(s) in trailing 90d; requires >= {MIN_POSITIVE_CHATTER_DAYS} for 90d percentile)"
            ))
        } else {
            Some("not in ApeWisdom top-200 discussed stocks".to_string())
        };

        let status = if sample_days < RETAIL_CHATTER_MIN_SAMPLE_DAYS && percentile_90d.is_none() {
            MetricStatus::Thin
        } else {
            MetricStatus::Ok
        };

        RetailChatterStats {
            status,
            reason,
            as_of: Some(latest_date.format("%Y-%m-%d").to_string()),
            source: Some("apewisdom".to_string()),
            sample_days,
            rank: None,
            rank_24h_ago: None,
            mentions_24h: Some(0),
            mentions_24h_ago: None,
            upvotes_24h: None,
            percentile_90d,
            mentions_log_mad_z,
            percentile_band: classify_percentile_band(percentile_90d),
            mentions_24h_ratio: None,
        }
    }
}
