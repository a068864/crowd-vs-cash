use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};

use crate::db::repo::prediction_market_url;
use crate::service::MacroRegimeReport;
use crate::stats::{
    CONFLICTING_MACRO_TRANSMISSION_SIGNALS, CompactTable, ConfidenceCap, CopperGoldStance,
    MacroCatalystDate, MacroHistoricalDiff, MetricStatus, SahmLaborDecomposition, SahmLaborStatus,
    TransmissionStageState, fred_level_band_anchor_for_value,
    has_conflicting_macro_transmission_signals, is_fomc_meeting_past, round1,
};

use super::{MCP_UNTRUSTED_TEXT_BOUNDARY, MacroSectionArg, push_common_active_warnings};

pub(super) const FRED_SERIES_COLUMNS: &[&str] = &[
    "id", "obs_date", "val", "unit", "chg_4w", "pctl_52w", "band",
];
pub(super) const HIST_FRED_DIFF_COLUMNS: &[&str] = &[
    "id",
    "unit",
    "prior_date",
    "prior_val",
    "latest_date",
    "latest_val",
    "delta",
];
pub(super) const HIST_COT_DIFF_COLUMNS: &[&str] = &[
    "code",
    "market",
    "prior_date",
    "latest_date",
    "net_chg",
    "net_pct_oi_chg_pp",
];
pub(super) const MACRO_WIRE_LITERALS: &[&str] = &[
    CONFLICTING_MACRO_TRANSMISSION_SIGNALS,
    "daily",
    "weekly_fallback",
    "missing",
    "draining",
    "expanding",
    "flat",
    "funding_pressure",
    "recession_trigger_active",
    "watch_cooling",
    "tighter_than_avg",
    "very_restrictive",
    "unanchored_upside",
    "normal_contango",
    "steep_contango",
    "fred",
    "fomc_schedule",
    "estimated_schedule",
];

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct McpMacroSynthesis {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) extreme_flags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) divergence_flags: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct McpMacroHistoricalDiff {
    pub(super) window: String,
    pub(super) target_date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) fred_changes: Option<CompactTable>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) cot_changes: Option<CompactTable>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct McpMacroRegime {
    pub(super) as_of_utc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) cache_age_hours: Option<f64>,
    pub(super) is_stale: bool,
    pub(super) confidence_cap: ConfidenceCap,
    pub(super) real_economy_data_available: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) cap_reasons: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) missing_core_series: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) stale_series: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) degraded_feeds: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) estimated_metrics: Vec<String>,
    pub(super) view_filtered: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) allowed_verdicts: Vec<String>,
    pub(super) quant_prior_regime: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) active_warnings: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) falsification_anchors: Vec<String>,
    pub(super) synthesis: McpMacroSynthesis,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) labor_decomposition: Option<SahmLaborDecomposition>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) transmission_states: Option<McpTransmissionStates>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) plumbing_summary: Option<McpPlumbingSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) copper_gold: Option<McpCopperGoldSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) news_velocity_status: Option<MetricStatus>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) cot_structural_caveats: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) expired_or_stale_contracts: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) fred_series: Option<CompactTable>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) cot_positioning: Vec<McpCotRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) odds: Option<McpMacroOdds>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) upcoming_catalysts: Vec<MacroCatalystDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) historical_diff: Option<McpMacroHistoricalDiff>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) trust_boundary: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) macro_headlines: Vec<crate::service::EvidenceItem>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct McpCopperGoldSummary {
    pub(super) stance: CopperGoldStance,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) positioning_spread_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) copper_net_pct_oi: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) gold_net_pct_oi: Option<f64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct McpPlumbingSummary {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) rrp_buffer_depleted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) net_liquidity_4w_band: Option<String>,
    pub(super) tga_cadence: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct McpTransmissionStates {
    pub(super) policy_and_rates: TransmissionStageState,
    pub(super) credit_and_plumbing: TransmissionStageState,
    pub(super) labor_demand: TransmissionStageState,
    pub(super) market_pricing_vs_data: TransmissionStageState,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct McpCotRow {
    pub(super) contract_code: String,
    pub(super) market_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) net_pct_oi: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pctl_52w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) fast_vs_slow_pp: Option<f64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct McpMacroOdds {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) implied_fed_path: Vec<McpFedPathRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) cross_venue_markets: Vec<McpCrossVenueRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) contracts: Vec<McpMacroContractId>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct McpFedPathRow {
    pub(super) meeting: String,
    pub(super) cut_pct: f64,
    pub(super) hold_pct: f64,
    pub(super) hike_pct: f64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct McpCrossVenueRow {
    pub(super) category: String,
    pub(super) title: String,
    pub(super) consensus_prob_pct: f64,
    pub(super) venue_count: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) spread_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) end_date: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) urls: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct McpMacroContractId {
    pub(super) venue: String,
    pub(super) contract_id: String,
    pub(super) title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) yes_prob_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) end_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) url: Option<String>,
}

