use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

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
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Auto-discovered unlinked Polymarket/Kalshi candidate contracts (matched by ticker, SEC company name, or recurring news catalysts) shown when linked_count is 0; call link_prediction_market to track 7d shifts."
    )]
    pub candidate_markets: Option<CompactTable>,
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
            candidate_markets: None,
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
        candidate_markets: None,
    }
}

fn is_liquid_quote(m: &LinkedMarketStats) -> bool {
    m.yes_prob_pct.is_some()
        && m.volume_usd
            .is_some_and(|v| v >= PREDICTION_MIN_LIQUIDITY_USD)
        && m.spread_pp.is_some_and(|s| s <= PREDICTION_MAX_SPREAD_PP)
}

/// Attaches up to `max_items` auto-discovered unlinked prediction-market candidates to a
/// `PredictionMarketsStats` block when no contracts are manually linked yet.
pub fn attach_candidate_markets(
    stats: &mut PredictionMarketsStats,
    candidates: &[PredictionMarketCandidate],
    max_items: usize,
) {
    if stats.linked_count > 0 || candidates.is_empty() || max_items == 0 {
        return;
    }
    let rows: Vec<Vec<Value>> = candidates
        .iter()
        .take(max_items)
        .map(|c| {
            vec![
                json!(c.venue),
                json!(c.external_id),
                json!(c.title),
                json!(c.yes_prob.map(|p| round2(p * 100.0))),
                json!(c.volume_usd.map(round2)),
                json!(c.matched_query.as_deref().unwrap_or("")),
            ]
        })
        .collect();
    let count = rows.len();
    stats.candidate_markets = Some(CompactTable::new(
        &[
            "venue",
            "external_id",
            "title",
            "yes_prob_pct",
            "volume_usd",
            "matched_query",
        ],
        rows,
    ));
    stats.reason = Some(format!(
        "no prediction markets linked; showing {count} auto-discovered unlinked candidate(s) (call link_prediction_market to track 7d shifts)"
    ));
}
