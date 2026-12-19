use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Datelike, NaiveDate};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::db::repo::LinkBasis;
use crate::sources::polymarket::PredictionMarketCandidate;

use super::{
    CompactTable, FedDominantOutcome, MetricStatus, PREDICTION_MAX_SPREAD_PP,
    PREDICTION_MIN_LIQUIDITY_USD, round2,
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
                "no prediction markets linked; run cvc search-markets and cvc link".to_string(),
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
pub(super) fn effective_liquidity_usd(m: &LinkedMarketStats) -> Option<f64> {
    [m.liquidity_usd, m.open_interest_usd, m.volume_usd]
        .into_iter()
        .flatten()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .max_by(f64::total_cmp)
}

#[must_use]
pub(super) fn passes_liquidity_gate(m: &LinkedMarketStats) -> bool {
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
                .or_else(|| {
                    end_date
                        .trim()
                        .get(..10)
                        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
                })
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

        // Equal-weight valid venues so Kalshi payout notional ($1/contract) cannot
        // outweigh Polymarket cash USD volume on incommensurable units.
        let mut weight_sum = 0.0;
        let mut norm_cut = 0.0;
        let mut norm_hold = 0.0;
        let mut norm_hike = 0.0;
        for (_, v, v_total) in &valid_venues {
            let w = 1.0;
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
        let dominant_outcome = if cut_pct > 50.0 {
            FedDominantOutcome::Cut
        } else if hold_pct > 50.0 {
            FedDominantOutcome::Hold
        } else if hike_pct > 50.0 {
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
    super::macro_metrics::is_fomc_year_month_past(year, month, today)
}

/// Rounds three non-negative probability shares summing to 1.0 into two-decimal percentages
/// summing to exactly 100.00 using Hamilton's largest-remainder method.
fn round_shares_to_100_pct(shares: [f64; 3]) -> [f64; 3] {
    let sum: f64 = shares.iter().map(|s| s.max(0.0)).sum();
    if sum <= 0.0 {
        return [0.0, 0.0, 0.0];
    }
    let scaled: [f64; 3] = shares.map(|s| (s.max(0.0) / sum) * 10_000.0);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "normalized shares are scaled into 0.0..=10_000.0"
    )]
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

fn match_month_token(orig_tokens: &[&str], idx: usize) -> Option<u32> {
    let raw = orig_tokens[idx];
    let lower = raw.to_ascii_lowercase();
    let (_, mo) = MONTH_WORDS.iter().find(|&&(name, _)| name == lower.as_str())?;
    if lower == "may" {
        let is_cap_mid_sentence =
            idx > 0 && raw.chars().next().is_some_and(char::is_uppercase);
        let prev_is_cue = idx.checked_sub(1).is_some_and(|p| {
            let pw = orig_tokens[p].to_ascii_lowercase();
            matches!(
                pw.as_str(),
                "in" | "by"
                    | "before"
                    | "after"
                    | "during"
                    | "at"
                    | "of"
                    | "for"
                    | "through"
                    | "until"
                    | "on"
            ) || pw.parse::<u32>().is_ok_and(|d| (1..=31).contains(&d))
        });
        let next_is_cue = orig_tokens.get(idx + 1).is_some_and(|nw_raw| {
            let nw = nw_raw.to_ascii_lowercase();
            matches!(nw.as_str(), "fomc" | "meeting")
                || nw
                    .parse::<i32>()
                    .is_ok_and(|n| (1..=31).contains(&n) || (2020..=2099).contains(&n))
        });
        if !is_cap_mid_sentence && !prev_is_cue && !next_is_cue {
            return None;
        }
    }
    Some(*mo)
}

fn extract_meeting_year_month(m: &PredictionMarketCandidate) -> Option<(i32, u32)> {
    let orig_tokens: Vec<&str> = m
        .title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let title_month = (0..orig_tokens.len()).find_map(|i| match_month_token(&orig_tokens, i));
    let title_year = orig_tokens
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
        && let Some(end_year) = DateTime::parse_from_rfc3339(end_date)
            .ok()
            .map(|dt| dt.year())
            .or_else(|| {
                end_date
                    .get(..10)
                    .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
                    .map(|d| d.year())
            })
    {
        return Some((title_year.unwrap_or(end_year), mo));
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
    description = "Macro prediction-market row merging equivalent Kalshi and Polymarket contracts to show equal-weighted consensus probability and cross-venue spread."
)]
pub struct CrossVenueMacroMarket {
    pub category: String,
    pub title: String,
    #[schemars(
        description = "Consensus YES probability (0..100%), equal-weighted across venues when merged."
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Polymarket cumulative USD cash traded, when present.")]
    pub polymarket_volume_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Kalshi cumulative payout notional USD ($1/contract on standard binaries), when present."
    )]
    pub kalshi_notional_volume_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Reported single-venue volume (Polymarket USD traded or Kalshi payout notional); omitted on cross-venue rows so distinct units are never summed."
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

/// Estimates comparable cash-equivalent volume for sort ordering only, scaling Kalshi
/// $1-payout notional by its implied YES probability so low-probability notional does
/// not outrank higher-cash Polymarket contracts.
pub(crate) fn cross_venue_sort_volume(m: &CrossVenueMacroMarket) -> f64 {
    let pm_cash = m
        .polymarket_volume_usd
        .filter(|v| v.is_finite() && *v >= 0.0)
        // zero-fill: sort-ordering only; missing volume sorts last
        .unwrap_or(0.0);
    let km_cash = m
        .kalshi_notional_volume_usd
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map_or(0.0, |notional| {
            let price = m
                .kalshi_prob_pct
                .filter(|p| p.is_finite())
                .map_or(0.5, |p| (p / 100.0).clamp(0.05, 0.95));
            notional * price
        });
    if pm_cash > 0.0 || km_cash > 0.0 {
        pm_cash + km_cash
    } else {
        m.total_volume_usd
            .filter(|v| v.is_finite() && *v >= 0.0)
            // zero-fill: sort-ordering only; missing volume sorts last
            .unwrap_or(0.0)
    }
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
            let pm_vol = pm
                .volume_usd
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(round2);
            let km_vol = km
                .volume_usd
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(round2);
            // Equal-weight across Polymarket and Kalshi because Polymarket reports USD cash
            // traded while Kalshi reports $1-payout notional, which are incommensurable.
            let consensus = (pm_prob + km_prob) / 2.0;
            let spread_pp = round2((pm_prob - km_prob).abs() * 100.0);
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
                polymarket_volume_usd: pm_vol,
                kalshi_notional_volume_usd: km_vol,
                total_volume_usd: None,
                end_date: pm.end_date.clone().or_else(|| km.end_date.clone()),
                venues: vec!["polymarket".to_string(), "kalshi".to_string()],
                urls,
                is_wide_spread: spread_pp >= 5.0,
            });
        } else {
            let pm_vol = pm
                .volume_usd
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(round2);
            out.push(CrossVenueMacroMarket {
                category: pm_cat.to_string(),
                title: pm.title.clone(),
                consensus_prob_pct: round2(pm_prob * 100.0),
                spread_pp: None,
                polymarket_prob_pct: Some(round2(pm_prob * 100.0)),
                kalshi_prob_pct: None,
                polymarket_volume_usd: pm_vol,
                kalshi_notional_volume_usd: None,
                total_volume_usd: pm_vol,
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
        let km_vol = km
            .volume_usd
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(round2);
        out.push(CrossVenueMacroMarket {
            category: km_cat.to_string(),
            title: km.title.clone(),
            consensus_prob_pct: round2(km_prob * 100.0),
            spread_pp: None,
            polymarket_prob_pct: None,
            kalshi_prob_pct: Some(round2(km_prob * 100.0)),
            polymarket_volume_usd: None,
            kalshi_notional_volume_usd: km_vol,
            total_volume_usd: km_vol,
            end_date: km.end_date.clone(),
            venues: vec!["kalshi".to_string()],
            urls: km.url.clone().into_iter().collect(),
            is_wide_spread: false,
        });
    }

    out.sort_by(|a, b| cross_venue_sort_volume(b).total_cmp(&cross_venue_sort_volume(a)));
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
            end_date.and_then(|d| {
                use chrono::Datelike;
                DateTime::parse_from_rfc3339(d)
                    .ok()
                    .map(|dt| dt.year())
                    .or_else(|| {
                        d.get(..10)
                            .and_then(|p| NaiveDate::parse_from_str(p, "%Y-%m-%d").ok())
                            .map(|nd| nd.year())
                    })
            })
        });
    let orig_tokens: Vec<&str> = title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let (month, month_qualifier) = (0..orig_tokens.len())
        .find_map(|i| {
            match_month_token(&orig_tokens, i).map(|mo| {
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

#[cfg(test)]
#[expect(
    clippy::too_many_lines,
    reason = "test fixtures and scenario assertions exceed production line budget"
)]
mod tests {
    use super::*;
    use crate::sources::polymarket::MarketSignals;

    fn mk_candidate(
        venue: &str,
        id: &str,
        title: &str,
        prob: f64,
        vol: Option<f64>,
        end_date: Option<&str>,
    ) -> PredictionMarketCandidate {
        PredictionMarketCandidate {
            venue: venue.to_string(),
            external_id: id.to_string(),
            title: title.to_string(),
            yes_prob: Some(prob),
            volume_usd: vol,
            end_date: end_date.map(str::to_string),
            url: None,
            matched_query: Some("Macro".to_string()),
            signals: MarketSignals::default(),
            sibling_count: 0,
        }
    }

    #[test]
    fn classify_fed_action_adversarial_table_and_year_boundaries() {
        let cases: &[(&str, &str, Option<FedActionBucket>)] = &[
            (
                "Fed cuts rates by 25 bps in June 2026?",
                "pm-c25",
                Some(FedActionBucket::Cut),
            ),
            (
                "FOMC decrease by 50 bps",
                "pm-dec",
                Some(FedActionBucket::Cut),
            ),
            (
                "Fed to lower rate in Sept 2026",
                "pm-low",
                Some(FedActionBucket::Cut),
            ),
            (
                "Fed to lower interest rates",
                "pm-low-int",
                Some(FedActionBucket::Cut),
            ),
            ("FOMC reduce rates", "pm-red", Some(FedActionBucket::Cut)),
            (
                "Fed rate decision",
                "KXFEDDECISION-26JUN-C25",
                Some(FedActionBucket::Cut),
            ),
            (
                "Fed rate decision",
                "KXFEDDECISION-26JUN-C50",
                Some(FedActionBucket::Cut),
            ),
            (
                "Fed hike in July 2026?",
                "pm-hike",
                Some(FedActionBucket::Hike),
            ),
            (
                "Fed to increase rates by 25 bps",
                "pm-inc",
                Some(FedActionBucket::Hike),
            ),
            ("FOMC raise rates", "pm-raise", Some(FedActionBucket::Hike)),
            (
                "Fed rate decision",
                "KXFEDDECISION-26JUN-H25",
                Some(FedActionBucket::Hike),
            ),
            (
                "Fed rate decision",
                "KXFEDDECISION-26JUN-H50",
                Some(FedActionBucket::Hike),
            ),
            (
                "Fed no change in June 2026?",
                "pm-nc",
                Some(FedActionBucket::Hold),
            ),
            (
                "Fed no cut in June 2026?",
                "pm-nocut",
                Some(FedActionBucket::Hold),
            ),
            ("0 cut at June FOMC", "pm-0cut", Some(FedActionBucket::Hold)),
            ("0 bps move at FOMC", "pm-0bps", Some(FedActionBucket::Hold)),
            (
                "Fed 0bps change",
                "pm-0bps-nospace",
                Some(FedActionBucket::Hold),
            ),
            (
                "Rates unchanged in June 2026",
                "pm-unch",
                Some(FedActionBucket::Hold),
            ),
            (
                "Fed hold rates in June 2026",
                "pm-hold",
                Some(FedActionBucket::Hold),
            ),
            (
                "FOMC hold interest rates",
                "pm-hi",
                Some(FedActionBucket::Hold),
            ),
            (
                "Fed leave rates steady",
                "pm-leave",
                Some(FedActionBucket::Hold),
            ),
            (
                "Fed maintain target",
                "pm-maint",
                Some(FedActionBucket::Hold),
            ),
            ("FOMC pause", "pm-pause", Some(FedActionBucket::Hold)),
            (
                "Fed decision",
                "KXFEDDECISION-26JUN-HOLD",
                Some(FedActionBucket::Hold),
            ),
            (
                "Fed decision",
                "KXFEDDECISION-26JUN-H0",
                Some(FedActionBucket::Hold),
            ),
            // Malformed or ambiguous contracts must return None.
            ("Fed decision in June 2026", "pm-ambig", None),
            ("", "", None),
            ("US CPI YoY above 3.0%", "pm-cpi", None),
        ];
        for (title, id, expected) in cases {
            assert_eq!(
                classify_fed_action(title, id),
                *expected,
                "classify_fed_action({title:?}, {id:?})"
            );
        }

        // Non-decision contracts must be rejected by is_fomc_rate_decision_contract,
        // and duplicate month names across year boundaries (Jan 2026 vs Jan 2027) must stay distinct.
        let as_of = NaiveDate::from_ymd_opt(2025, 12, 1);
        let candidates = vec![
            // Non-decision contracts (should all be skipped):
            mk_candidate(
                "polymarket",
                "how-many",
                "How many Fed rate cuts in 2026?",
                0.50,
                Some(500_000.0),
                Some("2026-12-31T23:59:00Z"),
            ),
            mk_candidate(
                "polymarket",
                "by-end",
                "Fed rate cut by end of 2026?",
                0.80,
                Some(500_000.0),
                Some("2026-12-31T23:59:00Z"),
            ),
            mk_candidate(
                "polymarket",
                "range",
                "Fed target range 4.00-4.25% in Jan 2026?",
                0.60,
                Some(500_000.0),
                Some("2026-01-31T23:59:00Z"),
            ),
            mk_candidate(
                "polymarket",
                "term",
                "Fed terminal rate below 3.5%?",
                0.40,
                Some(500_000.0),
                Some("2026-12-31T23:59:00Z"),
            ),
            mk_candidate(
                "polymarket",
                "emerg",
                "Emergency Fed rate cut before Jan 2026?",
                0.05,
                Some(500_000.0),
                Some("2026-01-31T23:59:00Z"),
            ),
            // Valid Jan 2026 meeting:
            mk_candidate(
                "polymarket",
                "jan26-cut",
                "Fed cuts rates in January 2026?",
                0.20,
                Some(100_000.0),
                Some("2026-01-29T19:00:00Z"),
            ),
            mk_candidate(
                "polymarket",
                "jan26-hold",
                "Fed no change in January 2026?",
                0.80,
                Some(100_000.0),
                Some("2026-01-29T19:00:00Z"),
            ),
            // Valid Jan 2027 meeting (same month name across year boundary):
            mk_candidate(
                "polymarket",
                "jan27-cut",
                "Fed cuts rates in January 2027?",
                0.70,
                Some(100_000.0),
                Some("2027-01-28T19:00:00Z"),
            ),
            mk_candidate(
                "polymarket",
                "jan27-hold",
                "Fed no change in January 2027?",
                0.30,
                Some(100_000.0),
                Some("2027-01-28T19:00:00Z"),
            ),
        ];
        let path = compute_implied_fed_path_as_of(&candidates, as_of);
        assert_eq!(
            path.len(),
            2,
            "Jan 2026 and Jan 2027 must remain separate: {path:?}"
        );
        assert_eq!(path[0].meeting, "Jan 2026");
        assert_eq!(path[0].cut_prob_pct, 20.0);
        assert_eq!(path[1].meeting, "Jan 2027");
        assert_eq!(path[1].cut_prob_pct, 70.0);
    }

    #[test]
    fn cross_venue_consensus_and_sort_are_not_skewed_by_kalshi_payout_notional() {
        // Polymarket ($100k cash traded, p=0.10) vs Kalshi ($1M payout notional, p=0.20):
        // Equal-weight consensus must be 15.0%, NOT Kalshi-notional-weighted ~19.09%.
        let poly = vec![
            mk_candidate(
                "polymarket",
                "pm-rec",
                "US Recession in 2026?",
                0.10,
                Some(100_000.0),
                Some("2026-12-31T23:59:00Z"),
            ),
            mk_candidate(
                "polymarket",
                "pm-cpi",
                "US CPI above 3% in 2026?",
                0.40,
                Some(200_000.0),
                Some("2026-12-31T23:59:00Z"),
            ),
        ];
        let kalshi = vec![
            mk_candidate(
                "kalshi",
                "KXREC-26",
                "Will the US enter a recession in 2026?",
                0.20,
                Some(1_000_000.0),
                Some("2026-12-31T23:59:00Z"),
            ),
            // Low-probability (5%) Kalshi contract with $500k payout notional (~$25k cash)
            // must sort BELOW the $200k Polymarket contract.
            mk_candidate(
                "kalshi",
                "KXHIKE-26",
                "Fed hike above 6% in 2026?",
                0.05,
                Some(500_000.0),
                Some("2026-12-31T23:59:00Z"),
            ),
        ];
        let merged = merge_cross_venue_macro_markets(&poly, &kalshi);
        let rec = merged
            .iter()
            .find(|m| m.title.contains("Recession"))
            .expect("recession row");
        assert!(
            (rec.consensus_prob_pct - 15.0).abs() < 1e-6,
            "expected equal-weight 15.0%, got {}",
            rec.consensus_prob_pct
        );
        assert_eq!(rec.polymarket_volume_usd, Some(100_000.0));
        assert_eq!(rec.kalshi_notional_volume_usd, Some(1_000_000.0));
        assert_eq!(rec.total_volume_usd, None);

        let cpi_pos = merged
            .iter()
            .position(|m| m.title.contains("CPI"))
            .expect("cpi row");
        let hike_pos = merged
            .iter()
            .position(|m| m.title.contains("Fed hike"))
            .expect("kalshi hike row");
        assert!(
            cpi_pos < hike_pos,
            "$200k cash Polymarket contract should sort ahead of 5%-prob $500k payout-notional Kalshi contract: {merged:?}"
        );
    }

    #[test]
    fn implied_fed_path_equal_weights_polymarket_and_kalshi_venues() {
        let as_of = NaiveDate::from_ymd_opt(2026, 1, 1);
        let candidates = vec![
            mk_candidate(
                "polymarket",
                "pm-c",
                "Fed cuts rates in June 2026?",
                0.80,
                Some(100_000.0),
                Some("2026-06-17T18:00:00Z"),
            ),
            mk_candidate(
                "polymarket",
                "pm-h",
                "Fed no change in June 2026?",
                0.20,
                Some(100_000.0),
                Some("2026-06-17T18:00:00Z"),
            ),
            mk_candidate(
                "kalshi",
                "KXFEDDECISION-26JUN-C25",
                "Fed cut 25bps?",
                0.20,
                Some(10_000_000.0),
                Some("2026-06-17T18:00:00Z"),
            ),
            mk_candidate(
                "kalshi",
                "KXFEDDECISION-26JUN-H0",
                "Fed no change?",
                0.80,
                Some(10_000_000.0),
                Some("2026-06-17T18:00:00Z"),
            ),
        ];
        let path = compute_implied_fed_path_as_of(&candidates, as_of);
        assert_eq!(path.len(), 1);
        assert_eq!(path[0].cut_prob_pct, 50.0);
        assert_eq!(path[0].hold_prob_pct, 50.0);
    }

    #[test]
    fn implied_fed_path_filters_non_rfc3339_expired_end_date() {
        let as_of = Some(NaiveDate::from_ymd_opt(2026, 4, 1).unwrap());
        let candidates = vec![
            mk_candidate(
                "polymarket",
                "pm-exp-cut",
                "Fed cuts rates in March 2026?",
                0.70,
                Some(100_000.0),
                Some("2026-03-18 18:00:00"),
            ),
            mk_candidate(
                "polymarket",
                "pm-exp-hold",
                "Fed no change in March 2026?",
                0.30,
                Some(100_000.0),
                Some("2026-03-18 18:00:00"),
            ),
        ];
        assert!(compute_implied_fed_path_as_of(&candidates, as_of).is_empty());
    }

    #[test]
    fn modal_may_is_not_parsed_as_month_five() {
        let modal = mk_candidate(
            "polymarket",
            "pm-oct",
            "Will the Fed cut rates, or may inflation stay high in October 2026?",
            0.5,
            Some(50_000.0),
            Some("2026-10-31T00:00:00Z"),
        );
        assert_eq!(extract_meeting_year_month(&modal), Some((2026, 10)));

        let month_may = mk_candidate(
            "polymarket",
            "pm-may",
            "Will the Fed cut rates in May 2026?",
            0.5,
            Some(50_000.0),
            Some("2026-05-15T00:00:00Z"),
        );
        assert_eq!(extract_meeting_year_month(&month_may), Some((2026, 5)));
    }
}