struct MacroSignals {
    plumbing_summary: Option<McpPlumbingSummary>,
    net_liquidity_4w_band: Option<String>,
    rrp_buffer_depleted: Option<bool>,
    sofr_iorb_funding_pressure: bool,
    vix_fear: bool,
    falsification_anchors: Vec<String>,
}

fn extract_macro_signals(report: &MacroRegimeReport, want_fred: bool) -> MacroSignals {
    let rrp_buffer_depleted = report
        .fred_macro
        .iter()
        .find(|s| s.series_id == "RRPONTSYD")
        .filter(|s| s.latest_value.is_finite())
        .map(|s| s.latest_value < 100.0);
    let net_liquidity_4w_band = report
        .fred_macro
        .iter()
        .find(|s| s.series_id == "DERIVED_NET_LIQUIDITY")
        .and_then(|s| s.change_4w)
        .filter(|d| d.is_finite())
        .map(|d| {
            if d <= -150.0 {
                "draining"
            } else if d >= 150.0 {
                "expanding"
            } else {
                "flat"
            }
            .to_string()
        });
    let sofr_iorb_funding_pressure = report.fred_macro.iter().any(|s| {
        s.series_id == "DERIVED_SOFR_IORB_BPS"
            && (s.level_band.as_deref() == Some("funding_pressure")
                || (s.latest_value.is_finite() && s.latest_value >= 10.0))
    });
    let vix_backwardation = report.fred_macro.iter().any(|s| {
        s.series_id == "DERIVED_VIX_VIX3M_RATIO"
            && (s.level_band.as_deref() == Some("backwardation")
                || (s.latest_value.is_finite() && s.latest_value >= 1.00))
    });
    let vix_elevated = report.fred_macro.iter().any(|s| {
        s.series_id == "VIXCLS"
            && (matches!(s.level_band.as_deref(), Some("elevated" | "panic"))
                || (s.latest_value.is_finite() && s.latest_value > 20.0))
    });

    let plumbing_summary = want_fred.then(|| {
        let tga_cadence = if report
            .treasury_daily
            .iter()
            .any(|s| s.series_id == "TREASURY_DAILY_TGA")
        {
            "daily"
        } else if report.fred_macro.iter().any(|s| s.series_id == "WTREGEN") {
            "weekly_fallback"
        } else {
            "missing"
        }
        .to_string();
        McpPlumbingSummary {
            rrp_buffer_depleted,
            net_liquidity_4w_band: net_liquidity_4w_band.clone(),
            tga_cadence,
        }
    });

    let layoff_confirmed = report.macro_diagnostics.as_ref().is_some_and(|d| {
        d.labor_decomposition.status == SahmLaborStatus::SahmActiveLayoffConfirmed
    });
    let mut anchor_seen = BTreeSet::new();
    let mut falsification_anchors = Vec::new();
    for row in &report.fred_macro {
        let anchor = if layoff_confirmed
            && row.series_id == "ICSA"
            && row.latest_value.is_finite()
            && row.latest_value >= 275_000.0
            && row.latest_value <= 300_000.0
        {
            Some("ICSA<275000")
        } else {
            fred_level_band_anchor_for_value(&row.series_id, row.latest_value)
        };
        if let Some(a) = anchor
            && anchor_seen.insert(a)
        {
            falsification_anchors.push(a.to_string());
        }
        if falsification_anchors.len() >= 7 {
            break;
        }
    }

    MacroSignals {
        plumbing_summary,
        net_liquidity_4w_band,
        rrp_buffer_depleted,
        sofr_iorb_funding_pressure,
        vix_fear: vix_backwardation || vix_elevated,
        falsification_anchors,
    }
}

