use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Datelike, NaiveDate};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::db::repo::LinkBasis;
use crate::sources::polymarket::PredictionMarketCandidate;

use super::{
    CompactTable, FedDominantOutcome, MetricStatus, PREDICTION_MAX_SPREAD_PP,
    PREDICTION_MIN_LIQUIDITY_USD, fomc_decision_date_for_month, round2,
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
    #[schemars(
        description = "Reported contract volume (Polymarket: USD traded; Kalshi: payout notional, $1/contract on standard binaries)."
    )]
    pub volume_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Current bid-ask spread (percentage points).")]
    pub spread_pp: Option<f64>,
    #[serde(default)]
    #[schemars(
        description = "Causal coupling basis between the ticker and this prediction contract ('direct_settlement', 'macro_proxy', or 'narrative_only')."
    )]
    pub link_basis: LinkBasis,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Reported venue liquidity / orderbook depth in USD, when available.")]
    pub liquidity_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Reported open interest in USD (notional), when available.")]
    pub open_interest_usd: Option<f64>,
    #[serde(default)]
    #[schemars(
        description = "True when this contract is NarrativeOnly or below the $10,000 liquidity / 10pp spread floor (excluded from primary scan flags)."
    )]
    pub thin_or_context_only: bool,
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
        .filter(|m| is_primary_signal_eligible(m))
        .filter_map(|m| m.delta_7d_pp.filter(|v| v.is_finite()).map(f64::abs))
        .max_by(f64::total_cmp)
        .map(round2);

    let has_liquid_quote = markets.iter().any(is_primary_signal_eligible);

    let (status, reason) = if has_liquid_quote {
        (MetricStatus::Ok, None)
    } else {
        (
            MetricStatus::Thin,
            Some(
                "linked contracts are narrative-only or have thin/unknown liquidity (<$10k) or spread (>10pp) (context only)"
                    .to_string(),
            ),
        )
    };

    let rows = markets
        .iter()
        .map(|m| {
            let thin = m.thin_or_context_only || !is_primary_signal_eligible(m);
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
                json!(m.link_basis.as_str()),
                json!(m.liquidity_usd),
                json!(m.open_interest_usd),
                json!(thin),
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
                "link_basis",
                "liquidity_usd",
                "open_interest_usd",
                "thin_or_context_only",
                "url",
            ],
            rows,
        )),
    }
}

#[must_use]
pub fn effective_liquidity_usd(m: &LinkedMarketStats) -> Option<f64> {
    [m.liquidity_usd, m.open_interest_usd, m.volume_usd]
        .into_iter()
        .flatten()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .max_by(f64::total_cmp)
}

#[must_use]
pub fn passes_liquidity_gate(m: &LinkedMarketStats) -> bool {
    m.yes_prob_pct
        .is_some_and(|p| p.is_finite() && (0.0..=100.0).contains(&p))
        && effective_liquidity_usd(m)
            .is_some_and(|v| v.is_finite() && v >= PREDICTION_MIN_LIQUIDITY_USD)
        && m.spread_pp
            .is_some_and(|s| s.is_finite() && (0.0..=PREDICTION_MAX_SPREAD_PP).contains(&s))
}

#[must_use]
pub fn is_primary_signal_eligible(m: &LinkedMarketStats) -> bool {
    m.link_basis != LinkBasis::NarrativeOnly && passes_liquidity_gate(m)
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
    #[schemars(
        description = "Normalized implied probability of holding rates unchanged (0..100%)."
    )]
    pub hold_prob_pct: f64,
    #[schemars(description = "Normalized implied probability of a rate hike (0..100%).")]
    pub hike_prob_pct: f64,
    #[schemars(description = "Number of rate-decision contracts aggregated for this meeting.")]
    pub contract_count: usize,
    #[schemars(description = "Venues contributing quotes to this meeting summary.")]
    pub venues: Vec<String>,
    #[serde(default)]
    pub dominant_outcome: FedDominantOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FedActionBucket {
    Cut,
    Hold,
    Hike,
}

/// Groups FOMC rate-decision contracts by meeting date and normalizes their YES probabilities
/// into a single `Cut / Hold / Hike` summary summing to 100%.
#[must_use]
pub fn compute_implied_fed_path(
    markets: &[PredictionMarketCandidate],
) -> Vec<ImpliedFedMeetingPath> {
    compute_implied_fed_path_as_of(markets, None)
}

