use std::collections::{BTreeMap, BTreeSet};

use chrono::DateTime;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::sources::polymarket::PredictionMarketCandidate;

use super::{
    CompactTable, MetricStatus, PREDICTION_MAX_SPREAD_PP, PREDICTION_MIN_LIQUIDITY_USD, round2,
};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Normalized linked prediction-market contract snapshot using a 0..100% probability scale and percentage-point deltas."
)]
pub struct LinkedMarketStats {
    #[schemars(description = "Prediction market venue ('polymarket' or 'kalshi').")]
    pub venue: String,
    #[schemars(description = "Venue-native contract identifier or CLOB token ID.")]
    pub external_id: String,
    #[schemars(description = "Human-readable prediction contract question or title.")]
    pub title: String,
    #[schemars(
        description = "Directional relation of a YES resolution to the ticker ('bullish', 'bearish', or 'macro')."
    )]
    pub relation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Current implied YES probability (0..100%).")]
    pub yes_prob_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "24-hour change in YES probability (percentage points).")]
    pub delta_24h_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "7-day change in YES probability (percentage points).")]
    pub delta_7d_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "14-day change in YES probability (percentage points).")]
    pub delta_14d_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Reported contract volume (USD).")]
    pub volume_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Current bid-ask spread (percentage points).")]
    pub spread_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "ISO-8601 UTC timestamp when this market quote was captured.")]
    pub as_of_utc: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Original Polymarket event or Kalshi market URL, when available.")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Linked Polymarket and Kalshi real-money prediction-market positioning summary."
)]
pub struct PredictionMarketsStats {
    #[schemars(
        description = "Hygiene status: ok, thin (all linked contracts have thin/unknown volume or spread, or missing quote), or missing (no contracts linked)."
    )]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "ISO-8601 UTC timestamp of the latest prediction-market quote, if any."
    )]
    pub as_of: Option<String>,
    #[schemars(description = "Count of active linked prediction-market contracts.")]
    pub linked_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Largest absolute 7-day YES probability move across liquid linked contracts with known volume and spread (percentage points)."
    )]
    pub max_abs_delta_7d_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Compact table of linked contracts; omitted when linked_count is 0.")]
    pub contracts: Option<CompactTable>,
}

pub fn compute_prediction_markets_stats(markets: &[LinkedMarketStats]) -> PredictionMarketsStats {
    if markets.is_empty() {
        return PredictionMarketsStats {
            status: MetricStatus::Missing,
            reason: Some(
                "no prediction markets linked; call search_prediction_markets + link_prediction_market"
                    .to_string(),
            ),
            as_of: None,
            linked_count: 0,
            max_abs_delta_7d_pp: None,
            contracts: None,
        };
    }

    let as_of = markets
        .iter()
        .filter_map(|m| m.as_of_utc.as_deref())
        .max()
        .map(String::from);

    let max_abs_delta_7d_pp = markets
        .iter()
        .filter(|m| is_liquid_quote(m))
        .filter_map(|m| m.delta_7d_pp.map(f64::abs))
        .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
        .map(round2);

    let has_liquid_quote = markets.iter().any(is_liquid_quote);

    let (status, reason) = if has_liquid_quote {
        (MetricStatus::Ok, None)
    } else {
        (
            MetricStatus::Thin,
            Some(
                "linked contracts have thin/unknown liquidity or spread, or missing quotes"
                    .to_string(),
            ),
        )
    };

    let rows = markets
        .iter()
        .map(|m| {
            vec![
                json!(m.venue),
                json!(m.external_id),
                json!(m.title),
                json!(m.relation),
                json!(m.yes_prob_pct),
                json!(m.delta_24h_pp),
                json!(m.delta_7d_pp),
                json!(m.delta_14d_pp),
                json!(m.volume_usd),
                json!(m.spread_pp),
                json!(m.url),
            ]
        })
        .collect();

    PredictionMarketsStats {
        status,
        reason,
        as_of,
        linked_count: markets.len(),
        max_abs_delta_7d_pp,
        contracts: Some(CompactTable::new(
            &[
                "venue",
                "external_id",
                "title",
                "relation",
                "yes_prob_pct",
                "delta_24h_pp",
                "delta_7d_pp",
                "delta_14d_pp",
                "volume_usd",
                "spread_pp",
                "url",
            ],
            rows,
        )),
    }
}