fn project_fred_series_table(
    fred_macro: Vec<crate::service::FredSeriesSummary>,
    treasury_daily: Vec<crate::service::FredSeriesSummary>,
    want_fred: bool,
    is_summary: bool,
) -> Option<CompactTable> {
    const KEY_SUMMARY_SERIES: &[&str] = &[
        "BAMLH0A0HYM2",
        "T10Y2Y",
        "T10Y3M",
        "DFII10",
        "T5YIFR",
        "NFCI",
        "SAHMREALTIME",
        "ICSA",
        "CCSA",
        "VIXCLS",
        "DERIVED_NET_LIQUIDITY",
        "TREASURY_DAILY_TGA",
    ];
    if !want_fred {
        return None;
    }
    let rows: Vec<Vec<Value>> = fred_macro
        .into_iter()
        .chain(treasury_daily)
        .filter(|s| !is_summary || KEY_SUMMARY_SERIES.contains(&s.series_id.as_str()))
        .map(|s| {
            vec![
                json!(s.series_id),
                json!(s.observation_date),
                json!(s.latest_value),
                json!(s.unit),
                json!(s.change_4w),
                json!(s.percentile_52w),
                json!(s.level_band),
            ]
        })
        .collect();
    (!rows.is_empty()).then(|| CompactTable::new(FRED_SERIES_COLUMNS, rows))
}

fn project_cot_positioning(
    cftc_macro_cot: Vec<crate::stats::CftcCotStats>,
    want_cot: bool,
    is_summary: bool,
) -> Vec<McpCotRow> {
    if !want_cot {
        return Vec::new();
    }
    let mut rows: Vec<McpCotRow> = cftc_macro_cot
        .into_iter()
        .map(|c| McpCotRow {
            contract_code: c.contract_code,
            market_name: c.market_name,
            as_of: c.as_of,
            net_pct_oi: c.noncomm_net_pct_oi,
            pctl_52w: c.percentile_52w,
            fast_vs_slow_pp: c.fast_vs_slow_divergence_pp,
        })
        .collect();
    if is_summary {
        rows.sort_by(|a, b| {
            let da = a
                .pctl_52w
                .filter(|p| p.is_finite())
                .map_or(0.0, |p| (p - 50.0).abs());
            let db = b
                .pctl_52w
                .filter(|p| p.is_finite())
                .map_or(0.0, |p| (p - 50.0).abs());
            db.total_cmp(&da)
        });
        rows.truncate(5);
    }
    rows
}