/// Groups upcoming FOMC rate-decision contracts by meeting date (filtering out expired contracts
/// and past FOMC meetings relative to `as_of`, when provided), normalizes each venue independently
/// before volume-/equal-weighting across venues, and applies largest-remainder rounding so
/// `Cut + Hold + Hike == 100.00%` without assigning dust to zero-probability buckets.
#[must_use]
pub fn compute_implied_fed_path_as_of(
    markets: &[PredictionMarketCandidate],
    as_of: Option<NaiveDate>,
) -> Vec<ImpliedFedMeetingPath> {
    #[derive(Default)]
    struct VenueAccum {
        cut_sum: f64,
        hold_sum: f64,
        hike_sum: f64,
        buckets_mask: u8,
        contract_count: usize,
        volume_usd: f64,
        has_volume: bool,
    }

    #[derive(Default)]
    struct MeetingAccum {
        by_venue: BTreeMap<String, VenueAccum>,
    }

    let mut seen_contracts: BTreeSet<(String, String)> = BTreeSet::new();
    let mut meetings: BTreeMap<(i32, u32), MeetingAccum> = BTreeMap::new();
    for m in markets {
        let Some(prob) = m
            .yes_prob
            .filter(|p| p.is_finite() && *p >= 0.0 && *p <= 1.0)
        else {
            continue;
        };
        if let Some(today) = as_of
            && let Some(end_date) = m.end_date.as_deref()
            && let Some(end_d) = DateTime::parse_from_rfc3339(end_date)
                .ok()
                .map(|dt| dt.naive_utc().date())
                .or_else(|| NaiveDate::parse_from_str(end_date.trim(), "%Y-%m-%d").ok())
            && end_d < today
        {
            continue;
        }
        if !is_fomc_rate_decision_contract(m) {
            continue;
        }
        let Some(bucket) = classify_fed_action(&m.title, &m.external_id) else {
            continue;
        };
        let Some(ym) = extract_meeting_year_month(m) else {
            continue;
        };
        if let Some(today) = as_of
            && is_past_fomc_meeting(ym.0, ym.1, today)
        {
            continue;
        }
        let venue_lower = m.venue.to_ascii_lowercase();
        let dedup_key = (venue_lower.clone(), m.external_id.to_ascii_lowercase());
        if !seen_contracts.insert(dedup_key) {
            continue;
        }

        let acc = meetings.entry(ym).or_default();
        let venue_entry = acc.by_venue.entry(venue_lower).or_default();
        match bucket {
            FedActionBucket::Cut => {
                venue_entry.cut_sum += prob;
                venue_entry.buckets_mask |= 0b001;
            }
            FedActionBucket::Hold => {
                venue_entry.hold_sum += prob;
                venue_entry.buckets_mask |= 0b010;
            }
            FedActionBucket::Hike => {
                venue_entry.hike_sum += prob;
                venue_entry.buckets_mask |= 0b100;
            }
        }
        venue_entry.contract_count += 1;
        if let Some(v) = m.volume_usd.filter(|v| v.is_finite() && *v > 0.0) {
            venue_entry.volume_usd += v;
            venue_entry.has_volume = true;
        }
    }

    let mut out = Vec::new();
    for ((year, month), acc) in meetings {
        let valid_venues: Vec<(&String, &VenueAccum, f64)> = acc
            .by_venue
            .iter()
            .filter_map(|(name, v)| {
                let total = v.cut_sum + v.hold_sum + v.hike_sum;
                // Require at least 2 distinct action buckets (preventing single-bucket
                // 100% hallucinations) and a plausible probability sum (0.50..=1.35) to
                // reject overlapping binary + ladder double-counting while tolerating
                // normal venue overrounds.
                (v.contract_count >= 2
                    && v.buckets_mask.count_ones() >= 2
                    && (0.50..=1.35).contains(&total))
                .then_some((name, v, total))
            })
            .collect();

        let total_contracts: usize = valid_venues.iter().map(|(_, v, _)| v.contract_count).sum();
        if valid_venues.is_empty() {
            continue;
        }

        let all_have_volume = valid_venues
            .iter()
            .all(|(_, v, _)| v.has_volume && v.volume_usd > 0.0);
        let mut weight_sum = 0.0;
        let mut norm_cut = 0.0;
        let mut norm_hold = 0.0;
        let mut norm_hike = 0.0;
        for (_, v, v_total) in &valid_venues {
            let w = if all_have_volume { v.volume_usd } else { 1.0 };
            weight_sum += w;
            norm_cut += w * (v.cut_sum / v_total);
            norm_hold += w * (v.hold_sum / v_total);
            norm_hike += w * (v.hike_sum / v_total);
        }
        if weight_sum <= 0.0 {
            continue;
        }
        let shares = [
            norm_cut / weight_sum,
            norm_hold / weight_sum,
            norm_hike / weight_sum,
        ];
        let [cut_pct, hold_pct, hike_pct] = round_shares_to_100_pct(shares);
        let dominant_outcome = if cut_pct >= 50.0 {
            FedDominantOutcome::Cut
        } else if hold_pct >= 50.0 {
            FedDominantOutcome::Hold
        } else if hike_pct >= 50.0 {
            FedDominantOutcome::Hike
        } else {
            FedDominantOutcome::Split
        };
        out.push(ImpliedFedMeetingPath {
            meeting: format!("{} {year}", month_short_name(month)),
            cut_prob_pct: cut_pct,
            hold_prob_pct: hold_pct,
            hike_prob_pct: hike_pct,
            contract_count: total_contracts,
            venues: valid_venues
                .into_iter()
                .map(|(k, _, _)| k.clone())
                .collect(),
            dominant_outcome,
        });
    }
    out
}