fn is_liquid_quote(m: &LinkedMarketStats) -> bool {
    m.yes_prob_pct.is_some()
        && m.volume_usd
            .is_some_and(|v| v >= PREDICTION_MIN_LIQUIDITY_USD)
        && m.spread_pp.is_some_and(|s| s <= PREDICTION_MAX_SPREAD_PP)
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Normalized implied FOMC rate-decision probabilities grouped by meeting date (Cut + Hold + Hike = 100%)."
)]
pub struct ImpliedFedMeetingPath {
    #[schemars(description = "FOMC meeting label (e.g., '2026-06' or 'Jun 2026').")]
    pub meeting: String,
    #[schemars(description = "Normalized implied probability of a rate cut (0..100%).")]
    pub cut_prob_pct: f64,
    #[schemars(description = "Normalized implied probability of holding rates unchanged (0..100%).")]
    pub hold_prob_pct: f64,
    #[schemars(description = "Normalized implied probability of a rate hike (0..100%).")]
    pub hike_prob_pct: f64,
    #[schemars(description = "Number of rate-decision contracts aggregated for this meeting.")]
    pub contract_count: usize,
    #[schemars(description = "Venues contributing quotes to this meeting summary.")]
    pub venues: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FedActionBucket {
    Cut,
    Hold,
    Hike,
}

/// Groups FOMC rate-decision contracts by meeting date and normalizes their YES probabilities
/// into a single `Cut / Hold / Hike` summary summing to 100%.
pub fn compute_implied_fed_path(
    markets: &[PredictionMarketCandidate],
) -> Vec<ImpliedFedMeetingPath> {
    #[derive(Default)]
    struct MeetingAccum {
        // venue -> (cut_sum, hold_sum, hike_sum)
        by_venue: BTreeMap<String, (f64, f64, f64)>,
        contract_count: usize,
    }

    let mut meetings: BTreeMap<(i32, u32), MeetingAccum> = BTreeMap::new();
    for m in markets {
        let Some(prob) = m.yes_prob.filter(|p| p.is_finite() && *p >= 0.0 && *p <= 1.0) else {
            continue;
        };
        if !is_fomc_rate_decision_contract(m) {
            continue;
        }
        let Some(bucket) = classify_fed_action(&m.title, &m.external_id) else {
            continue;
        };
        let Some(ym) = extract_meeting_year_month(m) else {
            continue;
        };
        let acc = meetings.entry(ym).or_default();
        let venue_entry = acc.by_venue.entry(m.venue.clone()).or_default();
        match bucket {
            FedActionBucket::Cut => venue_entry.0 += prob,
            FedActionBucket::Hold => venue_entry.1 += prob,
            FedActionBucket::Hike => venue_entry.2 += prob,
        }
        acc.contract_count += 1;
    }

    let mut out = Vec::new();
    for ((year, month), acc) in meetings {
        if acc.contract_count < 2 || acc.by_venue.is_empty() {
            continue;
        }
        let venue_count = acc.by_venue.len() as f64;
        let avg_cut: f64 = acc.by_venue.values().map(|v| v.0).sum::<f64>() / venue_count;
        let avg_hold: f64 = acc.by_venue.values().map(|v| v.1).sum::<f64>() / venue_count;
        let avg_hike: f64 = acc.by_venue.values().map(|v| v.2).sum::<f64>() / venue_count;
        let total = avg_cut + avg_hold + avg_hike;
        if total <= 0.05 {
            continue;
        }
        let cut_pct = round2((avg_cut / total) * 100.0);
        let hike_pct = round2((avg_hike / total) * 100.0);
        let hold_pct = round2((100.0 - cut_pct - hike_pct).clamp(0.0, 100.0));
        out.push(ImpliedFedMeetingPath {
            meeting: format!("{} {year}", month_short_name(month)),
            cut_prob_pct: cut_pct,
            hold_prob_pct: hold_pct,
            hike_prob_pct: hike_pct,
            contract_count: acc.contract_count,
            venues: acc.by_venue.keys().cloned().collect(),
        });
    }
    out
}

fn is_fomc_rate_decision_contract(m: &PredictionMarketCandidate) -> bool {
    let text = format!("{} {}", m.title, m.external_id).to_ascii_lowercase();
    let mentions_fed = text.contains("fed")
        || text.contains("fomc")
        || text.contains("interest rate")
        || text.contains("kxfed");
    mentions_fed
        && (text.contains("cut")
            || text.contains("hike")
            || text.contains("decrease")
            || text.contains("increase")
            || text.contains("no change")
            || text.contains("unchanged")
            || text.contains("hold")
            || text.contains("pause")
            || text.contains("bps"))
}

fn classify_fed_action(title: &str, external_id: &str) -> Option<FedActionBucket> {
    let low = format!("{title} {external_id}").to_ascii_lowercase();
    let has_zero_bps = low.contains(" 0 bps")
        || low.contains(" 0bps")
        || low.starts_with("0 bps")
        || low.starts_with("0bps");
    if low.contains("no change")
        || low.contains("unchanged")
        || low.contains("hold rates")
        || low.contains("hold interest")
        || low.contains("leave rates")
        || low.contains("maintain")
        || low.contains("pause")
        || has_zero_bps
        || low.contains("-hold")
        || low.ends_with("h0")
    {
        return Some(FedActionBucket::Hold);
    }
    if low.contains("cut")
        || low.contains("decrease")
        || low.contains("lower")
        || low.contains("reduce")
        || low.contains("-c25")
        || low.contains("-c50")
    {
        return Some(FedActionBucket::Cut);
    }
    if low.contains("hike")
        || low.contains("increase")
        || low.contains("raise")
        || low.contains("-h25")
        || low.contains("-h50")
    {
        return Some(FedActionBucket::Hike);
    }
    None
}

fn extract_meeting_year_month(m: &PredictionMarketCandidate) -> Option<(i32, u32)> {
    const MONTHS: &[(&str, u32)] = &[
        ("january", 1),
        ("jan", 1),
        ("february", 2),
        ("feb", 2),
        ("march", 3),
        ("mar", 3),
        ("april", 4),
        ("apr", 4),
        ("may", 5),
        ("june", 6),
        ("jun", 6),
        ("july", 7),
        ("jul", 7),
        ("august", 8),
        ("aug", 8),
        ("september", 9),
        ("sept", 9),
        ("sep", 9),
        ("october", 10),
        ("oct", 10),
        ("november", 11),
        ("nov", 11),
        ("december", 12),
        ("dec", 12),
    ];

    let lower = m.title.to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let title_month = MONTHS
        .iter()
        .find_map(|(name, num)| tokens.contains(name).then_some(*num));
    let title_year = tokens
        .iter()
        .find_map(|t| t.parse::<i32>().ok().filter(|y| (2024..=2035).contains(y)));

    if let (Some(y), Some(mo)) = (title_year, title_month) {
        return Some((y, mo));
    }

    if let Some(end_date) = m.end_date.as_deref()
        && let Ok(dt) = DateTime::parse_from_rfc3339(end_date)
    {
        use chrono::Datelike;
        return Some((title_year.unwrap_or(dt.year()), title_month.unwrap_or(dt.month())));
    }
    None
}

fn month_short_name(month: u32) -> &'static str {
    match month {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "Unknown",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Macro prediction-market row merging equivalent Kalshi and Polymarket contracts to show consensus probability and cross-venue spread."
)]
pub struct CrossVenueMacroMarket {
    pub category: String,
    pub title: String,
    #[schemars(description = "Consensus YES probability (0..100%), volume-weighted across venues when merged.")]
    pub consensus_prob_pct: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Absolute cross-venue probability spread in percentage points when matched across Polymarket and Kalshi.")]
    pub spread_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub polymarket_prob_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kalshi_prob_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_volume_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_date: Option<String>,
    pub venues: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub urls: Vec<String>,
}

