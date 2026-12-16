use std::collections::BTreeSet;

use chrono::NaiveDate;
use serde::Serialize;
use serde_json::{Value, json};

use crate::db::repo::prediction_market_url;
use crate::service::MacroRegimeReport;
use crate::stats::{
    CompactTable, MacroCatalystDate, MacroHistoricalDiff, SahmLaborDecomposition,
    fred_level_band_anchors, is_fomc_meeting_past, round1,
};

use super::{MCP_UNTRUSTED_TEXT_BOUNDARY, MacroSectionArg, enum_snake, is_false};

#[derive(Debug, Serialize)]
pub(super) struct McpMacroSynthesis {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) extreme_flags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) divergence_flags: Vec<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct McpMacroHistoricalDiff {
    pub(super) window: String,
    pub(super) target_date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) fred_changes: Option<CompactTable>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) cot_changes: Option<CompactTable>,
}

#[derive(Debug, Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "flat MCP wire payload preserving existing schema fields"
)]
pub(super) struct McpMacroRegime {
    pub(super) as_of_utc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) cache_age_hours: Option<f64>,
    pub(super) is_stale: bool,
    pub(super) confidence_cap: String,
    pub(super) real_economy_data_available: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) cap_reasons: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) missing_core_series: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) stale_series: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) degraded_feeds: Vec<String>,
    pub(super) view_filtered: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) allowed_verdicts: Vec<String>,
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
    pub(super) news_velocity_status: Option<String>,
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
    #[serde(skip_serializing_if = "is_false")]
    pub(super) truncated: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) truncated_fields: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) trust_boundary: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) macro_headlines: Vec<crate::service::EvidenceItem>,
}

#[derive(Debug, Serialize)]
pub(super) struct McpCopperGoldSummary {
    pub(super) stance: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) positioning_spread_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) copper_net_pct_oi: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) gold_net_pct_oi: Option<f64>,
}

#[derive(Debug, Serialize)]
pub(super) struct McpPlumbingSummary {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) rrp_buffer_depleted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) net_liquidity_4w_band: Option<String>,
    pub(super) tga_cadence: String,
}

#[derive(Debug, Serialize)]
pub(super) struct McpTransmissionStates {
    pub(super) policy_and_rates: String,
    pub(super) credit_and_plumbing: String,
    pub(super) labor_demand: String,
    pub(super) market_pricing_vs_data: String,
}

#[derive(Debug, Serialize)]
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

#[derive(Debug, Serialize)]
pub(super) struct McpMacroOdds {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) implied_fed_path: Vec<McpFedPathRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) cross_venue_markets: Vec<McpCrossVenueRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) contracts: Vec<McpMacroContractId>,
}

#[derive(Debug, Serialize)]
pub(super) struct McpFedPathRow {
    pub(super) meeting: String,
    pub(super) cut_pct: f64,
    pub(super) hold_pct: f64,
    pub(super) hike_pct: f64,
}

#[derive(Debug, Serialize)]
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

#[derive(Debug, Serialize)]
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

fn parse_iso_date_prefix(raw: &str) -> Option<NaiveDate> {
    raw.get(..10)
        .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
}

fn is_date_expired(end_date: Option<&str>, today: NaiveDate) -> bool {
    end_date
        .and_then(parse_iso_date_prefix)
        .is_some_and(|d| d < today)
}