fn is_past_fomc_meeting(year: i32, month: u32, today: NaiveDate) -> bool {
    let cur_ym = (today.year(), today.month());
    if (year, month) < cur_ym {
        return true;
    }
    if (year, month) == cur_ym
        && let Some(decision_date) = fomc_decision_date_for_month(year, month)
    {
        return decision_date < today;
    }
    false
}

/// Rounds three non-negative probability shares summing to 1.0 into two-decimal percentages
/// summing to exactly 100.00 using Hamilton's largest-remainder method.
fn round_shares_to_100_pct(shares: [f64; 3]) -> [f64; 3] {
    let sum: f64 = shares.iter().map(|s| s.max(0.0)).sum();
    if sum <= 0.0 {
        return [0.0, 0.0, 0.0];
    }
    let scaled: [f64; 3] = shares.map(|s| (s.max(0.0) / sum) * 10_000.0);
    let mut bp: [i64; 3] = scaled.map(|v| v.floor() as i64);
    let mut rem = 10_000_i64 - (bp[0] + bp[1] + bp[2]);
    let mut order: Vec<usize> = (0..3).filter(|&i| scaled[i] > 0.0).collect();
    order.sort_by(|&a, &b| {
        let frac_a = scaled[a] - bp[a] as f64;
        let frac_b = scaled[b] - bp[b] as f64;
        frac_b
            .total_cmp(&frac_a)
            .then_with(|| scaled[b].total_cmp(&scaled[a]))
    });
    for idx in order {
        if rem <= 0 {
            break;
        }
        bp[idx] += 1;
        rem -= 1;
    }
    bp.map(|v| round2(v as f64 / 100.0))
}

fn is_fomc_rate_decision_contract(m: &PredictionMarketCandidate) -> bool {
    let text = format!("{} {}", m.title, m.external_id).to_ascii_lowercase();
    let mentions_fed = text.contains("fed")
        || text.contains("fomc")
        || text.contains("interest rate")
        || text.contains("kxfed");
    if !mentions_fed {
        return false;
    }
    // Reject cumulative annual count, range/level, or non-meeting contracts so they cannot
    // pollute a single FOMC meeting's normalized Cut / Hold / Hike distribution.
    const NON_MEETING_MARKERS: &[&str] = &[
        "how many",
        "times",
        "total cuts",
        "total hikes",
        "by end of",
        "by the end of",
        "before ",
        "terminal rate",
        "emergency",
        "target range",
        "upper bound",
        "lower bound",
        "rate above",
        "rate below",
        "above ",
        "below ",
        "between ",
        "bps total",
    ];
    if NON_MEETING_MARKERS
        .iter()
        .any(|marker| text.contains(marker))
    {
        return false;
    }
    text.contains("cut")
        || text.contains("hike")
        || text.contains("decrease")
        || text.contains("increase")
        || text.contains("no change")
        || text.contains("unchanged")
        || text.contains("hold")
        || text.contains("pause")
        || text.contains("bps")
}

fn classify_fed_action(title: &str, external_id: &str) -> Option<FedActionBucket> {
    let low = format!("{title} {external_id}").to_ascii_lowercase();
    let has_zero_bps = low.contains(" 0 bps")
        || low.contains(" 0bps")
        || low.starts_with("0 bps")
        || low.starts_with("0bps");
    if low.contains("no change")
        || low.contains("no cut")
        || low.contains("0 cut")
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
    if low.contains("hike")
        || low.contains("increase")
        || low.contains("raise")
        || low.contains("-h25")
        || low.contains("-h50")
    {
        return Some(FedActionBucket::Hike);
    }
    if low.contains("cut")
        || low.contains("decrease")
        || low.contains("lower rate")
        || low.contains("lower interest")
        || low.contains("reduce")
        || low.contains("-c25")
        || low.contains("-c50")
    {
        return Some(FedActionBucket::Cut);
    }
    None
}

