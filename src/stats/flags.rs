use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{
    AnalystRatingStats, EpsRevisionStats, FinraShortStats, InsiderStats, MetricStatus,
    NewsVelocityStats, PredictionMarketsStats, RetailChatterStats, ValuationStats,
    WikiSpikeContext, WikiStats, round2,
};

#[derive(Debug, Default, Clone, Copy)]
pub struct EmpiricalFlagInputs<'a> {
    pub wiki: Option<&'a WikiStats>,
    pub finra: Option<&'a FinraShortStats>,
    pub insiders: Option<&'a InsiderStats>,
    pub prediction_markets: Option<&'a PredictionMarketsStats>,
    pub analyst_ratings: Option<&'a AnalystRatingStats>,
    pub news_velocity: Option<&'a NewsVelocityStats>,
    pub retail_chatter: Option<&'a RetailChatterStats>,
    pub valuation: Option<&'a ValuationStats>,
    pub eps_revisions: Option<&'a EpsRevisionStats>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DossierSnapshot {
    pub scanned_at_utc: String,
    pub empirical_flags: Vec<String>,
    pub quote_price_usd: Option<f64>,
    pub wiki_percentile_90d: Option<f64>,
    pub wiki_ratio_7d_to_90d_median: Option<f64>,
    pub finra_short_percentile_90d: Option<f64>,
    pub finra_short_10d_avg_pct: Option<f64>,
    pub insider_discretionary_buys_usd: Option<f64>,
    pub insider_discretionary_buyers: Option<usize>,
    pub insider_other_sells_usd: Option<f64>,
    pub insider_plan_10b5_1_sells_usd: Option<f64>,
    pub analyst_buy_pct: Option<f64>,
    #[serde(default)]
    pub news_velocity_pctl_90d: Option<f64>,
    #[serde(default)]
    pub pe_ttm: Option<f64>,
    #[serde(default)]
    pub fcf_yield_pct: Option<f64>,
    #[serde(default)]
    pub retail_chatter_rank: Option<i64>,
    pub linked_market_yes_prob_pct: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Deterministic longitudinal diff comparing the current dossier against the previous snapshot stored in local SQLite."
)]
pub struct ScanChanges {
    #[schemars(
        description = "ISO-8601 UTC timestamp of the prior snapshot used as the comparison baseline."
    )]
    pub previous_scan_utc: String,
    #[schemars(
        description = "True when no flags, numeric metrics, or linked prediction-market probabilities changed since the previous scan."
    )]
    pub unchanged: bool,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    #[schemars(description = "Empirical flags newly triggered since the previous scan.")]
    pub flags_added: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    #[schemars(description = "Empirical flags that cleared since the previous scan.")]
    pub flags_removed: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty", default)]
    #[schemars(
        description = "Non-zero scalar metric deltas (current minus previous) keyed by metric name with unit suffix."
    )]
    pub metric_deltas: BTreeMap<String, f64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty", default)]
    #[schemars(
        description = "Non-zero linked prediction-market YES probability shifts in percentage points keyed by 'venue:external_id'."
    )]
    pub market_odds_deltas_pp: BTreeMap<String, f64>,
}