pub(super) fn project_mcp_macro(
    report: MacroRegimeReport,
    cache_age_hours: Option<f64>,
    is_stale: bool,
    section: MacroSectionArg,
) -> McpMacroRegime {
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
    ];

    let is_summary = section == MacroSectionArg::Summary;
    let is_all = section == MacroSectionArg::All;
    let want_fred = is_all || is_summary || section == MacroSectionArg::Fred;
    let want_cot = is_all || is_summary || section == MacroSectionArg::Cot;
    let want_odds = is_all || is_summary || section == MacroSectionArg::Odds;
    let want_news = is_all || is_summary || section == MacroSectionArg::News;

    let plumbing_summary = want_fred.then(|| {
        let rrp_buffer_depleted = report
            .fred_macro
            .iter()
            .find(|s| s.series_id == "RRPONTSYD")
            .map(|s| s.latest_value < 100.0);
        let net_liquidity_4w_band = report
            .fred_macro
            .iter()
            .find(|s| s.series_id == "DERIVED_NET_LIQUIDITY")
            .and_then(|s| s.change_4w)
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
            net_liquidity_4w_band,
            tga_cadence,
        }
    });

    let mut fred_series_ids: Vec<String> = Vec::new();
    let fred_series: Option<CompactTable> = if want_fred {
        let rows: Vec<Vec<Value>> = report
            .fred_macro
            .into_iter()
            .filter(|s| !is_summary || KEY_SUMMARY_SERIES.contains(&s.series_id.as_str()))
            .map(|s| {
                fred_series_ids.push(s.series_id.clone());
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
        (!rows.is_empty()).then(|| {
            CompactTable::new(
                &["id", "obs_date", "val", "unit", "chg_4w", "pctl_52w", "band"],
                rows,
            )
        })
    } else {
        None
    };

    let cot_positioning: Vec<McpCotRow> = if want_cot {
        let mut rows: Vec<McpCotRow> = report
            .cftc_macro_cot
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
                let da = a.pctl_52w.map_or(0.0, |p| (p - 50.0).abs());
                let db = b.pctl_52w.map_or(0.0, |p| (p - 50.0).abs());
                db.total_cmp(&da)
            });
            rows.truncate(5);
        }
        rows
    } else {
        Vec::new()
    };

    let as_of_date = parse_iso_date_prefix(&report.as_of_utc);
    let (labor_decomposition, transmission_states, cot_structural_caveats, diag_expired) =
        match report.macro_diagnostics {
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

    let mut expired_set: BTreeSet<String> = diag_expired.iter().cloned().collect();
    let mut expired_or_stale_contracts = diag_expired;

    let odds = if want_odds {
        let fed_limit = if is_summary { 4 } else { 12 };
        let cv_limit = if is_summary { 4 } else { 12 };
        let contract_limit = if is_summary { 4 } else { 12 };

        let mut active_contracts = Vec::new();
        for m in report
            .polymarket_macro
            .into_iter()
            .chain(report.kalshi_macro)
        {
            if let Some(today) = as_of_date
                && is_date_expired(m.end_date.as_deref(), today)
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
            if active_contracts.len() < contract_limit {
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
        for m in report.implied_fed_path {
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
            if active_fed_path.len() < fed_limit {
                active_fed_path.push(McpFedPathRow {
                    meeting: m.meeting,
                    cut_pct: m.cut_prob_pct,
                    hold_pct: m.hold_prob_pct,
                    hike_pct: m.hike_prob_pct,
                });
            }
        }

        let mut active_cross_venue = Vec::new();
        for m in report.cross_venue_markets {
            if let Some(today) = as_of_date
                && is_date_expired(m.end_date.as_deref(), today)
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
            if active_cross_venue.len() < cv_limit {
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

        if active_fed_path.is_empty()
            && active_cross_venue.is_empty()
            && active_contracts.is_empty()
        {
            None
        } else {
            Some(McpMacroOdds {
                implied_fed_path: active_fed_path,
                cross_venue_markets: active_cross_venue,
                contracts: active_contracts,
            })
        }
    } else {
        None
    };

    let mut macro_headlines = if want_news {
        report.macro_headlines
    } else {
        Vec::new()
    };
    let headline_cap = if is_summary { 5 } else { 12 };
    macro_headlines.truncate(headline_cap);

    let copper_gold = report.copper_gold.map(|cg| McpCopperGoldSummary {
        stance: cg.stance,
        positioning_spread_pp: cg.positioning_spread_pp,
        copper_net_pct_oi: cg.copper_net_pct_oi,
        gold_net_pct_oi: cg.gold_net_pct_oi,
    });
    let news_velocity_status = report.macro_news_velocity.map(|nv| enum_snake(&nv.status));

    let labor_status = labor_decomposition
        .as_ref()
        .map(|l| l.status.as_str())
        .unwrap_or("");
    let allowed_verdicts = match labor_status {
        "sahm_active_layoff_confirmed" => vec!["Layoff-Confirmed Cooling".to_string()],
        _ => vec![
            "Mechanical Rule Confounder (Supply vs. Demand)".to_string(),
            "Benign Expansion vs. Market Scare".to_string(),
            "Policy-Error Repricing".to_string(),
            "Late-Cycle Plumbing Strain".to_string(),
            "Mixed Mid-Range".to_string(),
        ],
    };
    let mut anchor_seen = BTreeSet::new();
    let mut falsification_anchors = Vec::new();
    for id in &fred_series_ids {
        if let Some(a) = fred_level_band_anchors(id)
            && anchor_seen.insert(a)
        {
            falsification_anchors.push(a.to_string());
        }
        if falsification_anchors.len() >= 6 {
            break;
        }
    }

    let synthesis = McpMacroSynthesis {
        extreme_flags: report.synthesis.extreme_flags,
        divergence_flags: report.synthesis.divergence_flags,
    };
    let historical_diff = report.historical_diff.map(project_historical_diff);
    let active_warnings = build_macro_active_warnings(
        &report.data_completeness.confidence_cap,
        is_stale,
        cache_age_hours,
        &report.data_completeness.degraded_feeds,
    );

    McpMacroRegime {
        as_of_utc: report.as_of_utc,
        cache_age_hours,
        is_stale,
        confidence_cap: report.data_completeness.confidence_cap,
        real_economy_data_available: report.data_completeness.real_economy_data_available,
        cap_reasons: report.data_completeness.cap_reasons,
        missing_core_series: report.data_completeness.missing_core_series,
        stale_series: report.data_completeness.stale_series,
        degraded_feeds: report.data_completeness.degraded_feeds,
        view_filtered: report.data_completeness.view_filtered || is_summary,
        allowed_verdicts,
        active_warnings,
        falsification_anchors,
        synthesis,
        labor_decomposition,
        transmission_states,
        plumbing_summary,
        copper_gold,
        news_velocity_status,
        cot_structural_caveats,
        expired_or_stale_contracts,
        fred_series,
        cot_positioning,
        odds,
        upcoming_catalysts: report.upcoming_catalysts.into_iter().take(4).collect(),
        historical_diff,
        truncated: false,
        truncated_fields: Vec::new(),
        trust_boundary: (!macro_headlines.is_empty()).then(|| MCP_UNTRUSTED_TEXT_BOUNDARY.to_string()),
        macro_headlines,
    }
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
    let fred_changes = (!fred_rows.is_empty()).then(|| {
        CompactTable::new(
            &[
                "id",
                "unit",
                "prior_date",
                "prior_val",
                "latest_date",
                "latest_val",
                "delta",
            ],
            fred_rows,
        )
    });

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
    let cot_changes = (!cot_rows.is_empty()).then(|| {
        CompactTable::new(
            &[
                "code",
                "market",
                "prior_date",
                "latest_date",
                "net_chg",
                "net_pct_oi_chg_pp",
            ],
            cot_rows,
        )
    });

    McpMacroHistoricalDiff {
        window: diff.window,
        target_date: diff.target_date,
        fred_changes,
        cot_changes,
    }
}

fn build_macro_active_warnings(
    confidence_cap: &str,
    is_stale: bool,
    cache_age_hours: Option<f64>,
    degraded_feeds: &[String],
) -> Vec<String> {
    let mut items = Vec::new();
    if is_stale {
        match cache_age_hours {
            Some(hours) => items.push(format!("stale_cache={}h", round1(hours))),
            None => items.push("stale_cache=missing".to_string()),
        }
    }
    if confidence_cap != "high" {
        items.push(format!("confidence_cap={confidence_cap}"));
    }
    if !degraded_feeds.is_empty() {
        items.push(format!("degraded_feeds={}", degraded_feeds.join(",")));
    }
    items
}
