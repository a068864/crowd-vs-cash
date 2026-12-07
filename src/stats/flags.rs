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
        // Require a minimum mention floor (>=5) on percentile triggers so a single mention
        // after 29 zero-mention days cannot fire a false retail chatter spike.
        let pctl_spike = chatter.percentile_90d.map(|p| p >= 90.0).unwrap_or(false)
            && chatter.mentions_24h.unwrap_or(0) >= 5;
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
        let mut cheap_multiple = false;
        let mut rich_multiple = false;
        for (pctl, bottom_flag, top_flag) in [
            (
                val.pe_ttm_5y_pctl,
                "valuation_pe_bottom_quintile_5y",
                "valuation_pe_top_quintile_5y",
            ),
            (
                val.pb_5y_pctl,
                "valuation_pb_bottom_quintile_5y",
                "valuation_pb_top_quintile_5y",
            ),
            (
                val.ev_ebitda_5y_pctl,
                "valuation_ev_ebitda_bottom_quintile_5y",
                "valuation_ev_ebitda_top_quintile_5y",
            ),
        ] {
            if let Some(p) = pctl {
                if p <= 20.0 {
                    cheap_multiple = true;
                    flags.push(bottom_flag.to_string());
                }
                if p >= 80.0 {
                    rich_multiple = true;
                    flags.push(top_flag.to_string());
                }
            }
        }

        if let Some(rev) = inputs.eps_revisions
            && rev.status == MetricStatus::Ok
        {
            let rising = rev.rev_30d_pct.map(|r| r >= 2.0).unwrap_or(false);
            // Do not fire falling-estimate flags when 30d revisions have actively turned positive.
            let falling = !rising
                && (rev.rev_30d_pct.map(|r| r <= -3.0).unwrap_or(false)
                    || rev.rev_90d_pct.map(|r| r <= -5.0).unwrap_or(false));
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

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Factual auto-generated macro regime & divergence synthesis banner (no composite scores)."
)]
pub struct MacroRegimeSynthesis {
    #[schemars(
        description = "Indicators and CFTC contracts sitting at <=10th or >=90th 52-week percentile (or Sahm Rule >=0.50)."
    )]
    pub extreme_flags: Vec<String>,
    #[schemars(
        description = "Cross-source factual divergences between crowd narratives/odds, hard macro data, and futures positioning."
    )]
    pub divergence_flags: Vec<String>,
    #[schemars(description = "Concise 3-5 line synthesis banner for top-of-dashboard display.")]
    pub banner_lines: Vec<String>,
}

fn fmt_ordinal(value: f64) -> String {
    let clamped = if value.is_finite() {
        value.clamp(0.0, 100.0)
    } else {
        0.0
    };
    let rounded = clamped.round() as i64;
    let abs = rounded.abs();
    let suffix = if (11..=13).contains(&(abs % 100)) {
        "th"
    } else {
        match abs % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        }
    };
    format!("{rounded}{suffix}")
}

fn fmt_flag_value(value: f64, unit: &str) -> String {
    if unit == "persons" {
        let n = value.round() as i64;
        let digits = n.unsigned_abs().to_string();
        let mut out = String::new();
        for (i, ch) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(ch);
        }
        if n < 0 {
            format!("-{out} {unit}")
        } else {
            format!("{out} {unit}")
        }
    } else if unit == "USD bn" || unit == "bps" {
        format!("{value:.1} {unit}")
    } else {
        format!("{value:.2} {unit}")
    }
}