fn project_macro_odds(
    report: &mut MacroRegimeReport,
    want_odds: bool,
    is_summary: bool,
    expired_or_stale_contracts: &mut Vec<String>,
) -> Option<McpMacroOdds> {
    let as_of_date = report.as_of_date();
    let polymarket_macro = std::mem::take(&mut report.polymarket_macro);
    let kalshi_macro = std::mem::take(&mut report.kalshi_macro);
    let implied_fed_path = std::mem::take(&mut report.implied_fed_path);
    let cross_venue_markets = std::mem::take(&mut report.cross_venue_markets);
    let mut expired_set: BTreeSet<String> = expired_or_stale_contracts.iter().cloned().collect();
    let row_limit = if is_summary { 4 } else { 12 };

    let mut active_contracts = Vec::new();
    for m in polymarket_macro.into_iter().chain(kalshi_macro) {
        if let Some(today) = as_of_date
            && MacroRegimeReport::is_date_before(m.end_date.as_deref(), today)
        {
            let msg = format!(
                "expired contract '{}' ({}, end_date {} < as_of {})",
                m.title,
                m.external_id,
                m.end_date
                    .as_deref()
                    .and_then(|d| d.get(..10))
                    .unwrap_or(""),
                today
            );
            if expired_set.insert(msg.clone()) {
                expired_or_stale_contracts.push(msg);
            }
            continue;
        }
        if want_odds && active_contracts.len() < row_limit {
            let url = prediction_market_url(&m.venue, &m.external_id, m.url.as_deref());
            active_contracts.push(McpMacroContractId {
                venue: crate::cli_format::display_venue(&m.venue).to_string(),
                contract_id: m.external_id,
                title: m.title,
                yes_prob_pct: m.yes_prob.map(|p| round1(p * 100.0)),
                end_date: m
                    .end_date
                    .as_deref()
                    .and_then(|d| d.get(..10))
                    .map(String::from),
                url,
            });
        }
    }

    let mut active_fed_path = Vec::new();
    for m in implied_fed_path {
        if let Some(today) = as_of_date
            && is_fomc_meeting_past(&m.meeting, today)
        {
            let msg = format!(
                "expired implied_fed_path meeting '{}' (before {today})",
                m.meeting
            );
            if !expired_or_stale_contracts
                .iter()
                .any(|e| e.contains(&m.meeting))
                && expired_set.insert(msg.clone())
            {
                expired_or_stale_contracts.push(msg);
            }
            continue;
        }
        if want_odds && active_fed_path.len() < row_limit {
            active_fed_path.push(McpFedPathRow {
                meeting: m.meeting,
                cut_pct: m.cut_prob_pct,
                hold_pct: m.hold_prob_pct,
                hike_pct: m.hike_prob_pct,
            });
        }
    }

    let mut active_cross_venue = Vec::new();
    for m in cross_venue_markets {
        if let Some(today) = as_of_date
            && MacroRegimeReport::is_date_before(m.end_date.as_deref(), today)
        {
            let msg = format!(
                "expired cross-venue contract '{}' (end_date {} < as_of {today})",
                m.title,
                m.end_date
                    .as_deref()
                    .and_then(|d| d.get(..10))
                    .unwrap_or(""),
            );
            if expired_set.insert(msg.clone()) {
                expired_or_stale_contracts.push(msg);
            }
            continue;
        }
        if want_odds && active_cross_venue.len() < row_limit {
            let venue_count = u8::try_from(m.venues.len()).unwrap_or(u8::MAX);
            active_cross_venue.push(McpCrossVenueRow {
                category: m.category,
                title: m.title,
                consensus_prob_pct: m.consensus_prob_pct,
                venue_count,
                spread_pp: m.spread_pp,
                end_date: m
                    .end_date
                    .as_deref()
                    .and_then(|d| d.get(..10))
                    .map(String::from),
                urls: m.urls,
            });
        }
    }

    (want_odds
        && (!active_fed_path.is_empty()
            || !active_cross_venue.is_empty()
            || !active_contracts.is_empty()))
    .then_some(McpMacroOdds {
        implied_fed_path: active_fed_path,
        cross_venue_markets: active_cross_venue,
        contracts: active_contracts,
    })
}

