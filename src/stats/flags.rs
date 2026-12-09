use chrono::NaiveDate;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::cli_format::{fmt_cot_market_name, fmt_signed_f64};

use super::{
    AnalystRatingStats, EpsRevisionStats, FinraShortStats, ForensicsStats, InsiderStats,
    MetricStatus, MetricValue, NewsVelocityStats, PredictionMarketsStats, RetailChatterStats,
    ValuationStats, WikiSpikeContext, WikiStats,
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
    pub forensics: Option<&'a ForensicsStats>,
    /// Reference date (YYYY-MM-DD, typically the latest market-data date) used
    /// to suppress stale-window insider flags; `None` keeps legacy behavior.
    pub as_of: Option<&'a str>,
}

/// Unified entry point for emitting purely factual, sample-guarded empirical flags across
/// all attention, positioning, prediction-market, consensus, and valuation dimensions.
pub const ANALYST_CROWDED_BUY_PCT: f64 = 85.0;
pub const ANALYST_CROWDED_SELL_HOLD_PCT: f64 = 25.0;
pub const COT_SPLIT_MIN_DIV_PP: f64 = 15.0;
/// Maximum observation age (calendar days) for weekly CFTC COT reports (Tuesday as-of, Friday release).
pub const COT_MAX_AGE_DAYS: i64 = 21;

/// Cadence-aware freshness cutoff (calendar days) for FRED / Cboe / Treasury macro series.
/// Accounts for FRED dating monthly releases to the 1st of the reference month (`SAHMREALTIME`)
/// and weekly Bureau/Fed reporting lags (`CCSA` has a 12-day native publication lag).
#[must_use]
pub fn fred_series_max_age_days(series_id: &str) -> i64 {
    match series_id {
        "SAHMREALTIME" => 75,
        "ICSA" | "CCSA" | "NFCI" | "WALCL" | "WTREGEN" | "DERIVED_NET_LIQUIDITY" => 28,
        _ => 14,
    }
}

fn is_date_within_age(date_str: &str, as_of: Option<NaiveDate>, max_age_days: i64) -> bool {
    let Some(today) = as_of else {
        return true;
    };
    let Ok(obs) = NaiveDate::parse_from_str(date_str.trim(), "%Y-%m-%d") else {
        return false;
    };
    let age = (today - obs).num_days();
    (-7..=max_age_days).contains(&age)
}

fn is_fred_series_fresh(s: &crate::service::FredSeriesSummary, as_of: Option<NaiveDate>) -> bool {
    is_date_within_age(
        &s.observation_date,
        as_of,
        fred_series_max_age_days(&s.series_id),
    )
}

fn is_cot_series_fresh(c: &super::CftcCotStats, as_of: Option<NaiveDate>) -> bool {
    if as_of.is_none() {
        return true;
    }
    c.as_of
        .as_deref()
        .is_some_and(|d| is_date_within_age(d, as_of, COT_MAX_AGE_DAYS))
}

#[must_use]
pub fn is_wiki_spiking(wiki: &WikiStats) -> bool {
    // zero-fill: missing percentile/ratio fails both branches -> not spiking
    wiki.percentile_90d.unwrap_or(0.0) >= 90.0
        || wiki.ratio_7d_to_90d_median.unwrap_or(0.0) >= 1.75
}

#[must_use]
pub fn is_piotroski_weak(v: &super::PiotroskiProfile) -> bool {
    v.score <= 3 && (v.available_components == 9 || v.score + (9 - v.available_components) <= 3)
}