/// Evaluates purely factual macro extremes and cross-source Crowd-vs-Cash divergences.
pub fn evaluate_macro_regime_synthesis(
    fred: &[crate::service::FredSeriesSummary],
    cot: &[super::CftcCotStats],
    markets: &[super::CrossVenueMacroMarket],
    news_velocity: Option<&super::MacroNewsVelocityStats>,
    headlines: &[crate::service::EvidenceItem],
    curve_states: &[super::YieldCurveState],
    copper_gold: Option<&super::CopperGoldMetric>,
) -> MacroRegimeSynthesis {
    let mut extreme_flags = Vec::new();
    let mut divergence_flags = Vec::new();

    // 1. FRED & Derived extremes (<= 10th or >= 90th 52w percentile, plus Sahm Rule >= 0.50).
    for s in fred {
        if s.series_id == "SAHMREALTIME" && s.latest_value >= 0.50 {
            extreme_flags.push(format!(
                "Sahm Rule recession trigger active ({:.2} pp >= 0.50 threshold)",
                s.latest_value
            ));
        }
        if s.series_id == "DERIVED_VIX_VIX3M_RATIO" && s.latest_value >= 1.00 {
            extreme_flags.push(format!(
                "VIX / VIX3M term structure inverted (backwardation: {:.2})",
                s.latest_value
            ));
        }
        if let Some(pctl) = s.percentile_52w
            && (pctl >= 90.0 || pctl <= 10.0)
        {
            extreme_flags.push(format!(
                "{}: {} 52w pctl (latest {})",
                s.label,
                fmt_ordinal(pctl),
                fmt_flag_value(s.latest_value, &s.unit)
            ));
        }
    }

    // 2. CFTC COT extremes (Legacy non-commercial & Fast/Slow money split).
    for c in cot {
        if c.status == MetricStatus::Ok
            && let Some(pctl) = c.percentile_52w
        {
            if pctl >= 90.0 {
                extreme_flags.push(format!(
                    "COT {}: crowded long ({} 52w pctl, {:+.1}% OI)",
                    c.market_name,
                    fmt_ordinal(pctl),
                    c.noncomm_net_pct_oi.unwrap_or(0.0)
                ));
            } else if pctl <= 10.0 {
                extreme_flags.push(format!(
                    "COT {}: washed-out / crowded short ({} 52w pctl, {:+.1}% OI)",
                    c.market_name,
                    fmt_ordinal(pctl),
                    c.noncomm_net_pct_oi.unwrap_or(0.0)
                ));
            }
        }

        // Fast money vs. Slow money internal CFTC divergence.
        if let (Some(fast_pct), Some(slow_pct), Some(div_pp)) = (
            c.fast_money_net_pct_oi,
            c.slow_money_net_pct_oi,
            c.fast_vs_slow_divergence_pp,
        ) {
            let opposite_sign =
                (fast_pct > 5.0 && slow_pct < -5.0) || (fast_pct < -5.0 && slow_pct > 5.0);
            let opposite_extreme = match (c.fast_money_percentile_52w, c.slow_money_percentile_52w)
            {
                (Some(fp), Some(sp)) => (fp >= 80.0 && sp <= 20.0) || (fp <= 20.0 && sp >= 80.0),
                _ => false,
            };
            if (opposite_sign && div_pp.abs() >= 15.0) || opposite_extreme {
                let fast_lbl = c.fast_money_label.as_deref().unwrap_or("Fast money");
                let slow_lbl = c.slow_money_label.as_deref().unwrap_or("Slow money");
                divergence_flags.push(format!(
                    "COT {} split: {fast_lbl} {:+.1}% OI vs. {slow_lbl} {:+.1}% OI (Δ {:+.1} pp)",
                    c.market_name, fast_pct, slow_pct, div_pp
                ));
            }
        }
    }

    // 3. Cross-source divergence: hawkish/recessionary headlines or recession odds vs. calm labor data.
    let recession_headline_count = headlines
        .iter()
        .filter(|h| {
            let low = h.text.to_ascii_lowercase();
            low.contains("recession")
                || low.contains("stagflation")
                || low.contains("rate hike")
                || low.contains("hawkish")
                || low.contains("downturn")
        })
        .count();
    let recession_surge = news_velocity.is_some_and(|nv| {
        nv.theme_surges
            .iter()
            .any(|s| matches!(s.theme.as_str(), "Recession" | "Rate Hike"))
    });
    let recession_odds_high = markets
        .iter()
        .any(|m| m.category == "Recession" && m.consensus_prob_pct >= 30.0);
    let low_claims = fred
        .iter()
        .find(|s| s.series_id == "ICSA")
        .is_some_and(|s| s.percentile_52w.is_some_and(|p| p <= 35.0));
    let calm_sahm = fred
        .iter()
        .find(|s| s.series_id == "SAHMREALTIME")
        .is_some_and(|s| s.latest_value < 0.35);

    if (recession_headline_count >= 2 || recession_surge || recession_odds_high)
        && (low_claims || calm_sahm)
    {
        divergence_flags.push(
            "Narrative vs. labor: recession/hawkish fear elevated while jobless claims / Sahm Rule remain benign"
                .to_string(),
        );
    }

    // 3b. Labor-market freeze: low initial layoffs (ICSA) alongside elevated continued claims (CCSA).
    let icsa = fred.iter().find(|s| s.series_id == "ICSA");
    let ccsa = fred.iter().find(|s| s.series_id == "CCSA");
    if let (Some(init), Some(cont)) = (icsa, ccsa)
        && let (Some(ip), Some(cp)) = (init.percentile_52w, cont.percentile_52w)
        && ip <= 35.0
        && cp >= 75.0
    {
        divergence_flags.push(format!(
            "Labor freeze signal: low initial claims ({}, {} pctl) vs. elevated continued claims ({}, {} pctl)",
            fmt_flag_value(init.latest_value, &init.unit),
            fmt_ordinal(ip),
            fmt_flag_value(cont.latest_value, &cont.unit),
            fmt_ordinal(cp),
        ));
    }

    // 4. Cross-source divergence: washed-out commodities (Copper/WTI) vs. crowded equities (S&P 500/Russell).
    let find_cot = |code: &str| cot.iter().find(|c| c.contract_code == code);
    let spx_pctl = find_cot("13874A").and_then(|c| c.percentile_52w);
    let rty_pctl = find_cot("239742").and_then(|c| c.percentile_52w);
    let copper_pctl = find_cot("085692").and_then(|c| c.percentile_52w);
    let wti_pctl = find_cot("067651").and_then(|c| c.percentile_52w);

    let equity_crowded = spx_pctl.is_some_and(|p| p >= 80.0) || rty_pctl.is_some_and(|p| p >= 80.0);
    let commodity_washed =
        copper_pctl.is_some_and(|p| p <= 20.0) || wti_pctl.is_some_and(|p| p <= 20.0);
    if equity_crowded && commodity_washed {
        let equity_detail = match (spx_pctl, rty_pctl) {
            (Some(s), Some(r)) => format!("SPX {} / RTY {}", fmt_ordinal(s), fmt_ordinal(r)),
            (Some(s), None) => format!("SPX {} pctl", fmt_ordinal(s)),
            (None, Some(r)) => format!("RTY {} pctl", fmt_ordinal(r)),
            (None, None) => "n/a".to_string(),
        };
        divergence_flags.push(format!(
            "Equities vs. commodities: crowded equity longs ({equity_detail}) vs. washed-out cyclicals (Copper {} / WTI {})",
            copper_pctl.map(fmt_ordinal).unwrap_or_else(|| "n/a".into()),
            wti_pctl.map(fmt_ordinal).unwrap_or_else(|| "n/a".into()),
        ));
    }

    // 5. Cross-source divergence: Spot VIX vs. CFTC VIX futures positioning.
    let vix_spot = fred.iter().find(|s| s.series_id == "VIXCLS");
    let vix_cot = find_cot("1170E1");
    if let (Some(spot), Some(fut)) = (vix_spot, vix_cot) {
        match (spot.percentile_52w, fut.percentile_52w) {
            (Some(sp), Some(fp)) if sp >= 75.0 && fp <= 25.0 => {
                divergence_flags.push(format!(
                    "Volatility divergence: elevated Spot VIX ({:.1}, {} pctl) while VIX futures speculators remain heavily short ({} pctl)",
                    spot.latest_value, fmt_ordinal(sp), fmt_ordinal(fp)
                ));
            }
            (Some(sp), Some(fp)) if sp <= 25.0 && fp >= 75.0 => {
                divergence_flags.push(format!(
                    "Volatility divergence: calm Spot VIX ({:.1}, {} pctl) while VIX futures positioning is defensively long ({} pctl)",
                    spot.latest_value, fmt_ordinal(sp), fmt_ordinal(fp)
                ));
            }
            _ => {}
        }
    }

    // 6. Credit complacency vs. overnight funding stress.
    let hy_oas = fred.iter().find(|s| s.series_id == "BAMLH0A0HYM2");
    let sofr_iorb = fred.iter().find(|s| s.series_id == "DERIVED_SOFR_IORB_BPS");
    if let (Some(hy), Some(fund)) = (hy_oas, sofr_iorb)
        && hy.percentile_52w.is_some_and(|p| p <= 20.0)
        && (fund.latest_value >= 10.0 || fund.percentile_52w.is_some_and(|p| p >= 85.0))
    {
        divergence_flags.push(format!(
            "Credit vs. funding: tight HY OAS ({:.2}%, {} pctl) despite elevated SOFR-IORB spread ({:+.1} bps)",
            hy.latest_value,
            fmt_ordinal(hy.percentile_52w.unwrap_or(0.0)),
            fund.latest_value
        ));
    }

    // Build concise 3-5 line banner.
    let mut banner_lines = Vec::new();
    if !extreme_flags.is_empty() {
        let preview = extreme_flags
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join("; ");
        let extra = extreme_flags.len().saturating_sub(3);
        let suffix = if extra > 0 {
            format!(" (+{extra} more)")
        } else {
            String::new()
        };
        banner_lines.push(format!("Extremes: {preview}{suffix}"));
    } else {
        banner_lines.push(
            "Extremes: No FRED indicators or CFTC contracts at <=10th or >=90th 52w percentile."
                .to_string(),
        );
    }

    if !divergence_flags.is_empty() {
        for div in divergence_flags.iter().take(2) {
            banner_lines.push(format!("Divergence: {div}"));
        }
    } else {
        banner_lines.push(
            "Divergences: No major cross-source Crowd-vs-Cash divergences triggered.".to_string(),
        );
    }

    if !curve_states.is_empty() {
        let curve_summary = curve_states
            .iter()
            .map(|c| {
                let inv = if c.inverted { " [inverted]" } else { "" };
                format!(
                    "{} {:+.2}% ({}){inv}",
                    c.curve, c.latest_spread_pct, c.regime_label
                )
            })
            .collect::<Vec<_>>()
            .join(" | ");
        banner_lines.push(format!("Yield Curve (4w): {curve_summary}"));
    }

    if let Some(cg) = copper_gold {
        banner_lines.push(format!("Growth vs. Fear: {}", cg.summary));
    }

    if let Some(nv) = news_velocity
        && !nv.theme_surges.is_empty()
        && banner_lines.len() < 5
    {
        let tags = nv
            .theme_surges
            .iter()
            .take(3)
            .map(|s| match s.ratio_to_30d_avg {
                Some(r) => format!("{}: {r:.1}x 30d avg", s.theme),
                None => format!("{}: {} stories (3d)", s.theme, s.clusters_3d),
            })
            .collect::<Vec<_>>()
            .join(" | ");
        banner_lines.push(format!("Narrative Velocity: {tags}"));
    }

    banner_lines.truncate(5);

    MacroRegimeSynthesis {
        extreme_flags,
        divergence_flags,
        banner_lines,
    }
}