/// Merges equivalent Kalshi and Polymarket macro contracts into single rows displaying the
/// consensus probability and cross-venue spread (`Δ X.X pp`).
pub fn merge_cross_venue_macro_markets(
    polymarket: &[PredictionMarketCandidate],
    kalshi: &[PredictionMarketCandidate],
) -> Vec<CrossVenueMacroMarket> {
    let mut used_kalshi: BTreeSet<usize> = BTreeSet::new();
    let mut out = Vec::new();

    for pm in polymarket {
        let Some(pm_prob) = pm.yes_prob.filter(|p| p.is_finite()) else {
            continue;
        };
        let pm_cat = pm.matched_query.as_deref().unwrap_or("Macro");
        let pm_sig = macro_event_signature(&pm.title, pm.end_date.as_deref());

        let best_match = kalshi
            .iter()
            .enumerate()
            .filter(|(idx, km)| {
                !used_kalshi.contains(idx)
                    && km.yes_prob.is_some_and(f64::is_finite)
                    && km.matched_query.as_deref().unwrap_or("Macro") == pm_cat
            })
            .filter_map(|(idx, km)| {
                let km_sig = macro_event_signature(&km.title, km.end_date.as_deref());
                let score = macro_event_match_score(&pm_sig, &km_sig)?;
                Some((idx, score, km))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));

        if let Some((idx, _, km)) = best_match {
            used_kalshi.insert(idx);
            let km_prob = km.yes_prob.unwrap();
            let w_pm = pm.volume_usd.filter(|v| *v > 0.0).unwrap_or(1.0);
            let w_km = km.volume_usd.filter(|v| *v > 0.0).unwrap_or(1.0);
            let consensus = ((pm_prob * w_pm) + (km_prob * w_km)) / (w_pm + w_km);
            let spread_pp = round2((pm_prob - km_prob).abs() * 100.0);
            let total_vol = match (pm.volume_usd, km.volume_usd) {
                (Some(a), Some(b)) => Some(a + b),
                (Some(a), None) | (None, Some(a)) => Some(a),
                (None, None) => None,
            };
            let mut urls = Vec::new();
            if let Some(u) = pm.url.clone() {
                urls.push(u);
            }
            if let Some(u) = km.url.clone() {
                urls.push(u);
            }
            out.push(CrossVenueMacroMarket {
                category: pm_cat.to_string(),
                title: pm.title.clone(),
                consensus_prob_pct: round2(consensus * 100.0),
                spread_pp: Some(spread_pp),
                polymarket_prob_pct: Some(round2(pm_prob * 100.0)),
                kalshi_prob_pct: Some(round2(km_prob * 100.0)),
                total_volume_usd: total_vol,
                end_date: pm.end_date.clone().or_else(|| km.end_date.clone()),
                venues: vec!["polymarket".to_string(), "kalshi".to_string()],
                urls,
            });
        } else {
            out.push(CrossVenueMacroMarket {
                category: pm_cat.to_string(),
                title: pm.title.clone(),
                consensus_prob_pct: round2(pm_prob * 100.0),
                spread_pp: None,
                polymarket_prob_pct: Some(round2(pm_prob * 100.0)),
                kalshi_prob_pct: None,
                total_volume_usd: pm.volume_usd,
                end_date: pm.end_date.clone(),
                venues: vec!["polymarket".to_string()],
                urls: pm.url.clone().into_iter().collect(),
            });
        }
    }

    for (idx, km) in kalshi.iter().enumerate() {
        if used_kalshi.contains(&idx) {
            continue;
        }
        let Some(km_prob) = km.yes_prob.filter(|p| p.is_finite()) else {
            continue;
        };
        let km_cat = km.matched_query.as_deref().unwrap_or("Macro");
        out.push(CrossVenueMacroMarket {
            category: km_cat.to_string(),
            title: km.title.clone(),
            consensus_prob_pct: round2(km_prob * 100.0),
            spread_pp: None,
            polymarket_prob_pct: None,
            kalshi_prob_pct: Some(round2(km_prob * 100.0)),
            total_volume_usd: km.volume_usd,
            end_date: km.end_date.clone(),
            venues: vec!["kalshi".to_string()],
            urls: km.url.clone().into_iter().collect(),
        });
    }

    out.sort_by(|a, b| {
        b.total_volume_usd
            .unwrap_or(0.0)
            .total_cmp(&a.total_volume_usd.unwrap_or(0.0))
    });
    out
}