/// Month words shared by meeting-title extraction (Kalshi and Polymarket).
const MONTH_WORDS: &[(&str, u32)] = &[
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

fn extract_meeting_year_month(m: &PredictionMarketCandidate) -> Option<(i32, u32)> {
    let lower = m.title.to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let title_month = MONTH_WORDS
        .iter()
        .find_map(|(name, num)| tokens.contains(name).then_some(*num));
    let title_year = tokens
        .iter()
        .find_map(|t| t.parse::<i32>().ok().filter(|y| (2024..=2035).contains(y)));

    if let (Some(y), Some(mo)) = (title_year, title_month) {
        return Some((y, mo));
    }

    // Parse Kalshi-style meeting codes in `external_id` (e.g., `KXFEDDECISION-26JUN-C25`).
    let id_lower = m.external_id.to_ascii_lowercase();
    for seg in id_lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        if seg.len() == 5
            && let Ok(yy) = seg[..2].parse::<i32>()
            && (24..=35).contains(&yy)
            && let Some(&(_, mo)) = MONTH_WORDS.iter().find(|&&(name, _)| name == &seg[2..])
        {
            return Some((2000 + yy, mo));
        }
    }

    // Only use `end_date` to supply a missing year when an explicit meeting month was named;
    // never invent a meeting month from a year-end `end_date`.
    if let Some(mo) = title_month
        && let Some(end_date) = m.end_date.as_deref()
        && let Ok(dt) = DateTime::parse_from_rfc3339(end_date)
    {
        return Some((title_year.unwrap_or(dt.year()), mo));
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
    #[schemars(
        description = "Consensus YES probability (0..100%), volume-weighted across venues when merged."
    )]
    pub consensus_prob_pct: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Absolute cross-venue probability spread in percentage points when matched across Polymarket and Kalshi."
    )]
    pub spread_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub polymarket_prob_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kalshi_prob_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Combined reported volume across matched venues (Polymarket: USD traded; Kalshi: payout notional, $1/contract on standard binaries)."
    )]
    pub total_volume_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_date: Option<String>,
    pub venues: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub urls: Vec<String>,
    #[serde(default)]
    pub is_wide_spread: bool,
}

