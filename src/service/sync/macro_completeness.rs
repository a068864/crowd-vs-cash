use std::collections::{HashMap, HashSet};

use chrono::{DateTime, NaiveDate};

use crate::db::repo::{CftcCotRecord, MacroSeriesObservationRecord, TextEvidenceRecord};
use crate::error::SourceErrorRecord;
use crate::sources::{clean_snippet, fred, treasury};
use crate::stats::{
    COT_MAX_AGE_DAYS, CftcCotStats, CrossVenueMacroMarket, DERIVED_HY_IG_SPREAD_SPEC,
    DERIVED_NET_LIQUIDITY_SPEC, DERIVED_SOFR_IORB_SPEC, DERIVED_VIX_VIX3M_SPEC, DataReadiness,
    ImpliedFedMeetingPath, MacroDiffWindow, MacroHistoricalDiff, MacroNewsVelocityStats,
    MetricStatus, compute_macro_historical_diff, fred_series_max_age_days,
};

use super::super::{DegradedSource, EvidenceItem, FredSeriesSummary, MacroDataCompleteness};

#[expect(
    clippy::too_many_arguments,
    reason = "gathers every macro feed status into a deterministic completeness block"
)]
#[expect(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "legacy macro completeness builder predating complexity ratchet"
)]
pub(super) fn compute_macro_data_completeness(
    fred_macro: &[FredSeriesSummary],
    treasury_daily: &[FredSeriesSummary],
    cftc_macro_cot: &[CftcCotStats],
    has_copper_gold: bool,
    cross_venue_markets: &[CrossVenueMacroMarket],
    implied_fed_path: &[ImpliedFedMeetingPath],
    macro_news_velocity: Option<&MacroNewsVelocityStats>,
    errors: &[SourceErrorRecord],
    persisted_degraded: &[DegradedSource],
    fred_configured: bool,
    today: NaiveDate,
) -> MacroDataCompleteness {
    let mut present_feeds = Vec::new();
    let mut degraded_feeds = Vec::new();
    let mut missing_core_series = Vec::new();
    let mut stale_series = Vec::new();

    const EXPECTED_CORE_SERIES: &[&str] = &[
        "BAMLH0A0HYM2",
        "BAMLC0A0CM",
        "T10Y2Y",
        "T10Y3M",
        "DFII10",
        "SOFR",
        "IORB",
        "T5YIFR",
        "NFCI",
        "VIXCLS",
        "VIX3M",
        "ICSA",
        "CCSA",
        "SAHMREALTIME",
        "WALCL",
        "RRPONTSYD",
        "WTREGEN",
        "DERIVED_NET_LIQUIDITY",
        "DERIVED_HY_IG_SPREAD",
        "DERIVED_SOFR_IORB_BPS",
        "DERIVED_VIX_VIX3M_RATIO",
    ];

    let present_ids: HashSet<&str> = fred_macro.iter().map(|s| s.series_id.as_str()).collect();
    for id in EXPECTED_CORE_SERIES {
        if !present_ids.contains(id) {
            missing_core_series.push((*id).to_string());
        }
    }
    for s in fred_macro.iter().chain(treasury_daily.iter()) {
        if let Ok(obs) = NaiveDate::parse_from_str(s.observation_date.trim(), "%Y-%m-%d") {
            let age = (today - obs).num_days();
            if age > fred_series_max_age_days(&s.series_id) {
                stale_series.push(format!(
                    "{} ({}, {}d old)",
                    s.series_id, s.observation_date, age
                ));
            }
        }
    }

    if !fred_macro.is_empty() {
        let non_vix = fred_macro.iter().any(|s| {
            !matches!(
                s.series_id.as_str(),
                "VIXCLS" | "VIX3M" | "DERIVED_VIX_VIX3M_RATIO"
            )
        });
        if non_vix {
            present_feeds.push("fred_macro".to_string());
        }
        if present_ids.contains("VIXCLS") {
            present_feeds.push("cboe_vix".to_string());
        }
    }
    if !fred_configured {
        degraded_feeds.push("fred_api_key_inactive".to_string());
    }
    if !treasury_daily.is_empty() {
        present_feeds.push("treasury_daily".to_string());
    } else {
        degraded_feeds.push("treasury_daily_missing".to_string());
    }

    let ok_cot = cftc_macro_cot
        .iter()
        .filter(|c| c.status == MetricStatus::Ok)
        .count();
    let thin_or_missing_cot = cftc_macro_cot.len().saturating_sub(ok_cot);
    if !cftc_macro_cot.is_empty() {
        present_feeds.push("cftc_macro_cot".to_string());
    } else {
        degraded_feeds.push("cftc_macro_cot_missing".to_string());
    }
    if thin_or_missing_cot > 0 {
        degraded_feeds.push(format!(
            "cftc_macro_cot_degraded ({thin_or_missing_cot}/{} non-ok)",
            cftc_macro_cot.len()
        ));
    }
    for c in cftc_macro_cot {
        if let Some(as_of) = c.as_of.as_deref()
            && let Ok(obs) = NaiveDate::parse_from_str(as_of.trim(), "%Y-%m-%d")
        {
            let age = (today - obs).num_days();
            if age > COT_MAX_AGE_DAYS {
                stale_series.push(format!("COT:{} ({}, {}d old)", c.contract_code, as_of, age));
            }
        }
    }
    if !has_copper_gold && !cftc_macro_cot.is_empty() {
        degraded_feeds.push("copper_gold_missing".to_string());
    }

    if !cross_venue_markets.is_empty() || !implied_fed_path.is_empty() {
        present_feeds.push("prediction_markets".to_string());
    } else {
        degraded_feeds.push("prediction_markets_empty".to_string());
    }

    match macro_news_velocity {
        Some(nv) if nv.status == MetricStatus::Ok => present_feeds.push("macro_news".to_string()),
        Some(nv) => {
            present_feeds.push("macro_news".to_string());
            degraded_feeds.push(format!("macro_news_velocity_{:?}", nv.status).to_lowercase());
        }
        None => degraded_feeds.push("macro_news_missing".to_string()),
    }

    let mut failed_sources: HashSet<&str> = errors
        .iter()
        .map(|e| e.source.split(':').next().unwrap_or(&e.source))
        .collect();
    for ds in persisted_degraded {
        failed_sources.insert(ds.source_name.as_str());
    }
    let uncovered_feed_degradations = degraded_feeds
        .iter()
        .filter(|feed| {
            let covered = if *feed == "fred_api_key_inactive" {
                failed_sources.contains("fred")
            } else if *feed == "treasury_daily_missing" {
                failed_sources.contains("treasury")
            } else if feed.starts_with("cftc_macro_cot_") || *feed == "copper_gold_missing" {
                failed_sources.contains("cftc_cot") || failed_sources.contains("cftc_detailed")
            } else if *feed == "prediction_markets_empty" {
                failed_sources.contains("polymarket") || failed_sources.contains("kalshi")
            } else if feed.starts_with("macro_news_") {
                failed_sources.contains("google_news") || failed_sources.contains("seeking_alpha")
            } else {
                false
            };
            !covered
        })
        .count();

    for ds in persisted_degraded {
        degraded_feeds.push(format!(
            "source_degraded:{}:{}",
            ds.source_name,
            ds.failure_kind.as_str()
        ));
    }

    let has_core_labor = ["ICSA", "CCSA", "SAHMREALTIME"]
        .iter()
        .any(|id| present_ids.contains(id));
    let has_core_credit_or_curve = ["BAMLH0A0HYM2", "BAMLC0A0CM", "T10Y2Y", "T10Y3M", "DFII10"]
        .iter()
        .any(|id| present_ids.contains(id));
    let real_economy_data_available = has_core_labor || has_core_credit_or_curve;

    let total_errors_and_degraded = failed_sources.len() + uncovered_feed_degradations;

    let mut cap_reasons = Vec::new();
    let low_no_fred_or_cot = fred_macro.is_empty() && cftc_macro_cot.is_empty();
    let low = !fred_configured || !real_economy_data_available || total_errors_and_degraded >= 3;
    if low {
        if !fred_configured {
            cap_reasons.push(
                "FRED_API_KEY not configured (real-economy FRED series inactive)".to_string(),
            );
        }
        if low_no_fred_or_cot {
            cap_reasons
                .push("both FRED macro rates and CFTC COT positioning unavailable".to_string());
        } else if !real_economy_data_available {
            cap_reasons.push("core labor and credit/curve FRED series missing".to_string());
        }
        if total_errors_and_degraded >= 3 {
            cap_reasons.push(format!(
                "{total_errors_and_degraded} sync errors/degraded feeds (>= 3 threshold)"
            ));
        }
    }
    if !missing_core_series.is_empty() && !(low && low_no_fred_or_cot) {
        cap_reasons.push(format!(
            "{} core series missing ({})",
            missing_core_series.len(),
            missing_core_series
                .iter()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !stale_series.is_empty() {
        cap_reasons.push(format!("{} stale series", stale_series.len()));
    }
    if !degraded_feeds.is_empty() {
        cap_reasons.push(degraded_feeds.join("; "));
    }
    if !errors.is_empty() {
        cap_reasons.push(format!("{} upstream source error(s)", errors.len()));
    }

    let confidence_cap = if low {
        crate::stats::ConfidenceCap::Low
    } else if !missing_core_series.is_empty()
        || !stale_series.is_empty()
        || !degraded_feeds.is_empty()
        || !errors.is_empty()
    {
        crate::stats::ConfidenceCap::Moderate
    } else {
        crate::stats::ConfidenceCap::High
    };

    let mut missing_count = 0usize;
    let mut thin_count = 0usize;
    let mut suspect_count = 0usize;
    for c in cftc_macro_cot {
        match c.status {
            MetricStatus::Missing => missing_count += 1,
            MetricStatus::Thin => thin_count += 1,
            MetricStatus::Suspect => suspect_count += 1,
            MetricStatus::Ok => {}
        }
    }
    if let Some(nv) = macro_news_velocity {
        match nv.status {
            MetricStatus::Missing => missing_count += 1,
            MetricStatus::Thin => thin_count += 1,
            MetricStatus::Suspect => suspect_count += 1,
            MetricStatus::Ok => {}
        }
    }
    let readiness = if missing_count == 0
        && thin_count == 0
        && suspect_count == 0
        && errors.is_empty()
        && persisted_degraded.is_empty()
    {
        DataReadiness::Ready
    } else {
        DataReadiness::Partial
    };

    MacroDataCompleteness {
        confidence_cap,
        cap_reasons,
        present_feeds,
        missing_core_series,
        stale_series,
        degraded_feeds,
        real_economy_data_available,
        view_filtered: false,
        readiness,
        missing_count,
        thin_count,
        suspect_count,
    }
}

pub(super) fn optional_macro_historical_diff(
    window: MacroDiffWindow,
    today: NaiveDate,
    series_cache: &HashMap<String, Vec<MacroSeriesObservationRecord>>,
    cot_histories: &[(&str, &str, Vec<CftcCotRecord>)],
) -> MacroHistoricalDiff {
    let all_specs = fred::MACRO_FRED_SERIES.iter().copied().chain([
        DERIVED_NET_LIQUIDITY_SPEC,
        DERIVED_HY_IG_SPREAD_SPEC,
        DERIVED_SOFR_IORB_SPEC,
        DERIVED_VIX_VIX3M_SPEC,
        treasury::TREASURY_DAILY_TGA_SPEC,
        treasury::TREASURY_PUBLIC_DEBT_SPEC,
    ]);
    let mut series_histories = Vec::new();
    for spec in all_specs {
        if let Some(rows) = series_cache.get(spec.id)
            && !rows.is_empty()
        {
            series_histories.push((spec, rows.clone()));
        }
    }
    compute_macro_historical_diff(window, today, &series_histories, cot_histories)
}

pub(super) fn to_evidence_items(rows: Vec<TextEvidenceRecord>) -> Vec<EvidenceItem> {
    rows.into_iter()
        .map(|r| {
            let date = DateTime::from_timestamp(r.published_at, 0).map_or_else(
                || "unknown".to_string(),
                |dt| dt.format("%Y-%m-%d").to_string(),
            );
            EvidenceItem {
                date,
                source: r.source,
                text: clean_snippet(&r.title_or_text, 220),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::SourceFailureKind;
    use crate::stats::FedDominantOutcome;

    fn sample_fred(id: &str, today: NaiveDate) -> FredSeriesSummary {
        FredSeriesSummary {
            series_id: id.to_string(),
            label: id.to_string(),
            category: "Rates & Credit".to_string(),
            unit: "%".to_string(),
            observation_date: today.format("%Y-%m-%d").to_string(),
            latest_value: 2.0,
            ..Default::default()
        }
    }

    #[test]
    fn single_source_outage_is_not_double_counted_to_low() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        let fred_macro = vec![
            sample_fred("BAMLH0A0HYM2", today),
            sample_fred("ICSA", today),
        ];
        let treasury = vec![sample_fred("TREASURY_DAILY_TGA", today)];
        let cv_markets = vec![CrossVenueMacroMarket {
            category: "Recession".into(),
            title: "Recession?".into(),
            consensus_prob_pct: 20.0,
            spread_pp: None,
            polymarket_prob_pct: Some(20.0),
            kalshi_prob_pct: None,
            polymarket_volume_usd: Some(100_000.0),
            kalshi_notional_volume_usd: None,
            total_volume_usd: Some(100_000.0),
            end_date: Some("2027-12-31".into()),
            venues: vec!["polymarket".into()],
            urls: vec![],
            is_wide_spread: false,
        }];
        let fed_path = vec![ImpliedFedMeetingPath {
            meeting: "Jan 2027".into(),
            cut_prob_pct: 20.0,
            hold_prob_pct: 80.0,
            hike_prob_pct: 0.0,
            contract_count: 2,
            venues: vec!["polymarket".into()],
            dominant_outcome: FedDominantOutcome::Hold,
        }];
        let news = MacroNewsVelocityStats {
            status: MetricStatus::Ok,
            reason: None,
            sample_days: 30,
            total_clusters_3d: 5,
            theme_surges: vec![],
        };

        // Single CFTC outage: empty COT + missing copper/gold + persisted cftc_cot error = 1 fault -> moderate.
        let cftc_outage = compute_macro_data_completeness(
            &fred_macro,
            &treasury,
            &[],
            false,
            &cv_markets,
            &fed_path,
            Some(&news),
            &[SourceErrorRecord::new("cftc_cot:13874A", "timeout")],
            &[DegradedSource {
                source_name: "cftc_cot".into(),
                last_good_sync_utc: None,
                failure_kind: SourceFailureKind::Timeout,
            }],
            true,
            today,
        );
        assert_eq!(cftc_outage.confidence_cap, crate::stats::ConfidenceCap::Moderate);
        assert!(
            !cftc_outage
                .degraded_feeds
                .iter()
                .any(|f| f == "copper_gold_missing")
        );

        // Single Treasury outage: empty treasury_daily + persisted treasury failure = 1 fault -> moderate.
        let cot = vec![CftcCotStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some(today.format("%Y-%m-%d").to_string()),
            contract_code: "13874A".into(),
            market_name: "SPX".into(),
            open_interest_contracts: Some(1_000_000.0),
            noncomm_long_contracts: None,
            noncomm_short_contracts: None,
            noncomm_net_contracts: None,
            noncomm_net_pct_oi: Some(5.0),
            noncomm_net_4w_change_contracts: None,
            percentile_52w: Some(50.0),
            sample_weeks: 52,
            report_type: None,
            fast_money_label: None,
            slow_money_label: None,
            fast_money_net_contracts: None,
            fast_money_net_pct_oi: None,
            fast_money_percentile_52w: None,
            slow_money_net_contracts: None,
            slow_money_net_pct_oi: None,
            slow_money_percentile_52w: None,
            fast_vs_slow_divergence_pp: None,
            percentile_band: None,
            fast_slow_divergence_elevated: false,
        }];
        let treasury_outage = compute_macro_data_completeness(
            &fred_macro,
            &[],
            &cot,
            true,
            &cv_markets,
            &fed_path,
            Some(&news),
            &[],
            &[DegradedSource {
                source_name: "treasury".into(),
                last_good_sync_utc: None,
                failure_kind: SourceFailureKind::Timeout,
            }],
            true,
            today,
        );
        assert_eq!(treasury_outage.confidence_cap, crate::stats::ConfidenceCap::Moderate);
    }
}