/// Unified entry point for emitting purely factual, sample-guarded empirical flags across
/// all attention, positioning, prediction-market, consensus, and valuation dimensions.
pub fn evaluate_empirical_flags(inputs: &EmpiricalFlagInputs<'_>) -> Vec<String> {
    let mut flags = Vec::new();

    if let Some(wiki) = inputs.wiki
        && wiki.status == MetricStatus::Ok
    {
        let suppressed = matches!(
            wiki.spike_context,
            Some(
                WikiSpikeContext::ObituaryOrBiography
                    | WikiSpikeContext::UnconfirmedCulturalOrBrand
            )
        );
        if !suppressed
            && (wiki.percentile_90d.unwrap_or(0.0) >= 90.0
                || wiki.ratio_7d_to_90d_median.unwrap_or(0.0) >= 1.75)
        {
            flags.push("wiki_attention_spike".to_string());
        }
    }

    if let Some(finra) = inputs.finra
        && finra.status == MetricStatus::Ok
        && let Some(p) = finra.percentile_90d
    {
        if p >= 90.0 {
            flags.push("finra_short_top_decile".to_string());
        } else if p <= 10.0 {
            flags.push("finra_short_bottom_decile".to_string());
        }
    }

    if let Some(insiders) = inputs.insiders
        && insiders.status == MetricStatus::Ok
    {
        if insiders.discretionary_buys.distinct_insiders >= 2 {
            flags.push("insider_cluster_buying".to_string());
        }
        if insiders.other_sells.tx_count >= 3 && insiders.discretionary_buys.tx_count == 0 {
            flags.push("insider_heavy_selling".to_string());
        }
    }

    if let Some(prediction_markets) = inputs.prediction_markets
        && prediction_markets.status == MetricStatus::Ok
        && let Some(d) = prediction_markets.max_abs_delta_7d_pp
        && d >= 10.0
    {
        flags.push("odds_sharp_move".to_string());
    }

    if let Some(r) = inputs.analyst_ratings
        && r.status == MetricStatus::Ok
        && let Some(buy_pct) = r.buy_pct
    {
        if buy_pct >= 85.0 {
            flags.push("analyst_crowded_buy".to_string());
        } else if buy_pct <= 25.0 {
            flags.push("analyst_crowded_sell_or_hold".to_string());
        }
    }

    if let Some(news_vel) = inputs.news_velocity
        && news_vel.status == MetricStatus::Ok
    {
        let clusters = news_vel.unique_clusters_3d.unwrap_or(0);
        let pubs = news_vel.distinct_publishers_3d.unwrap_or(0);
        let pctl = news_vel.percentile_90d.unwrap_or(0.0);
        let z = news_vel.log_mad_z.unwrap_or(0.0);
        let pois = news_vel.poisson_tail_p.unwrap_or(1.0);
        if clusters >= 4 && pubs >= 2 && pctl >= 95.0 && (z >= 2.5 || pois <= 0.005) {
            flags.push("news_volume_spike".to_string());
            if news_vel.catalyst_share_pct.unwrap_or(100.0) < 40.0 {
                flags.push("news_narrative_spike_no_catalyst".to_string());
            }
        }
    }

    if let Some(chatter) = inputs.retail_chatter
        && chatter.status == MetricStatus::Ok
    {
        let pctl_spike = chatter.percentile_90d.map(|p| p >= 90.0).unwrap_or(false);
        let rank_surge = match (chatter.rank, chatter.mentions_24h, chatter.mentions_24h_ago) {
            (Some(r), Some(m), Some(prev)) => r <= 25 && m >= (prev.max(10) * 2),
            _ => false,
        };
        if pctl_spike || rank_surge {
            flags.push("retail_chatter_spike".to_string());
        }
    }

    if let Some(val) = inputs.valuation
        && val.status == MetricStatus::Ok
    {
        let cheap_multiple = val.pe_ttm_5y_pctl.map(|p| p <= 20.0).unwrap_or(false)
            || val.pb_5y_pctl.map(|p| p <= 20.0).unwrap_or(false)
            || val.ev_ebitda_5y_pctl.map(|p| p <= 20.0).unwrap_or(false);
        let rich_multiple = val.pe_ttm_5y_pctl.map(|p| p >= 80.0).unwrap_or(false)
            || val.pb_5y_pctl.map(|p| p >= 80.0).unwrap_or(false)
            || val.ev_ebitda_5y_pctl.map(|p| p >= 80.0).unwrap_or(false);

        if cheap_multiple {
            flags.push("valuation_bottom_quintile_5y".to_string());
        }
        if rich_multiple {
            flags.push("valuation_top_quintile_5y".to_string());
        }

        if let Some(rev) = inputs.eps_revisions
            && rev.status == MetricStatus::Ok
        {
            let rising = rev.rev_30d_pct.map(|r| r >= 2.0).unwrap_or(false);
            let falling = rev.rev_30d_pct.map(|r| r <= -3.0).unwrap_or(false)
                || rev.rev_90d_pct.map(|r| r <= -5.0).unwrap_or(false);
            if cheap_multiple && rising {
                flags.push("valuation_dislocation_positive_revisions".to_string());
            } else if cheap_multiple && falling {
                flags.push("valuation_cheap_falling_estimates".to_string());
            }
            if rich_multiple && falling {
                flags.push("valuation_rich_falling_estimates".to_string());
            }
        }
    }

    flags
}

/// Computes a deterministic diff between a previous `DossierSnapshot` and the current one.
pub fn compute_scan_changes(prev: &DossierSnapshot, curr: &DossierSnapshot) -> ScanChanges {
    diff_snapshots(prev, curr).0
}