fn collect_macro_estimated_metrics(
    fred_series: Option<&CompactTable>,
    historical_diff: Option<&McpMacroHistoricalDiff>,
    odds: Option<&McpMacroOdds>,
    upcoming_catalysts: &[MacroCatalystDate],
) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut push_unique = |item: String| {
        if seen.insert(item.clone()) {
            out.push(item);
        }
    };
    if let Some(table) = fred_series {
        for row in &table.rows {
            if let Some(id) = row.first().and_then(Value::as_str)
                && id.starts_with("DERIVED_")
            {
                push_unique(id.to_string());
            }
        }
    }
    if let Some(fred_changes) = historical_diff.and_then(|d| d.fred_changes.as_ref()) {
        for row in &fred_changes.rows {
            if let Some(id) = row.first().and_then(Value::as_str)
                && id.starts_with("DERIVED_")
            {
                push_unique(id.to_string());
            }
        }
    }
    if odds.is_some_and(|o| !o.implied_fed_path.is_empty()) {
        push_unique("implied_fed_path".to_string());
    }
    for catalyst in upcoming_catalysts {
        if catalyst.is_estimated {
            push_unique(format!("upcoming_catalysts:{}", catalyst.event));
        }
    }
    out
}

pub(super) fn project_mcp_macro(
    mut report: MacroRegimeReport,
    cache_age_hours: Option<f64>,
    is_stale: bool,
    section: MacroSectionArg,
) -> McpMacroRegime {
    let is_summary = section == MacroSectionArg::Summary;
    let is_all = section == MacroSectionArg::All;
    let want_fred = is_all || is_summary || section == MacroSectionArg::Fred;
    let want_cot = is_all || is_summary || section == MacroSectionArg::Cot;
    let want_odds = is_all || is_summary || section == MacroSectionArg::Odds;
    let want_news = is_all || is_summary || section == MacroSectionArg::News;

    let signals = extract_macro_signals(&report, want_fred);

    let conflicting_signals = has_conflicting_macro_transmission_signals(
        report
            .macro_diagnostics
            .as_ref()
            .map_or(SahmLaborStatus::Unavailable, |d| {
                d.labor_decomposition.status
            }),
        report
            .macro_diagnostics
            .as_ref()
            .map(|d| &d.transmission_chain),
        &report.synthesis.divergence_flags,
    );
    report
        .data_completeness
        .apply_conflict_cap(conflicting_signals);

    let (
        labor_decomposition,
        transmission_states,
        cot_structural_caveats,
        mut expired_or_stale_contracts,
    ) = match report.macro_diagnostics.take() {
        Some(diag) => (
            Some(diag.labor_decomposition),
            Some(McpTransmissionStates {
                policy_and_rates: diag.transmission_chain.policy_and_rates.state,
                credit_and_plumbing: diag.transmission_chain.credit_and_plumbing.state,
                labor_demand: diag.transmission_chain.labor_demand.state,
                market_pricing_vs_data: diag.transmission_chain.market_pricing_vs_data.state,
            }),
            diag.cot_structural_caveats,
            diag.expired_or_stale_contracts,
        ),
        None => (None, None, Vec::new(), Vec::new()),
    };

    let odds = project_macro_odds(
        &mut report,
        want_odds,
        is_summary,
        &mut expired_or_stale_contracts,
    );
    let fred_series = project_fred_series_table(
        report.fred_macro,
        report.treasury_daily,
        want_fred,
        is_summary,
    );
    let cot_positioning = project_cot_positioning(report.cftc_macro_cot, want_cot, is_summary);

    let mut macro_headlines = if want_news {
        report.macro_headlines
    } else {
        Vec::new()
    };
    macro_headlines.truncate(if is_summary { 5 } else { 12 });

    let full_copper_gold = report.copper_gold.map(|cg| McpCopperGoldSummary {
        stance: cg.stance,
        positioning_spread_pp: cg.positioning_spread_pp,
        copper_net_pct_oi: cg.copper_net_pct_oi,
        gold_net_pct_oi: cg.gold_net_pct_oi,
    });
    let news_velocity_status = want_news
        .then(|| report.macro_news_velocity.map(|nv| nv.status))
        .flatten();

    let labor_status = labor_decomposition
        .as_ref()
        .map_or(SahmLaborStatus::Unavailable, |l| l.status);
    let allowed_verdicts = match labor_status {
        SahmLaborStatus::SahmActiveLayoffConfirmed => {
            vec!["Layoff-Confirmed Cooling".to_string()]
        }
        _ => vec![
            "Mechanical Rule Confounder (Supply vs. Demand)".to_string(),
            "Benign Expansion vs. Market Scare".to_string(),
            "Policy-Error Repricing".to_string(),
            "Late-Cycle Plumbing Strain".to_string(),
            "Mixed Mid-Range".to_string(),
        ],
    };

    let synthesis = McpMacroSynthesis {
        extreme_flags: report.synthesis.extreme_flags,
        divergence_flags: report.synthesis.divergence_flags,
    };
    let quant_prior_regime = compute_quant_prior_regime(&MacroPriorInputs {
        labor_status,
        real_economy_data_available: report.data_completeness.real_economy_data_available,
        transmission_states: transmission_states.as_ref(),
        rrp_buffer_depleted: signals.rrp_buffer_depleted,
        net_liquidity_4w_band: signals.net_liquidity_4w_band.as_deref(),
        sofr_iorb_funding_pressure: signals.sofr_iorb_funding_pressure,
        vix_fear: signals.vix_fear,
        copper_gold: full_copper_gold.as_ref(),
    });
    let copper_gold = if want_cot { full_copper_gold } else { None };
    let confidence_cap = report.data_completeness.confidence_cap;
    let cap_reasons = report.data_completeness.cap_reasons;

    let historical_diff = report.historical_diff.map(project_historical_diff);
    let upcoming_catalysts: Vec<MacroCatalystDate> = if section == MacroSectionArg::Flags {
        Vec::new()
    } else {
        report.upcoming_catalysts.into_iter().take(4).collect()
    };
    let estimated_metrics = collect_macro_estimated_metrics(
        fred_series.as_ref(),
        historical_diff.as_ref(),
        odds.as_ref(),
        &upcoming_catalysts,
    );
    let active_warnings = build_macro_active_warnings(
        confidence_cap,
        is_stale,
        cache_age_hours,
        &report.data_completeness.degraded_feeds,
        conflicting_signals,
    );

    McpMacroRegime {
        as_of_utc: report.as_of_utc,
        cache_age_hours,
        is_stale,
        confidence_cap,
        real_economy_data_available: report.data_completeness.real_economy_data_available,
        cap_reasons,
        missing_core_series: report.data_completeness.missing_core_series,
        stale_series: report.data_completeness.stale_series,
        degraded_feeds: report.data_completeness.degraded_feeds,
        estimated_metrics,
        view_filtered: report.data_completeness.view_filtered || !is_all,
        allowed_verdicts,
        quant_prior_regime,
        active_warnings,
        falsification_anchors: signals.falsification_anchors,
        synthesis,
        labor_decomposition,
        transmission_states,
        plumbing_summary: signals.plumbing_summary,
        copper_gold,
        news_velocity_status,
        cot_structural_caveats,
        expired_or_stale_contracts,
        fred_series,
        cot_positioning,
        odds,
        upcoming_catalysts,
        historical_diff,
        trust_boundary: (!macro_headlines.is_empty())
            .then(|| MCP_UNTRUSTED_TEXT_BOUNDARY.to_string()),
        macro_headlines,
    }
}