#[must_use]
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
        if !suppressed && is_wiki_spiking(wiki) {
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
        // Discretionary sales that mostly re-finance option exercises are noise, not conviction.
        let exercise_financed = insiders
            .exercise_financed_sells_90d_usd
            .is_some_and(|financed| {
                financed > 0.0
                    && insiders.other_sells.total_usd > 0.0
                    && insiders.other_sells.tx_count >= 2
                    && financed / insiders.other_sells.total_usd >= 0.5
            });
        if exercise_financed {
            flags.push("insider_exercise_financed_selling".to_string());
        }
        // Suppress heavy selling when the 30-day window closed long before
        // the reference date or when sales are majority exercise-financed noise.
        let stale_window = insiders
            .net_30d_window_end
            .as_deref()
            .zip(inputs.as_of)
            .and_then(|(end, as_of)| {
                let end = NaiveDate::parse_from_str(end, "%Y-%m-%d").ok()?;
                let as_of = NaiveDate::parse_from_str(as_of, "%Y-%m-%d").ok()?;
                Some((as_of - end).num_days() > 14)
            })
            .unwrap_or(false);
        if insiders.other_sells.tx_count >= 3
            && insiders.discretionary_buys.tx_count == 0
            && !stale_window
            && !exercise_financed
        {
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
        if buy_pct >= ANALYST_CROWDED_BUY_PCT {
            flags.push("analyst_crowded_buy".to_string());
        } else if buy_pct <= ANALYST_CROWDED_SELL_HOLD_PCT {
            flags.push("analyst_crowded_sell_or_hold".to_string());
        }
    }

    if let Some(news_vel) = inputs.news_velocity
        && news_vel.status == MetricStatus::Ok
    {
        let clusters = news_vel.unique_clusters_3d.unwrap_or(0); // zero-fill: 0 clusters never fires
        let pubs = news_vel.distinct_publishers_3d.unwrap_or(0); // zero-fill: same
        let pctl = news_vel.percentile_90d.unwrap_or(0.0); // zero-fill: 0 pctl never fires
        let z = news_vel.log_mad_z.unwrap_or(0.0); // zero-fill: 0 z never fires
        let pois = news_vel.poisson_tail_p.unwrap_or(1.0); // zero-fill: tail 1.0 = no surprise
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
        let pctl_spike = chatter.percentile_90d.is_some_and(|p| p >= 90.0)
            && chatter.mentions_24h.unwrap_or(0) >= 5; // zero-fill: no data -> no spike flag
        let rank_surge = match (chatter.rank, chatter.mentions_24h, chatter.mentions_24h_ago) {
            (Some(r), Some(m), Some(prev)) => r <= 25 && m >= (prev.max(10) * 2),
            _ => false,
        };
        if pctl_spike || rank_surge {
            flags.push("retail_chatter_spike".to_string());
        }
    }

    // Each 5y percentile is individually sample-guarded (>=4 points), so allow `Thin`
    // (which occurs when GAAP P/E is absent on an unprofitable company) so valid P/B
    // and EV/EBITDA 5y percentiles still evaluate cleanly.
    if let Some(val) = inputs.valuation
        && matches!(val.status, MetricStatus::Ok | MetricStatus::Thin)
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
            let rising = rev.rev_30d_pct.is_some_and(|r| r >= 2.0);
            // Do not fire falling-estimate flags when 30d revisions have actively turned positive.
            let falling = !rising
                && (rev.rev_30d_pct.is_some_and(|r| r <= -3.0)
                    || rev.rev_90d_pct.is_some_and(|r| r <= -5.0));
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

    if let Some(f) = inputs.forensics {
        if let MetricValue::Computed { value: ref v, .. } = f.sloan_accruals {
            if v.ratio >= 0.10 {
                flags.push("sloan_accruals_high".to_string());
            } else if v.ratio >= 0.05 {
                flags.push("sloan_accruals_elevated".to_string());
            }
        }
        if let MetricValue::Computed { value: ref v, .. } = f.beneish
            && let Some(m) = v.m_score
        {
            if m > -1.49 {
                flags.push("beneish_m_manipulation_window".to_string());
            } else if m > -1.78 {
                flags.push("beneish_m_grey_zone".to_string());
            }
        }
        if let MetricValue::Computed { value: ref v, .. } = f.piotroski
            && is_piotroski_weak(v)
        {
            flags.push("piotroski_weak".to_string());
        }
        if let MetricValue::Computed { value: ref v, .. } = f.sbc_fcf
            && (v.sbc_pct_ocf.is_some_and(|pct| pct >= 50.0)
                || v.sbc_pct_revenue >= 15.0
                || (v.ocf_ttm_usd <= 0.0
                    && v.sbc_ttm_usd > 0.0
                    // Cash-burning issuer: SBC >= 50% of the burn magnitude.
                    && v.sbc_ttm_usd >= 0.5 * v.ocf_ttm_usd.abs()))
        {
            flags.push("high_sbc_burn".to_string());
        }
        if let MetricValue::Computed { value: ref v, .. } = f.dilution
            && v.diluted_share_cagr_5y_pct.is_some_and(|c| c >= 5.0)
        {
            flags.push("shrine_dilution".to_string());
        }
        if let MetricValue::Computed { value: ref v, .. } = f.working_capital_divergence {
            if v.ar_growth_minus_revenue_pp >= 10.0 {
                flags.push("ar_outpacing_revenue".to_string());
            }
            if v.inventory_growth_minus_revenue_pp
                .is_some_and(|g| g >= 10.0)
            {
                flags.push("inventory_outpacing_revenue".to_string());
            }
        }
        if let MetricValue::Computed { value: ref v, .. } = f.roic
            && v.roic_5y_median_pct.is_some_and(|r| r >= 15.0)
        {
            flags.push("compounding_moat".to_string());
        }
    }

    flags
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::repo::SecXbrlQuarterRecord;
    use crate::stats::ForensicsInput;
    use crate::stats::issuers::IssuerClass;

    fn fy_row(pe: &str, ni: f64, ocf: f64, ta: f64, rev: f64) -> SecXbrlQuarterRecord {
        SecXbrlQuarterRecord {
            symbol: "TEST".into(),
            period_end: pe.into(),
            fiscal_period: "FY".into(),
            form: "10-K".into(),
            net_income_usd: Some(ni),
            ocf_usd: Some(ocf),
            total_assets_usd: Some(ta),
            revenue_usd: Some(rev),
            ..Default::default()
        }
    }

    #[test]
    fn high_accruals_flag_fires() {
        let rows = vec![
            fy_row("2022-12-31", 250.0, 90.0, 1000.0, 900.0),
            fy_row("2023-12-31", 300.0, 100.0, 1000.0, 1000.0),
        ];
        let f = crate::stats::compute_forensics(ForensicsInput {
            rows: &rows,
            issuer: IssuerClass::GeneralCorporate,
            cik: None,
        });
        let inputs = EmpiricalFlagInputs {
            forensics: Some(&f),
            ..Default::default()
        };
        let flags = evaluate_empirical_flags(&inputs);
        assert!(flags.contains(&"sloan_accruals_high".to_string()));
    }

    #[test]
    fn benign_forensics_emit_no_flags() {
        let rows = vec![fy_row("2023-12-31", 100.0, 130.0, 1000.0, 1000.0)];
        let f = crate::stats::compute_forensics(ForensicsInput {
            rows: &rows,
            issuer: IssuerClass::GeneralCorporate,
            cik: None,
        });
        let inputs = EmpiricalFlagInputs {
            forensics: Some(&f),
            ..Default::default()
        };
        let flags = evaluate_empirical_flags(&inputs);
        assert!(flags.is_empty(), "got {flags:?}");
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
    } else if unit == "%" {
        format!("{value:.2}%")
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
    evaluate_macro_regime_synthesis_as_of(
        fred,
        cot,
        markets,
        news_velocity,
        headlines,
        curve_states,
        copper_gold,
        None,
    )
}

/// Evaluates purely factual macro extremes and cross-source Crowd-vs-Cash divergences,
/// enforcing cadence-aware observation freshness cutoffs relative to `as_of` when provided.
#[expect(
    clippy::too_many_arguments,
    reason = "matches evaluate_macro_regime_synthesis plus optional as_of reference date"
)]
pub fn evaluate_macro_regime_synthesis_as_of(
    fred: &[crate::service::FredSeriesSummary],
    cot: &[super::CftcCotStats],
    markets: &[super::CrossVenueMacroMarket],
    news_velocity: Option<&super::MacroNewsVelocityStats>,
    headlines: &[crate::service::EvidenceItem],
    curve_states: &[super::YieldCurveState],
    copper_gold: Option<&super::CopperGoldMetric>,
    as_of: Option<NaiveDate>,
) -> MacroRegimeSynthesis {
    let mut extreme_flags = Vec::new();
    let mut divergence_flags = Vec::new();

    let fresh_fred: Vec<&crate::service::FredSeriesSummary> = fred
        .iter()
        .filter(|s| is_fred_series_fresh(s, as_of))
        .collect();
    let fresh_cot: Vec<&super::CftcCotStats> = cot
        .iter()
        .filter(|c| is_cot_series_fresh(c, as_of))
        .collect();
    let find_fred = |id: &str| fresh_fred.iter().copied().find(|s| s.series_id == id);

    // 1. FRED & Derived extremes (<= 10th or >= 90th 52w percentile, plus Sahm Rule >= 0.50).
    for s in &fresh_fred {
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
    for c in &fresh_cot {
        if c.status == MetricStatus::Ok
            && let Some(pctl) = c.percentile_52w
        {
            if pctl >= 90.0 {
                extreme_flags.push(format!(
                    "COT {}: crowded long ({} 52w pctl, {:+.1}% OI)",
                    fmt_cot_market_name(&c.market_name),
                    fmt_ordinal(pctl),
                    // zero-fill: display-only fallback; the flag itself is gated above
                    c.noncomm_net_pct_oi.unwrap_or(0.0)
                ));
            } else if pctl <= 10.0 {
                extreme_flags.push(format!(
                    "COT {}: washed-out / crowded short ({} 52w pctl, {:+.1}% OI)",
                    fmt_cot_market_name(&c.market_name),
                    fmt_ordinal(pctl),
                    // zero-fill: display-only fallback; the flag itself is gated above
                    c.noncomm_net_pct_oi.unwrap_or(0.0)
                ));
            }
        }

        // Fast money vs. Slow money internal CFTC divergence (require Ok sample depth).
        if c.status == MetricStatus::Ok
            && let (Some(fast_pct), Some(slow_pct), Some(div_pp)) = (
                c.fast_money_net_pct_oi,
                c.slow_money_net_pct_oi,
                c.fast_vs_slow_divergence_pp,
            )
        {
            let opposite_sign =
                (fast_pct > 5.0 && slow_pct < -5.0) || (fast_pct < -5.0 && slow_pct > 5.0);
            let opposite_extreme = match (c.fast_money_percentile_52w, c.slow_money_percentile_52w)
            {
                (Some(fp), Some(sp)) => (fp >= 80.0 && sp <= 20.0) || (fp <= 20.0 && sp >= 80.0),
                _ => false,
            };
            if (opposite_sign && div_pp.abs() >= COT_SPLIT_MIN_DIV_PP) || opposite_extreme {
                let fast_lbl = c.fast_money_label.as_deref().unwrap_or("Fast money");
                let slow_lbl = c.slow_money_label.as_deref().unwrap_or("Slow money");
                divergence_flags.push(format!(
                    "COT {} split: {fast_lbl} {:+.1}% OI vs. {slow_lbl} {:+.1}% OI (Δ {:+.1} pp)",
                    fmt_cot_market_name(&c.market_name),
                    fast_pct,
                    slow_pct,
                    div_pp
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
        nv.status == MetricStatus::Ok
            && nv
                .theme_surges
                .iter()
                .any(|s| matches!(s.theme.as_str(), "Recession" | "Rate Hike"))
    });
    let recession_odds_high = markets
        .iter()
        .any(|m| m.category == "Recession" && m.consensus_prob_pct >= 30.0);
    let low_claims =
        find_fred("ICSA").is_some_and(|s| s.percentile_52w.is_some_and(|p| p <= 35.0));
    let calm_sahm = find_fred("SAHMREALTIME").is_some_and(|s| s.latest_value < 0.35);

    if (recession_headline_count >= 2 || recession_surge || recession_odds_high)
        && (low_claims || calm_sahm)
    {
        divergence_flags.push(
            "Narrative vs. labor: recession/hawkish fear elevated while jobless claims / Sahm Rule remain benign"
                .to_string(),
        );
    }

    // 3b. Labor-market freeze: low initial layoffs (ICSA) alongside elevated continued claims (CCSA).
    let icsa = find_fred("ICSA");
    let ccsa = find_fred("CCSA");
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
    let find_cot = |code: &str| fresh_cot.iter().copied().find(|c| c.contract_code == code);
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
            copper_pctl.map_or_else(|| "n/a".into(), fmt_ordinal),
            wti_pctl.map_or_else(|| "n/a".into(), fmt_ordinal),
        ));
    }

    // 5. Cross-source divergence: Spot VIX vs. CFTC VIX futures positioning.
    let vix_spot = find_fred("VIXCLS");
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
    let hy_oas = find_fred("BAMLH0A0HYM2");
    let sofr_iorb = find_fred("DERIVED_SOFR_IORB_BPS");
    if let (Some(hy), Some(fund)) = (hy_oas, sofr_iorb)
        && hy.percentile_52w.is_some_and(|p| p <= 20.0)
        && (fund.latest_value >= 10.0 || fund.percentile_52w.is_some_and(|p| p >= 85.0))
    {
        divergence_flags.push(format!(
            "Credit vs. funding: tight HY OAS ({:.2}%, {} pctl) despite elevated SOFR-IORB spread ({:+.1} bps)",
            hy.latest_value,
            fmt_ordinal(hy.percentile_52w.unwrap_or(0.0)), // zero-fill: display-only
            fund.latest_value
        ));
    }

    // Build concise 3-5 line banner.
    let mut banner_lines = Vec::new();
    if extreme_flags.is_empty() {
        banner_lines.push(
            "Extremes: No FRED indicators or CFTC contracts at <=10th or >=90th 52w percentile."
                .to_string(),
        );
    } else {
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
    }

    if divergence_flags.is_empty() {
        banner_lines.push(
            "Divergences: No major cross-source Crowd-vs-Cash divergences triggered.".to_string(),
        );
    } else {
        for div in divergence_flags.iter().take(2) {
            banner_lines.push(format!("Divergence: {div}"));
        }
    }

    let fresh_curves: Vec<&super::YieldCurveState> = curve_states
        .iter()
        .filter(|c| {
            fred.iter()
                .find(|s| s.series_id == c.series_id)
                .is_none_or(|s| is_fred_series_fresh(s, as_of))
        })
        .collect();
    if !fresh_curves.is_empty() {
        let curve_summary = fresh_curves
            .iter()
            .map(|c| {
                let inv = if c.inverted { " [inverted]" } else { "" };
                let chg = c
                    .change_4w_pp
                    // zero-fill: absent 4w change renders without the suffix
                    .map_or_default(|v| format!(" · 4w {} pp", fmt_signed_f64(v, 2)));
                format!(
                    "{} {:+.2}%{chg} ({}){inv}",
                    c.curve, c.latest_spread_pct, c.regime_label
                )
            })
            .collect::<Vec<_>>()
            .join(" · ");
        banner_lines.push(format!("Yield Curve (4w): {curve_summary}"));
    }

    let cg_cot_fresh = cot
        .iter()
        .filter(|c| matches!(c.contract_code.as_str(), "085692" | "088691"))
        .all(|c| is_cot_series_fresh(c, as_of));
    if cg_cot_fresh && let Some(cg) = copper_gold {
        banner_lines.push(format!("Growth vs. Fear: {}", cg.summary));
    }

    if let Some(nv) = news_velocity
        && nv.status == MetricStatus::Ok
        && !nv.theme_surges.is_empty()
        && banner_lines.len() < 5
    {
        let tags = nv
            .theme_surges
            .iter()
            .take(3)
            .map(|s| match s.ratio_to_30d_avg {
                Some(r) => format!("{} {r:.1}x 30d avg", s.theme),
                None => format!("{} {}", s.theme, s.clusters_3d),
            })
            .collect::<Vec<_>>()
            .join(" · ");
        banner_lines.push(format!("Narrative Velocity: {tags}"));
    }

    banner_lines.truncate(5);

    MacroRegimeSynthesis {
        extreme_flags,
        divergence_flags,
        banner_lines,
    }
}