/// Merges equivalent Kalshi and Polymarket macro contracts into single rows displaying the
/// consensus probability and cross-venue spread (`Δ X.X pp`).
pub fn merge_cross_venue_macro_markets(
    polymarket: &[PredictionMarketCandidate],
    kalshi: &[PredictionMarketCandidate],
) -> Vec<CrossVenueMacroMarket> {
    struct PreparedKalshi<'a> {
        cat: &'a str,
        prob: f64,
        sig: MacroEventSignature,
    }
    let prepared_kalshi: Vec<Option<PreparedKalshi<'_>>> = kalshi
        .iter()
        .map(|km| {
            let prob = km
                .yes_prob
                .filter(|p| p.is_finite() && (0.0..=1.0).contains(p))?;
            let cat = km.matched_query.as_deref().unwrap_or("Macro");
            let sig = macro_event_signature(&km.title, km.end_date.as_deref());
            Some(PreparedKalshi { cat, prob, sig })
        })
        .collect();
    let mut used_kalshi = vec![false; kalshi.len()];
    let mut out = Vec::new();

    for pm in polymarket {
        let Some(pm_prob) = pm
            .yes_prob
            .filter(|p| p.is_finite() && (0.0..=1.0).contains(p))
        else {
            continue;
        };
        let pm_cat = pm.matched_query.as_deref().unwrap_or("Macro");
        let pm_sig = macro_event_signature(&pm.title, pm.end_date.as_deref());

        let best_match = prepared_kalshi
            .iter()
            .enumerate()
            .filter_map(|(idx, prep_opt)| {
                if used_kalshi[idx] {
                    return None;
                }
                let prep = prep_opt.as_ref()?;
                if prep.cat != pm_cat {
                    return None;
                }
                let score = macro_event_match_score(&pm_sig, &prep.sig)?;
                Some((idx, score, prep.prob, &kalshi[idx]))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));

        if let Some((idx, _, km_prob, km)) = best_match {
            used_kalshi[idx] = true;
            let pm_vol = pm.volume_usd.filter(|v| v.is_finite() && *v > 0.0);
            let km_vol = km.volume_usd.filter(|v| v.is_finite() && *v > 0.0);
            // Volume-weight only when both venues report positive volume; otherwise equal-weight
            // so a missing volume on one venue does not collapse its weight to 1/(vol+1).
            let consensus = match (pm_vol, km_vol) {
                (Some(w_pm), Some(w_km)) => ((pm_prob * w_pm) + (km_prob * w_km)) / (w_pm + w_km),
                _ => (pm_prob + km_prob) / 2.0,
            };
            let spread_pp = round2((pm_prob - km_prob).abs() * 100.0);
            let total_vol = match (
                pm.volume_usd.filter(|v| v.is_finite() && *v >= 0.0),
                km.volume_usd.filter(|v| v.is_finite() && *v >= 0.0),
            ) {
                (Some(a), Some(b)) => Some(round2(a + b)),
                (Some(a), None) | (None, Some(a)) => Some(round2(a)),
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
                is_wide_spread: spread_pp >= 5.0,
            });
        } else {
            out.push(CrossVenueMacroMarket {
                category: pm_cat.to_string(),
                title: pm.title.clone(),
                consensus_prob_pct: round2(pm_prob * 100.0),
                spread_pp: None,
                polymarket_prob_pct: Some(round2(pm_prob * 100.0)),
                kalshi_prob_pct: None,
                total_volume_usd: pm
                    .volume_usd
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .map(round2),
                end_date: pm.end_date.clone(),
                venues: vec!["polymarket".to_string()],
                urls: pm.url.clone().into_iter().collect(),
                is_wide_spread: false,
            });
        }
    }

    for (idx, km) in kalshi.iter().enumerate() {
        if used_kalshi[idx] {
            continue;
        }
        let Some(km_prob) = km
            .yes_prob
            .filter(|p| p.is_finite() && (0.0..=1.0).contains(p))
        else {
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
            total_volume_usd: km
                .volume_usd
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(round2),
            end_date: km.end_date.clone(),
            venues: vec!["kalshi".to_string()],
            urls: km.url.clone().into_iter().collect(),
            is_wide_spread: false,
        });
    }

    out.sort_by(|a, b| {
        // zero-fill: sort-ordering only; missing volume sorts last
        b.total_volume_usd
            // zero-fill: same, comparison side
            .unwrap_or(0.0)
            .total_cmp(&a.total_volume_usd.unwrap_or(0.0))
    });
    out
}

struct MacroEventSignature {
    tokens: BTreeSet<String>,
    year: Option<i32>,
    topic: Option<&'static str>,
    /// Meeting month named in the title, if any.
    month: Option<u32>,
    /// "in" (that meeting) vs "by"/"before" (cumulative) before the month word.
    month_qualifier: Option<&'static str>,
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
    let (month, month_qualifier) = raw_tokens
        .iter()
        .enumerate()
        .find_map(|(i, t)| {
            MONTH_WORDS
                .iter()
                .find(|&&(name, _)| name == t.as_str())
                .map(|&(_, mo)| {
                    let qual = if i > 0 {
                        match raw_tokens[i - 1].as_str() {
                            "by" | "before" => Some("by"),
                            "in" | "during" => Some("in"),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    (Some(mo), qual)
                })
        })
        .unwrap_or((None, None));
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
        month,
        month_qualifier,
    }
}

fn macro_event_match_score(a: &MacroEventSignature, b: &MacroEventSignature) -> Option<f64> {
    if a.year != b.year {
        return None;
    }
    if a.topic.is_some() && b.topic.is_some() && a.topic != b.topic {
        return None;
    }
    // Fed/GDP/recession meeting contracts must agree on horizon:
    // month-scoped vs full-year, different months, or "in June" vs "by June"
    // are different questions and must never fuse into one consensus row.
    if let (Some(ta), Some(tb)) = (a.topic, b.topic)
        && matches!(ta, "fed" | "gdp" | "recession")
        && ta == tb
        && (a.month != b.month || a.month_qualifier != b.month_qualifier)
    {
        return None;
    }
    let (jaccard, containment) = crate::sources::token_overlap(&a.tokens, &b.tokens);
    // Same US recession year with matching horizon (both full-year or same month)
    if matches!(a.topic, Some("recession"))
        && a.topic == b.topic
        && a.year.is_some()
        && (jaccard >= 0.40 || containment >= 0.60)
    {
        return Some(jaccard.max(0.8));
    }
    if jaccard >= 0.55 || (containment >= 0.75 && a.tokens.len().min(b.tokens.len()) >= 3) {
        Some(jaccard.max(containment * 0.9))
    } else {
        None
    }
}