struct MacroPriorInputs<'a> {
    labor_status: SahmLaborStatus,
    real_economy_data_available: bool,
    transmission_states: Option<&'a McpTransmissionStates>,
    rrp_buffer_depleted: Option<bool>,
    net_liquidity_4w_band: Option<&'a str>,
    sofr_iorb_funding_pressure: bool,
    vix_fear: bool,
    copper_gold: Option<&'a McpCopperGoldSummary>,
}

fn compute_quant_prior_regime(input: &MacroPriorInputs<'_>) -> String {
    if input.labor_status == SahmLaborStatus::SahmActiveLayoffConfirmed {
        return "Layoff-Confirmed Cooling".to_string();
    }
    if !input.real_economy_data_available {
        return "Mixed Mid-Range".to_string();
    }
    if input.labor_status == SahmLaborStatus::SahmActiveUnconfirmedByLayoffs {
        return "Mechanical Rule Confounder (Supply vs. Demand)".to_string();
    }

    let policy_state = input
        .transmission_states
        .map_or(TransmissionStageState::Unavailable, |t| t.policy_and_rates);
    let credit_state = input
        .transmission_states
        .map_or(TransmissionStageState::Unavailable, |t| {
            t.credit_and_plumbing
        });
    let market_state = input
        .transmission_states
        .map_or(TransmissionStageState::Unavailable, |t| {
            t.market_pricing_vs_data
        });

    if credit_state == TransmissionStageState::Stressed
        || (credit_state == TransmissionStageState::Tightening
            && (input.rrp_buffer_depleted == Some(true)
                || input.net_liquidity_4w_band == Some("draining")
                || input.sofr_iorb_funding_pressure))
    {
        return "Late-Cycle Plumbing Strain".to_string();
    }

    if matches!(
        policy_state,
        TransmissionStageState::Restrictive
            | TransmissionStageState::Inverted
            | TransmissionStageState::InvertedAndRestrictive
    ) && (market_state == TransmissionStageState::Divergent
        || matches!(
            input.labor_status,
            SahmLaborStatus::LowHireLowFireFreeze | SahmLaborStatus::CoolingWatch
        ))
    {
        return "Policy-Error Repricing".to_string();
    }

    if input.labor_status == SahmLaborStatus::BenignExpansion
        && credit_state == TransmissionStageState::Benign
        && (market_state == TransmissionStageState::Divergent
            || input.vix_fear
            || input
                .copper_gold
                .is_some_and(|cg| cg.stance == CopperGoldStance::FearFavored))
    {
        return "Benign Expansion vs. Market Scare".to_string();
    }

    "Mixed Mid-Range".to_string()
}