struct MacroEventSignature {
    tokens: BTreeSet<String>,
    year: Option<i32>,
    topic: Option<&'static str>,
}

fn macro_event_signature(title: &str, end_date: Option<&str>) -> MacroEventSignature {
    const STOP: &[&str] = &[
        "will", "the", "a", "an", "in", "by", "of", "to", "be", "is", "are", "for", "on", "at",
        "before", "end", "there", "enter", "into", "u", "s", "us", "united", "states", "this",
        "year",
    ];
    let lower = title.to_ascii_lowercase();
    let raw_tokens: Vec<String> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect();
    let year = raw_tokens
        .iter()
        .find_map(|t| t.parse::<i32>().ok().filter(|y| (2024..=2035).contains(y)))
        .or_else(|| {
            end_date
                .and_then(|d| DateTime::parse_from_rfc3339(d).ok())
                .map(|dt| {
                    use chrono::Datelike;
                    dt.year()
                })
        });
    let tokens: BTreeSet<String> = raw_tokens
        .into_iter()
        .filter(|t| !STOP.contains(&t.as_str()))
        .collect();

    let topic = if lower.contains("recession") {
        Some("recession")
    } else if lower.contains("cpi") || lower.contains("inflation") {
        Some("inflation")
    } else if lower.contains("pce") {
        Some("pce")
    } else if lower.contains("gdp") {
        Some("gdp")
    } else if lower.contains("unemployment") || lower.contains("payroll") {
        Some("labor")
    } else if lower.contains("fed") || lower.contains("fomc") || lower.contains("rate") {
        Some("fed")
    } else {
        None
    };

    MacroEventSignature {
        tokens,
        year,
        topic,
    }
}

fn macro_event_match_score(a: &MacroEventSignature, b: &MacroEventSignature) -> Option<f64> {
    if a.year != b.year {
        return None;
    }
    if a.topic.is_some() && b.topic.is_some() && a.topic != b.topic {
        return None;
    }
    let (jaccard, containment) = crate::sources::token_overlap(&a.tokens, &b.tokens);
    // Exact same canonical topic + year for recession/gdp events (e.g. "US Recession in 2026?" vs "Will the US enter a recession in 2026?")
    if matches!(a.topic, Some("recession")) && a.topic == b.topic && a.year.is_some() {
        return Some(jaccard.max(0.8));
    }
    if jaccard >= 0.55 || (containment >= 0.75 && a.tokens.len().min(b.tokens.len()) >= 3) {
        Some(jaccard.max(containment * 0.9))
    } else {
        None
    }
}
