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

use super::super::{EvidenceItem, FredSeriesSummary, MacroDataCompleteness};

#[expect(
    clippy::too_many_arguments,
    reason = "gathers every macro feed status into a deterministic completeness block"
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
    if !has_copper_gold {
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

    let mut cap_reasons = Vec::new();
    let low = fred_macro.is_empty() && cftc_macro_cot.is_empty();
    if low {
        cap_reasons.push("both FRED macro rates and CFTC COT positioning unavailable".to_string());
    } else {
        if !missing_core_series.is_empty() {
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
    }

    let confidence_cap = if low {
        "low"
    } else if !missing_core_series.is_empty()
        || !stale_series.is_empty()
        || !degraded_feeds.is_empty()
        || !errors.is_empty()
    {
        "moderate"
    } else {
        "high"
    }
    .to_string();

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
    let readiness =
        if missing_count == 0 && thin_count == 0 && suspect_count == 0 && errors.is_empty() {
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