fn project_historical_diff(diff: MacroHistoricalDiff) -> McpMacroHistoricalDiff {
    let fred_rows: Vec<Vec<Value>> = diff
        .fred_changes
        .into_iter()
        .map(|f| {
            vec![
                json!(f.series_id),
                json!(f.unit),
                json!(f.prior_date),
                json!(f.prior_value),
                json!(f.latest_date),
                json!(f.latest_value),
                json!(f.delta),
            ]
        })
        .collect();
    let fred_changes =
        (!fred_rows.is_empty()).then(|| CompactTable::new(HIST_FRED_DIFF_COLUMNS, fred_rows));

    let cot_rows: Vec<Vec<Value>> = diff
        .cot_changes
        .into_iter()
        .map(|c| {
            vec![
                json!(c.contract_code),
                json!(c.market_name),
                json!(c.prior_date),
                json!(c.latest_date),
                json!(c.net_contracts_delta),
                json!(c.net_pct_oi_delta_pp),
            ]
        })
        .collect();
    let cot_changes =
        (!cot_rows.is_empty()).then(|| CompactTable::new(HIST_COT_DIFF_COLUMNS, cot_rows));

    McpMacroHistoricalDiff {
        window: diff.window,
        target_date: diff.target_date,
        fred_changes,
        cot_changes,
    }
}

fn build_macro_active_warnings(
    confidence_cap: ConfidenceCap,
    is_stale: bool,
    cache_age_hours: Option<f64>,
    degraded_feeds: &[String],
    conflicting_signals: bool,
) -> Vec<String> {
    let mut items = Vec::new();
    push_common_active_warnings(&mut items, confidence_cap, is_stale, cache_age_hours);
    if conflicting_signals {
        items.push(CONFLICTING_MACRO_TRANSMISSION_SIGNALS.to_string());
    }
    if !degraded_feeds.is_empty() {
        items.push(format!("degraded_feeds={}", degraded_feeds.join(",")));
    }
    items
}
