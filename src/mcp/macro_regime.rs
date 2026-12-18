use std::collections::BTreeSet;

use chrono::NaiveDate;
use serde::Serialize;

use crate::db::repo::{fred_series_url, prediction_market_url};
use crate::service::{MacroRegimeReport, MacroSection, UNTRUSTED_TEXT_BOUNDARY};
use crate::stats::{
    MacroCatalystDate, MacroHistoricalDiff, MacroRegimeSynthesis, SahmLaborDecomposition,
    fred_level_band_anchor_for_value, is_fomc_meeting_past, round1,
};

use super::{
    MAX_SUMMARY_PAYLOAD_BYTES, common_disclosures_prefix, enum_snake, fits_budget, is_false,
    mark_truncated, push_truncated_disclosure,
};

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
    pub(super) mandatory_disclosures: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) falsification_anchors: Vec<String>,
    pub(super) synthesis: MacroRegimeSynthesis,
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
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) fred_series: Vec<McpFredRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) cot_positioning: Vec<McpCotRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) odds: Option<McpMacroOdds>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) upcoming_catalysts: Vec<MacroCatalystDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) historical_diff: Option<MacroHistoricalDiff>,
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
pub(super) struct McpFredRow {
    pub(super) series_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) fred_url: Option<String>,
    pub(super) obs_date: String,
    pub(super) value: f64,
    pub(super) unit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) chg_4w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pctl_52w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) level_band: Option<String>,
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
    section: Option<MacroSection>,
    is_summary: bool,
    is_all: bool,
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
        "TREASURY_DAILY_TGA",
    ];

    let want_fred = is_all || is_summary || section == Some(MacroSection::Fred);
    let want_cot = is_all || is_summary || section == Some(MacroSection::Cot);
    let want_odds = is_all || is_summary || section == Some(MacroSection::Odds);
    let want_news = is_all || is_summary || section == Some(MacroSection::News);

    let plumbing_summary = want_fred.then(|| {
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

    let layoff_confirmed = report
        .macro_diagnostics
        .as_ref()
        .is_some_and(|d| d.labor_decomposition.status == "sahm_active_layoff_confirmed");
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

    let fred_series: Vec<McpFredRow> = if want_fred {
        report
            .fred_macro
            .into_iter()
            .chain(report.treasury_daily)
            .filter(|s| !is_summary || KEY_SUMMARY_SERIES.contains(&s.series_id.as_str()))
            .map(|s| {
                let fred_url = fred_series_url(&s.series_id);
                McpFredRow {
                    series_id: s.series_id,
                    fred_url,
                    obs_date: s.observation_date,
                    value: s.latest_value,
                    unit: s.unit,
                    chg_4w: s.change_4w,
                    pctl_52w: s.percentile_52w,
                    level_band: s.level_band,
                }
            })
            .collect()
    } else {
        Vec::new()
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
        if want_odds && active_contracts.len() < contract_limit {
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
        if want_odds && active_fed_path.len() < fed_limit {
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
        if want_odds && active_cross_venue.len() < cv_limit {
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

    let odds = if !want_odds
        || (active_fed_path.is_empty()
            && active_cross_venue.is_empty()
            && active_contracts.is_empty())
    {
        None
    } else {
        Some(McpMacroOdds {
            implied_fed_path: active_fed_path,
            cross_venue_markets: active_cross_venue,
            contracts: active_contracts,
        })
    };

    let mut macro_headlines = if want_news {
        report.macro_headlines
    } else {
        Vec::new()
    };
    if is_summary {
        macro_headlines.truncate(5);
    }

    let copper_gold = want_cot
        .then(|| {
            report.copper_gold.map(|cg| McpCopperGoldSummary {
                stance: cg.stance,
                positioning_spread_pp: cg.positioning_spread_pp,
                copper_net_pct_oi: cg.copper_net_pct_oi,
                gold_net_pct_oi: cg.gold_net_pct_oi,
            })
        })
        .flatten();
    let news_velocity_status = want_news
        .then(|| report.macro_news_velocity.map(|nv| enum_snake(&nv.status)))
        .flatten();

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

    let upcoming_catalysts = if section == Some(MacroSection::Flags) {
        Vec::new()
    } else {
        report.upcoming_catalysts.into_iter().take(4).collect()
    };

    let mut payload = McpMacroRegime {
        as_of_utc: report.as_of_utc,
        cache_age_hours,
        is_stale,
        confidence_cap: report.data_completeness.confidence_cap,
        real_economy_data_available: report.data_completeness.real_economy_data_available,
        cap_reasons: report.data_completeness.cap_reasons,
        missing_core_series: report.data_completeness.missing_core_series,
        stale_series: report.data_completeness.stale_series,
        degraded_feeds: report.data_completeness.degraded_feeds,
        view_filtered: report.data_completeness.view_filtered || is_summary || section.is_some(),
        allowed_verdicts,
        mandatory_disclosures: Vec::new(),
        falsification_anchors,
        synthesis: report.synthesis,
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
        upcoming_catalysts,
        historical_diff: report.historical_diff,
        truncated: false,
        truncated_fields: Vec::new(),
        trust_boundary: (!macro_headlines.is_empty()).then(|| UNTRUSTED_TEXT_BOUNDARY.to_string()),
        macro_headlines,
    };
    sync_macro_disclosures(&mut payload);
    payload
}

fn sync_macro_disclosures(payload: &mut McpMacroRegime) {
    let mut items = common_disclosures_prefix(
        &payload.confidence_cap,
        payload.is_stale,
        payload.cache_age_hours,
        &payload.cap_reasons,
    );
    if !payload.missing_core_series.is_empty() {
        items.push(format!(
            "missing_core_series={}",
            payload.missing_core_series.join(",")
        ));
    }
    if !payload.stale_series.is_empty() {
        items.push(format!("stale_series={}", payload.stale_series.join("; ")));
    }
    if !payload.degraded_feeds.is_empty() {
        items.push(format!(
            "degraded_feeds={}",
            payload.degraded_feeds.join(",")
        ));
    }
    if !payload.cot_structural_caveats.is_empty() {
        items.push("cot_structural_caveats(UST basis trade)".to_string());
    }
    if !payload.expired_or_stale_contracts.is_empty() {
        items.push(format!(
            "expired_or_stale_contracts={}",
            payload.expired_or_stale_contracts.len()
        ));
    }
    if payload.view_filtered {
        items.push("view_filtered=true".to_string());
    }
    push_truncated_disclosure(&mut items, payload.truncated, &payload.truncated_fields);
    payload.mandatory_disclosures = items;
}

fn is_extreme_fred_row(row: &McpFredRow) -> bool {
    let pctl_extreme = row
        .pctl_52w
        .is_some_and(|p| p.is_finite() && (p <= 10.0 || p >= 90.0));
    let band_extreme = row.level_band.as_deref().is_some_and(|b| {
        matches!(
            b,
            "recession_trigger_active"
                | "stressed"
                | "distress"
                | "very_restrictive"
                | "restrictive"
                | "inverted"
                | "unanchored_upside"
                | "funding_pressure"
                | "panic"
                | "elevated"
                | "backwardation"
        )
    });
    pctl_extreme || band_extreme
}

fn pop_fred_row_prefer_non_extreme(rows: &mut Vec<McpFredRow>) -> bool {
    if rows.is_empty() {
        return false;
    }
    if let Some(idx) = rows.iter().rposition(|r| !is_extreme_fred_row(r)) {
        rows.remove(idx);
    } else {
        rows.pop();
    }
    true
}

impl McpMacroRegime {
    fn trim_field(&mut self, field: &str, pop: impl Fn(&mut Self) -> bool) -> bool {
        while !fits_budget(self, MAX_SUMMARY_PAYLOAD_BYTES) && pop(self) {
            mark_truncated(&mut self.truncated, &mut self.truncated_fields, field);
        }
        fits_budget(self, MAX_SUMMARY_PAYLOAD_BYTES)
    }
}

fn trim_macro_once(payload: &mut McpMacroRegime) {
    if fits_budget(payload, MAX_SUMMARY_PAYLOAD_BYTES) {
        return;
    }
    let _ = payload.trim_field("macro_headlines", |p| p.macro_headlines.pop().is_some());
    if payload.macro_headlines.is_empty() {
        payload.trust_boundary = None;
    }
    if fits_budget(payload, MAX_SUMMARY_PAYLOAD_BYTES) {
        return;
    }
    if payload.trim_field("cot_positioning", |p| p.cot_positioning.pop().is_some()) {
        return;
    }
    if payload.trim_field("odds.contracts", |p| {
        p.odds.as_mut().and_then(|o| o.contracts.pop()).is_some()
    }) {
        return;
    }
    if payload.trim_field("odds.cross_venue_markets", |p| {
        p.odds
            .as_mut()
            .and_then(|o| o.cross_venue_markets.pop())
            .is_some()
    }) {
        return;
    }
    if payload.trim_field("odds.implied_fed_path", |p| {
        p.odds
            .as_mut()
            .filter(|o| o.implied_fed_path.len() > 2)
            .and_then(|o| o.implied_fed_path.pop())
            .is_some()
    }) {
        return;
    }
    if payload.trim_field("upcoming_catalysts", |p| {
        p.upcoming_catalysts.pop().is_some()
    }) {
        return;
    }
    if payload.historical_diff.is_some() && !fits_budget(payload, MAX_SUMMARY_PAYLOAD_BYTES) {
        payload.historical_diff = None;
        mark_truncated(
            &mut payload.truncated,
            &mut payload.truncated_fields,
            "historical_diff",
        );
    }
    if fits_budget(payload, MAX_SUMMARY_PAYLOAD_BYTES) {
        return;
    }
    let _ = payload.trim_field("odds.implied_fed_path", |p| {
        p.odds
            .as_mut()
            .and_then(|o| o.implied_fed_path.pop())
            .is_some()
    });
    if payload.odds.as_ref().is_some_and(|o| {
        o.implied_fed_path.is_empty() && o.cross_venue_markets.is_empty() && o.contracts.is_empty()
    }) {
        payload.odds = None;
    }
    if fits_budget(payload, MAX_SUMMARY_PAYLOAD_BYTES) {
        return;
    }
    if payload.trim_field("fred_series", |p| {
        pop_fred_row_prefer_non_extreme(&mut p.fred_series)
    }) {
        return;
    }
    let _ = payload.trim_field("synthesis.banner_lines", |p| {
        p.synthesis.banner_lines.pop().is_some()
    });
}

pub(super) fn enforce_macro_budget(payload: &mut McpMacroRegime) {
    for _ in 0..3 {
        trim_macro_once(payload);
        sync_macro_disclosures(payload);
        if fits_budget(payload, MAX_SUMMARY_PAYLOAD_BYTES) {
            break;
        }
    }
}