/// Computes `ScanChanges` and whether any tracked field transitioned between missing and present
/// or the set of linked prediction-market keys changed.
pub fn diff_snapshots(prev: &DossierSnapshot, curr: &DossierSnapshot) -> (ScanChanges, bool) {
    let prev_flags: BTreeSet<&str> = prev.empirical_flags.iter().map(String::as_str).collect();
    let curr_flags: BTreeSet<&str> = curr.empirical_flags.iter().map(String::as_str).collect();

    let flags_added: Vec<String> = curr_flags
        .difference(&prev_flags)
        .map(|s| (*s).to_string())
        .collect();
    let flags_removed: Vec<String> = prev_flags
        .difference(&curr_flags)
        .map(|s| (*s).to_string())
        .collect();

    let mut baseline_changed = false;
    let mut metric_deltas: BTreeMap<String, f64> = BTreeMap::new();
    record_delta(
        &mut metric_deltas,
        &mut baseline_changed,
        "quote_price_usd",
        prev.quote_price_usd,
        curr.quote_price_usd,
    );
    record_delta(
        &mut metric_deltas,
        &mut baseline_changed,
        "wiki_percentile_90d",
        prev.wiki_percentile_90d,
        curr.wiki_percentile_90d,
    );
    record_delta(
        &mut metric_deltas,
        &mut baseline_changed,
        "wiki_ratio_7d_to_90d_median",
        prev.wiki_ratio_7d_to_90d_median,
        curr.wiki_ratio_7d_to_90d_median,
    );
    record_delta(
        &mut metric_deltas,
        &mut baseline_changed,
        "finra_short_percentile_90d",
        prev.finra_short_percentile_90d,
        curr.finra_short_percentile_90d,
    );
    record_delta(
        &mut metric_deltas,
        &mut baseline_changed,
        "finra_short_10d_avg_pct",
        prev.finra_short_10d_avg_pct,
        curr.finra_short_10d_avg_pct,
    );
    record_delta(
        &mut metric_deltas,
        &mut baseline_changed,
        "insider_discretionary_buys_usd",
        prev.insider_discretionary_buys_usd,
        curr.insider_discretionary_buys_usd,
    );
    record_delta(
        &mut metric_deltas,
        &mut baseline_changed,
        "insider_discretionary_buyers",
        prev.insider_discretionary_buyers.map(|v| v as f64),
        curr.insider_discretionary_buyers.map(|v| v as f64),
    );
    record_delta(
        &mut metric_deltas,
        &mut baseline_changed,
        "insider_other_sells_usd",
        prev.insider_other_sells_usd,
        curr.insider_other_sells_usd,
    );
    record_delta(
        &mut metric_deltas,
        &mut baseline_changed,
        "insider_plan_10b5_1_sells_usd",
        prev.insider_plan_10b5_1_sells_usd,
        curr.insider_plan_10b5_1_sells_usd,
    );
    record_delta(
        &mut metric_deltas,
        &mut baseline_changed,
        "analyst_buy_pct",
        prev.analyst_buy_pct,
        curr.analyst_buy_pct,
    );
    record_delta(
        &mut metric_deltas,
        &mut baseline_changed,
        "news_velocity_pctl_90d",
        prev.news_velocity_pctl_90d,
        curr.news_velocity_pctl_90d,
    );
    record_delta(
        &mut metric_deltas,
        &mut baseline_changed,
        "pe_ttm",
        prev.pe_ttm,
        curr.pe_ttm,
    );
    record_delta(
        &mut metric_deltas,
        &mut baseline_changed,
        "fcf_yield_pct",
        prev.fcf_yield_pct,
        curr.fcf_yield_pct,
    );
    record_delta(
        &mut metric_deltas,
        &mut baseline_changed,
        "retail_chatter_rank",
        prev.retail_chatter_rank.map(|v| v as f64),
        curr.retail_chatter_rank.map(|v| v as f64),
    );

    let mut market_odds_deltas_pp: BTreeMap<String, f64> = BTreeMap::new();
    for (k, curr_p) in &curr.linked_market_yes_prob_pct {
        if let Some(prev_p) = prev.linked_market_yes_prob_pct.get(k) {
            let d = round2(*curr_p - *prev_p);
            if d.abs() >= 1e-4 {
                market_odds_deltas_pp.insert(k.clone(), d);
            }
        }
    }
    if !prev
        .linked_market_yes_prob_pct
        .keys()
        .eq(curr.linked_market_yes_prob_pct.keys())
    {
        baseline_changed = true;
    }

    let unchanged = flags_added.is_empty()
        && flags_removed.is_empty()
        && metric_deltas.is_empty()
        && market_odds_deltas_pp.is_empty();

    (
        ScanChanges {
            previous_scan_utc: prev.scanned_at_utc.clone(),
            unchanged,
            flags_added,
            flags_removed,
            metric_deltas,
            market_odds_deltas_pp,
        },
        baseline_changed,
    )
}

fn record_delta(
    map: &mut BTreeMap<String, f64>,
    baseline_changed: &mut bool,
    key: &str,
    prev: Option<f64>,
    curr: Option<f64>,
) {
    match (prev, curr) {
        (Some(p), Some(c)) => {
            let d = round2(c - p);
            if d.abs() >= 1e-4 {
                map.insert(key.to_string(), d);
            }
        }
        (None, None) => {}
        _ => *baseline_changed = true,
    }
}
