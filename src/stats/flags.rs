use chrono::NaiveDate;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::cli_format::{fmt_cot_market_name, fmt_signed_f64};
use crate::db::repo::{SecAcuteEventKind, SecAcuteEventRecord};

use super::{
    AnalystRatingStats, CapitalStats, ConfidenceCap, ContrarianRegime, ContrarianRegimeAssessment,
    EpsRevisionStats, FilingDiffGateInput, FinraShortStats, ForensicsStats, InsiderStats,
    MarketQuoteStats, MetricStatus, MetricValue, NEWS_HARD_CATALYST_MIN_SHARE_PCT,
    NEWS_SPIKE_STANDALONE_PCTL, NewsVelocityStats, PredictionMarketsStats, RetailChatterStats,
    SignalTone, ValuationStats, WikiSpikeContext, WikiStats,
};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Exhaustive typed empirical flag emitted by deterministic distribution checks."
)]
pub enum EmpiricalFlag {
    WikiAttentionSpike,
    FinraShortTopDecile,
    FinraShortBottomDecile,
    InsiderClusterBuying,
    InsiderHeavySelling,
    InsiderExerciseFinancedSelling,
    OddsSharpMove,
    AnalystCrowdedBuy,
    AnalystCrowdedSellOrHold,
    NewsVolumeSpike,
    NewsNarrativeSpikeNoCatalyst,
    NewsVolumeSpikeCatalystUnavailable,
    RetailChatterSpike,
    ValuationPeBottomQuintile5y,
    ValuationPeTopQuintile5y,
    ValuationPbBottomQuintile5y,
    ValuationPbTopQuintile5y,
    ValuationEvEbitdaBottomQuintile5y,
    ValuationEvEbitdaTopQuintile5y,
    ValuationDislocationPositiveRevisions,
    ValuationCheapFallingEstimates,
    ValuationRichFallingEstimates,
    SloanAccrualsHigh,
    SloanAccrualsElevated,
    BeneishMManipulationWindow,
    BeneishMGreyZone,
    PiotroskiWeak,
    HighSbcBurn,
    ChronicDilution,
    ArOutpacingRevenue,
    InventoryOutpacingRevenue,
    CompoundingMoat,
    BuybackMirage,
    UncoveredPayout,
    RefinancingCliff,
    SecAcuteDistressShock,
    UnresolvedIcfrOrEnforcementShock,
    SecDebtObligationEvent,
    Form144SupplyCluster,
    ContrarianNeglect,
    CrowdedContestedCompounder,
    ContestedCompounder,
    CrowdedValueTrap,
    ValueTrap,
    CrowdedRichDivergence,
    RichMultipleDivergence,
    FundamentalDeterioration,
}

impl EmpiricalFlag {
    pub const ALL: &'static [Self] = &[
        Self::WikiAttentionSpike,
        Self::FinraShortTopDecile,
        Self::FinraShortBottomDecile,
        Self::InsiderClusterBuying,
        Self::InsiderHeavySelling,
        Self::InsiderExerciseFinancedSelling,
        Self::OddsSharpMove,
        Self::AnalystCrowdedBuy,
        Self::AnalystCrowdedSellOrHold,
        Self::NewsVolumeSpike,
        Self::NewsNarrativeSpikeNoCatalyst,
        Self::NewsVolumeSpikeCatalystUnavailable,
        Self::RetailChatterSpike,
        Self::ValuationPeBottomQuintile5y,
        Self::ValuationPeTopQuintile5y,
        Self::ValuationPbBottomQuintile5y,
        Self::ValuationPbTopQuintile5y,
        Self::ValuationEvEbitdaBottomQuintile5y,
        Self::ValuationEvEbitdaTopQuintile5y,
        Self::ValuationDislocationPositiveRevisions,
        Self::ValuationCheapFallingEstimates,
        Self::ValuationRichFallingEstimates,
        Self::SloanAccrualsHigh,
        Self::SloanAccrualsElevated,
        Self::BeneishMManipulationWindow,
        Self::BeneishMGreyZone,
        Self::PiotroskiWeak,
        Self::HighSbcBurn,
        Self::ChronicDilution,
        Self::ArOutpacingRevenue,
        Self::InventoryOutpacingRevenue,
        Self::CompoundingMoat,
        Self::BuybackMirage,
        Self::UncoveredPayout,
        Self::RefinancingCliff,
        Self::SecAcuteDistressShock,
        Self::UnresolvedIcfrOrEnforcementShock,
        Self::SecDebtObligationEvent,
        Self::Form144SupplyCluster,
        Self::ContrarianNeglect,
        Self::CrowdedContestedCompounder,
        Self::ContestedCompounder,
        Self::CrowdedValueTrap,
        Self::ValueTrap,
        Self::CrowdedRichDivergence,
        Self::RichMultipleDivergence,
        Self::FundamentalDeterioration,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WikiAttentionSpike => "wiki_attention_spike",
            Self::FinraShortTopDecile => "finra_short_top_decile",
            Self::FinraShortBottomDecile => "finra_short_bottom_decile",
            Self::InsiderClusterBuying => "insider_cluster_buying",
            Self::InsiderHeavySelling => "insider_heavy_selling",
            Self::InsiderExerciseFinancedSelling => "insider_exercise_financed_selling",
            Self::OddsSharpMove => "odds_sharp_move",
            Self::AnalystCrowdedBuy => "analyst_crowded_buy",
            Self::AnalystCrowdedSellOrHold => "analyst_crowded_sell_or_hold",
            Self::NewsVolumeSpike => "news_volume_spike",
            Self::NewsNarrativeSpikeNoCatalyst => "news_narrative_spike_no_catalyst",
            Self::NewsVolumeSpikeCatalystUnavailable => "news_volume_spike_catalyst_unavailable",
            Self::RetailChatterSpike => "retail_chatter_spike",
            Self::ValuationPeBottomQuintile5y => "valuation_pe_bottom_quintile_5y",
            Self::ValuationPeTopQuintile5y => "valuation_pe_top_quintile_5y",
            Self::ValuationPbBottomQuintile5y => "valuation_pb_bottom_quintile_5y",
            Self::ValuationPbTopQuintile5y => "valuation_pb_top_quintile_5y",
            Self::ValuationEvEbitdaBottomQuintile5y => "valuation_ev_ebitda_bottom_quintile_5y",
            Self::ValuationEvEbitdaTopQuintile5y => "valuation_ev_ebitda_top_quintile_5y",
            Self::ValuationDislocationPositiveRevisions => {
                "valuation_dislocation_positive_revisions"
            }
            Self::ValuationCheapFallingEstimates => "valuation_cheap_falling_estimates",
            Self::ValuationRichFallingEstimates => "valuation_rich_falling_estimates",
            Self::SloanAccrualsHigh => "sloan_accruals_high",
            Self::SloanAccrualsElevated => "sloan_accruals_elevated",
            Self::BeneishMManipulationWindow => "beneish_m_manipulation_window",
            Self::BeneishMGreyZone => "beneish_m_grey_zone",
            Self::PiotroskiWeak => "piotroski_weak",
            Self::HighSbcBurn => "high_sbc_burn",
            Self::ChronicDilution => "chronic_dilution",
            Self::ArOutpacingRevenue => "ar_outpacing_revenue",
            Self::InventoryOutpacingRevenue => "inventory_outpacing_revenue",
            Self::CompoundingMoat => "compounding_moat",
            Self::BuybackMirage => "buyback_mirage",
            Self::UncoveredPayout => "uncovered_payout",
            Self::RefinancingCliff => "refinancing_cliff",
            Self::SecAcuteDistressShock => "sec_acute_distress_shock",
            Self::UnresolvedIcfrOrEnforcementShock => "unresolved_icfr_or_enforcement_shock",
            Self::SecDebtObligationEvent => "sec_debt_obligation_event",
            Self::Form144SupplyCluster => "form_144_supply_cluster",
            Self::ContrarianNeglect => "contrarian_neglect",
            Self::CrowdedContestedCompounder => "crowded_contested_compounder",
            Self::ContestedCompounder => "contested_compounder",
            Self::CrowdedValueTrap => "crowded_value_trap",
            Self::ValueTrap => "value_trap",
            Self::CrowdedRichDivergence => "crowded_rich_divergence",
            Self::RichMultipleDivergence => "rich_multiple_divergence",
            Self::FundamentalDeterioration => "fundamental_deterioration",
        }
    }
}

impl std::fmt::Display for EmpiricalFlag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for EmpiricalFlag {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "wiki_attention_spike" => Ok(Self::WikiAttentionSpike),
            "finra_short_top_decile" => Ok(Self::FinraShortTopDecile),
            "finra_short_bottom_decile" => Ok(Self::FinraShortBottomDecile),
            "insider_cluster_buying" => Ok(Self::InsiderClusterBuying),
            "insider_heavy_selling" => Ok(Self::InsiderHeavySelling),
            "insider_exercise_financed_selling" => Ok(Self::InsiderExerciseFinancedSelling),
            "odds_sharp_move" => Ok(Self::OddsSharpMove),
            "analyst_crowded_buy" => Ok(Self::AnalystCrowdedBuy),
            "analyst_crowded_sell_or_hold" => Ok(Self::AnalystCrowdedSellOrHold),
            "news_volume_spike" => Ok(Self::NewsVolumeSpike),
            "news_narrative_spike_no_catalyst" => Ok(Self::NewsNarrativeSpikeNoCatalyst),
            "news_volume_spike_catalyst_unavailable" => {
                Ok(Self::NewsVolumeSpikeCatalystUnavailable)
            }
            "retail_chatter_spike" => Ok(Self::RetailChatterSpike),
            "valuation_pe_bottom_quintile_5y" => Ok(Self::ValuationPeBottomQuintile5y),
            "valuation_pe_top_quintile_5y" => Ok(Self::ValuationPeTopQuintile5y),
            "valuation_pb_bottom_quintile_5y" => Ok(Self::ValuationPbBottomQuintile5y),
            "valuation_pb_top_quintile_5y" => Ok(Self::ValuationPbTopQuintile5y),
            "valuation_ev_ebitda_bottom_quintile_5y" => Ok(Self::ValuationEvEbitdaBottomQuintile5y),
            "valuation_ev_ebitda_top_quintile_5y" => Ok(Self::ValuationEvEbitdaTopQuintile5y),
            "valuation_dislocation_positive_revisions" => {
                Ok(Self::ValuationDislocationPositiveRevisions)
            }
            "valuation_cheap_falling_estimates" => Ok(Self::ValuationCheapFallingEstimates),
            "valuation_rich_falling_estimates" => Ok(Self::ValuationRichFallingEstimates),
            "sloan_accruals_high" => Ok(Self::SloanAccrualsHigh),
            "sloan_accruals_elevated" => Ok(Self::SloanAccrualsElevated),
            "beneish_m_manipulation_window" => Ok(Self::BeneishMManipulationWindow),
            "beneish_m_grey_zone" => Ok(Self::BeneishMGreyZone),
            "piotroski_weak" => Ok(Self::PiotroskiWeak),
            "high_sbc_burn" => Ok(Self::HighSbcBurn),
            "chronic_dilution" => Ok(Self::ChronicDilution),
            "ar_outpacing_revenue" => Ok(Self::ArOutpacingRevenue),
            "inventory_outpacing_revenue" => Ok(Self::InventoryOutpacingRevenue),
            "compounding_moat" => Ok(Self::CompoundingMoat),
            "buyback_mirage" => Ok(Self::BuybackMirage),
            "uncovered_payout" => Ok(Self::UncoveredPayout),
            "refinancing_cliff" => Ok(Self::RefinancingCliff),
            "sec_acute_distress_shock" => Ok(Self::SecAcuteDistressShock),
            "unresolved_icfr_or_enforcement_shock" | "filing_diff_distress_keywords" => {
                Ok(Self::UnresolvedIcfrOrEnforcementShock)
            }
            "sec_debt_obligation_event" => Ok(Self::SecDebtObligationEvent),
            "form_144_supply_cluster" => Ok(Self::Form144SupplyCluster),
            "contrarian_neglect" => Ok(Self::ContrarianNeglect),
            "crowded_contested_compounder" => Ok(Self::CrowdedContestedCompounder),
            "contested_compounder" => Ok(Self::ContestedCompounder),
            "crowded_value_trap" => Ok(Self::CrowdedValueTrap),
            "value_trap" => Ok(Self::ValueTrap),
            "crowded_rich_divergence" => Ok(Self::CrowdedRichDivergence),
            "rich_multiple_divergence" => Ok(Self::RichMultipleDivergence),
            "fundamental_deterioration" => Ok(Self::FundamentalDeterioration),
            other => Err(format!("unknown empirical flag '{other}'")),
        }
    }
}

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
    pub capital: Option<&'a CapitalStats>,
    pub acute_events: Option<&'a [SecAcuteEventRecord]>,
    pub periodic_filings: Option<&'a [super::forensics::PeriodicFilingRef]>,
    pub filing_diffs: Option<&'a [FilingDiffGateInput<'a>]>,
    pub quote: Option<&'a MarketQuoteStats>,
    /// Latest XBRL balance-sheet total assets (USD), used as fallback denominator for Item 2.03 materiality.
    pub total_assets_usd: Option<f64>,
    /// Reference date (YYYY-MM-DD, typically the latest market-data date) used
    /// to suppress stale-window insider flags; `None` keeps legacy behavior.
    pub as_of: Option<&'a str>,
    /// True when retail attention telemetry (`apewisdom`, `wikipedia`) is degraded
    /// in `source_sync_health` (e.g. `CircuitOpen` / stale `last_good` fallback).
    pub crowd_telemetry_degraded: bool,
    /// Optional confidence ceiling computed from `DossierCompleteness`.
    pub confidence_cap: Option<ConfidenceCap>,
}

/// Unified entry point for emitting purely factual, sample-guarded empirical flags across
/// all attention, positioning, prediction-market, consensus, and valuation dimensions.
pub const ANALYST_CROWDED_BUY_PCT: f64 = 85.0;
pub const ANALYST_CROWDED_SELL_HOLD_PCT: f64 = 25.0;
pub const COT_SPLIT_MIN_DIV_PP: f64 = 15.0;
/// Maximum observation age (calendar days) for weekly CFTC COT reports (Tuesday as-of, Friday release).
pub const COT_MAX_AGE_DAYS: i64 = 21;
/// Maximum observation age (calendar days) for crowd attention feeds (`apewisdom`, `wikipedia`)
/// to count as fresh muted coverage for `ContrarianNeglect` (absorbs weekends and 1–2 day Wiki lag).
pub(super) const CROWD_TELEMETRY_MAX_AGE_DAYS: i64 = 7;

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

/// Maximum future timestamp tolerance (calendar days) for UTC/timezone skew across feeds.
/// Shared by every acute-event/freshness window so forensics and empirical flags agree.
pub(crate) const MAX_FUTURE_SKEW_DAYS: i64 = 1;

pub(super) fn is_date_within_age(
    date_str: &str,
    as_of: Option<NaiveDate>,
    max_age_days: i64,
) -> bool {
    let Some(today) = as_of else {
        return true;
    };
    let Ok(obs) = NaiveDate::parse_from_str(date_str.trim(), "%Y-%m-%d") else {
        return false;
    };
    let age = (today - obs).num_days();
    (-MAX_FUTURE_SKEW_DAYS..=max_age_days).contains(&age)
}

/// Fail-closed freshness gate for optional `as_of` / `window_end` timestamps whenever `as_of` is supplied.
pub(super) fn is_optional_date_fresh(
    date: Option<&str>,
    as_of: Option<NaiveDate>,
    max_age_days: i64,
) -> bool {
    if as_of.is_none() {
        return true;
    }
    date.is_some_and(|d| is_date_within_age(d, as_of, max_age_days))
}

fn is_fred_series_fresh(s: &crate::service::FredSeriesSummary, as_of: Option<NaiveDate>) -> bool {
    is_date_within_age(
        &s.observation_date,
        as_of,
        fred_series_max_age_days(&s.series_id),
    )
}

fn is_cot_series_fresh(c: &super::CftcCotStats, as_of: Option<NaiveDate>) -> bool {
    is_optional_date_fresh(c.as_of.as_deref(), as_of, COT_MAX_AGE_DAYS)
}

#[must_use]
pub fn is_wiki_spiking(wiki: &WikiStats) -> bool {
    // zero-fill: missing percentile/ratio fails both branches -> not spiking
    wiki.percentile_90d.unwrap_or(0.0) >= 90.0 || wiki.ratio_7d_to_90d_median.unwrap_or(0.0) >= 1.75
}

#[must_use]
pub(super) fn is_piotroski_weak(v: &super::PiotroskiProfile) -> bool {
    v.score <= 3 && (v.available_components == 9 || v.score + (9 - v.available_components) <= 3)
}

fn summarize_acute_events_90d(
    events: &[SecAcuteEventRecord],
    as_of: Option<NaiveDate>,
) -> (bool, bool, usize) {
    let mut has_distress = false;
    let mut has_debt_203 = false;
    for ev in events {
        if !is_date_within_age(&ev.filing_date, as_of, 90) {
            continue;
        }
        if ev.event_kind.is_distress_shock() {
            has_distress = true;
        }
        if ev.event_kind == SecAcuteEventKind::Item203DirectFinancialObligation {
            has_debt_203 = true;
        }
    }
    let form_144_distinct =
        super::positioning::summarize_form144_supply_90d(events, as_of).distinct_insiders;
    (has_distress, has_debt_203, form_144_distinct)
}

pub(super) fn is_high_sbc_burn(v: &super::SbcFcfProfile, market_cap_usd: Option<f64>) -> bool {
    if !(v.sbc_ttm_usd.is_finite() && v.sbc_ttm_usd > 0.0) {
        return false;
    }
    let rev_pos = v.revenue_ttm_usd.is_finite() && v.revenue_ttm_usd > 0.0;
    let rev_trigger = rev_pos && (v.sbc_ttm_usd / v.revenue_ttm_usd) >= 0.15;
    let mcap_trigger = market_cap_usd
        .filter(|mc| mc.is_finite() && *mc > 0.0)
        .is_some_and(|mc| (v.sbc_ttm_usd / mc) >= 0.04);
    // Equivalent to `sbc / ocf >= 0.50` when `ocf > 0`, remaining monotonically `true`
    // as `ocf` falls through zero whenever SBC >= 5% of revenue (no zero-crossing singularity).
    let ocf_trigger = rev_pos
        && (v.sbc_ttm_usd / v.revenue_ttm_usd) >= 0.05
        && v.ocf_ttm_usd.is_finite()
        && v.sbc_ttm_usd >= 0.50 * v.ocf_ttm_usd;
    rev_trigger || mcap_trigger || ocf_trigger
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CatalystShareAssessment {
    ConfirmedCatalyst,
    NarrativeNoCatalyst,
    Unavailable,
}

#[must_use]
fn classify_catalyst_share(share_pct: Option<f64>) -> CatalystShareAssessment {
    match share_pct.filter(|v| v.is_finite()) {
        Some(share) if share < NEWS_HARD_CATALYST_MIN_SHARE_PCT => {
            CatalystShareAssessment::NarrativeNoCatalyst
        }
        Some(_) => CatalystShareAssessment::ConfirmedCatalyst,
        None => CatalystShareAssessment::Unavailable,
    }
}

pub(super) fn is_exercise_financed_selling(insiders: &super::InsiderStats) -> bool {
    insiders
        .exercise_financed_sells_90d_usd
        .is_some_and(|financed| {
            financed > 0.0
                && insiders.other_sells.total_usd > 0.0
                && insiders.other_sells.tx_count >= 2
                && financed / insiders.other_sells.total_usd >= 0.5
        })
}

pub(super) fn eps_revision_direction(r: &super::EpsRevisionStats) -> (bool, bool) {
    let rising = r.rev_30d_pct.is_some_and(|v| v >= 2.0);
    let falling = !rising
        && (r.rev_30d_pct.is_some_and(|v| v <= -3.0) || r.rev_90d_pct.is_some_and(|v| v <= -5.0));
    (rising, falling)
}

pub(super) fn is_wiki_suppressed(wiki: &WikiStats) -> bool {
    matches!(
        wiki.spike_context,
        Some(WikiSpikeContext::ObituaryOrBiography | WikiSpikeContext::UnconfirmedCulturalOrBrand)
    )
}

#[must_use]
pub fn classify_contrarian_regime(inputs: &EmpiricalFlagInputs<'_>) -> ContrarianRegimeAssessment {
    super::regime::classify_regime(inputs, &super::regime::RegimeThresholds::DEFAULT)
}

/// The 30-day selling window is stale when it closed >14 days before `as_of`,
/// lies beyond `MAX_FUTURE_SKEW_DAYS` in the future, or fails to parse when `as_of` is given.
pub(super) fn selling_window_stale(window_end: Option<&str>, as_of: Option<&str>) -> bool {
    let Some((end, as_of)) = window_end.zip(as_of) else {
        return false;
    };
    let (Ok(end), Ok(as_of)) = (
        NaiveDate::parse_from_str(end.trim(), "%Y-%m-%d"),
        NaiveDate::parse_from_str(as_of.trim(), "%Y-%m-%d"),
    ) else {
        return true;
    };
    let age = (as_of - end).num_days();
    !(-MAX_FUTURE_SKEW_DAYS..=14).contains(&age)
}

#[must_use]
pub fn evaluate_empirical_flags(inputs: &EmpiricalFlagInputs<'_>) -> Vec<String> {
    let regime = classify_contrarian_regime(inputs);
    evaluate_empirical_flags_with_regime(inputs, &regime)
}

#[must_use]
pub(crate) fn evaluate_empirical_flags_with_regime(
    inputs: &EmpiricalFlagInputs<'_>,
    regime: &ContrarianRegimeAssessment,
) -> Vec<String> {
    let mut flags = Vec::new();
    let mut push = |flag: EmpiricalFlag| flags.push(flag.as_str().to_string());

    if let Some(wiki) = inputs.wiki
        && wiki.status == MetricStatus::Ok
        && !is_wiki_suppressed(wiki)
        && is_wiki_spiking(wiki)
    {
        push(EmpiricalFlag::WikiAttentionSpike);
    }

    if let Some(finra) = inputs.finra
        && finra.status == MetricStatus::Ok
        && let Some(p) = finra.percentile_90d
    {
        if p >= 90.0 {
            push(EmpiricalFlag::FinraShortTopDecile);
        } else if p <= 10.0 {
            push(EmpiricalFlag::FinraShortBottomDecile);
        }
    }

    if let Some(insiders) = inputs.insiders
        && insiders.status == MetricStatus::Ok
    {
        if insiders.discretionary_buys.distinct_insiders >= 2 {
            push(EmpiricalFlag::InsiderClusterBuying);
        }
        // Discretionary sales that mostly re-finance option exercises are noise, not conviction.
        let exercise_financed = is_exercise_financed_selling(insiders);
        if exercise_financed {
            push(EmpiricalFlag::InsiderExerciseFinancedSelling);
        }
        // Suppress heavy selling when the 30-day window closed long before
        // the reference date or when sales are majority exercise-financed noise.
        let stale_window = selling_window_stale(
            insiders
                .latest_discretionary_sell_date
                .as_deref()
                .or(insiders.net_30d_window_end.as_deref()),
            inputs.as_of,
        );
        if insiders.other_sells.tx_count >= 3
            && insiders.other_sells.distinct_insiders >= 2
            && insiders.discretionary_buys.tx_count == 0
            && !stale_window
            && !exercise_financed
        {
            push(EmpiricalFlag::InsiderHeavySelling);
        }
    }

    if let Some(prediction_markets) = inputs.prediction_markets
        && prediction_markets.status == MetricStatus::Ok
        && let Some(d) = prediction_markets.max_abs_delta_7d_pp
        && d >= 10.0
    {
        push(EmpiricalFlag::OddsSharpMove);
    }

    if let Some(r) = inputs.analyst_ratings
        && r.status == MetricStatus::Ok
        && let Some(buy_pct) = r.buy_pct
    {
        if buy_pct >= ANALYST_CROWDED_BUY_PCT {
            push(EmpiricalFlag::AnalystCrowdedBuy);
        } else if buy_pct <= ANALYST_CROWDED_SELL_HOLD_PCT {
            push(EmpiricalFlag::AnalystCrowdedSellOrHold);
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
        let pctl_threshold = if news_vel
            .baseline_windows
            .is_some_and(|n| n < super::NEWS_SPIKE_FULL_BASELINE_WINDOWS)
        {
            super::NEWS_SPIKE_SHORT_BASELINE_PCTL
        } else {
            NEWS_SPIKE_STANDALONE_PCTL
        };
        if clusters >= 4 && pubs >= 2 && pctl >= pctl_threshold && (z >= 2.5 || pois <= 0.005) {
            push(EmpiricalFlag::NewsVolumeSpike);
            match classify_catalyst_share(news_vel.catalyst_share_pct) {
                CatalystShareAssessment::ConfirmedCatalyst => {}
                CatalystShareAssessment::NarrativeNoCatalyst => {
                    push(EmpiricalFlag::NewsNarrativeSpikeNoCatalyst);
                }
                CatalystShareAssessment::Unavailable => {
                    push(EmpiricalFlag::NewsVolumeSpikeCatalystUnavailable);
                }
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
            push(EmpiricalFlag::RetailChatterSpike);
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
                EmpiricalFlag::ValuationPeBottomQuintile5y,
                EmpiricalFlag::ValuationPeTopQuintile5y,
            ),
            (
                val.pb_5y_pctl,
                EmpiricalFlag::ValuationPbBottomQuintile5y,
                EmpiricalFlag::ValuationPbTopQuintile5y,
            ),
            (
                val.ev_ebitda_5y_pctl,
                EmpiricalFlag::ValuationEvEbitdaBottomQuintile5y,
                EmpiricalFlag::ValuationEvEbitdaTopQuintile5y,
            ),
        ] {
            if let Some(p) = pctl {
                if p <= 20.0 {
                    cheap_multiple = true;
                    push(bottom_flag);
                }
                if p >= 80.0 {
                    rich_multiple = true;
                    push(top_flag);
                }
            }
        }

        if let Some(rev) = inputs.eps_revisions
            && rev.status == MetricStatus::Ok
        {
            // Do not fire falling-estimate flags when 30d revisions have actively turned positive.
            let (rising, falling) = eps_revision_direction(rev);
            if cheap_multiple && rising {
                push(EmpiricalFlag::ValuationDislocationPositiveRevisions);
            } else if cheap_multiple && falling {
                push(EmpiricalFlag::ValuationCheapFallingEstimates);
            }
            if rich_multiple && falling {
                push(EmpiricalFlag::ValuationRichFallingEstimates);
            }
        }
    }

    if let Some(f) = inputs.forensics {
        let t = &super::regime::RegimeThresholds::DEFAULT;
        if let MetricValue::Computed { value: ref v, .. } = f.sloan_accruals
            && v.ratio.is_finite()
            && v.ratio >= t.sloan_elevated_min_ratio
            && super::regime::sloan_hypergrowth_suppression(f, inputs.valuation, t).is_none()
        {
            if v.ratio >= t.sloan_high_min_ratio {
                push(EmpiricalFlag::SloanAccrualsHigh);
            } else {
                push(EmpiricalFlag::SloanAccrualsElevated);
            }
        }
        if let MetricValue::Computed { value: ref v, .. } = f.beneish
            && let Some(m) = v.m_score.filter(|x| x.is_finite())
        {
            match super::regime::evaluate_beneish_counterfactual(f, inputs.valuation, t) {
                super::regime::BeneishCounterfactualOutcome::Suppressed { .. } => {}
                super::regime::BeneishCounterfactualOutcome::DowngradedToGreyZone { .. } => {
                    push(EmpiricalFlag::BeneishMGreyZone);
                }
                super::regime::BeneishCounterfactualOutcome::RetainedManipulationWindow {
                    ..
                } => {
                    push(EmpiricalFlag::BeneishMManipulationWindow);
                }
                super::regime::BeneishCounterfactualOutcome::Ineligible => {
                    if m > t.beneish_manipulation_gt {
                        push(EmpiricalFlag::BeneishMManipulationWindow);
                    } else if m > t.beneish_grey_gt {
                        push(EmpiricalFlag::BeneishMGreyZone);
                    }
                }
            }
        }
        if let MetricValue::Computed { value: ref v, .. } = f.piotroski
            && is_piotroski_weak(v)
        {
            push(EmpiricalFlag::PiotroskiWeak);
        }
        if let MetricValue::Computed { value: ref v, .. } = f.sbc_fcf
            && is_high_sbc_burn(v, inputs.valuation.and_then(|val| val.market_cap_usd))
        {
            push(EmpiricalFlag::HighSbcBurn);
        }
        if let MetricValue::Computed { value: ref v, .. } = f.dilution
            && v.dilution_band == super::DilutionBand::ChronicDilution
        {
            push(EmpiricalFlag::ChronicDilution);
        }
        if let MetricValue::Computed { value: ref v, .. } = f.working_capital_divergence {
            if super::forensics::is_ar_wc_divergent_vals(
                v.ar_stretch_pct,
                v.delta_dso_days,
                t.wc_divergence_min_pp,
                t.wc_divergence_min_days,
            ) && super::regime::wc_hypergrowth_suppression(
                f,
                inputs.valuation,
                "Receivables",
                v.ar_stretch_pct,
            )
            .is_none()
            {
                push(EmpiricalFlag::ArOutpacingRevenue);
            }
            if super::forensics::is_inv_wc_divergent_vals(
                v.inventory_stretch_vs_revenue_pct,
                v.delta_dio_days,
                t.wc_divergence_min_pp,
                t.wc_divergence_min_days,
            ) && !v.inventory_stretch_vs_revenue_pct.is_some_and(|inv| {
                super::regime::wc_hypergrowth_suppression(f, inputs.valuation, "Inventory", inv)
                    .is_some()
            }) {
                push(EmpiricalFlag::InventoryOutpacingRevenue);
            }
        }
        if let MetricValue::Computed { value: ref v, .. } = f.roic
            && v.roic_5y_median_pct.is_some_and(|r| r >= 15.0)
        {
            push(EmpiricalFlag::CompoundingMoat);
        }
        if let MetricValue::Computed { value: ref v, .. } = f.refinancing_cliff
            && v.refinancing_cliff
        {
            push(EmpiricalFlag::RefinancingCliff);
        }
    }

    if let Some(cap) = inputs.capital
        && let MetricValue::Computed { value: ref sy, .. } = cap.shareholder_yield
    {
        if sy.buyback_mirage {
            push(EmpiricalFlag::BuybackMirage);
        }
        if sy.uncovered_payout {
            push(EmpiricalFlag::UncoveredPayout);
        }
    }

    let as_of_date = inputs
        .as_of
        .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok());
    if regime
        .forensic_triggers
        .contains(&super::classifications::ForensicTrigger::AcuteAccountingOrDistressShock)
    {
        push(EmpiricalFlag::SecAcuteDistressShock);
    }
    if let Some(diffs) = inputs.filing_diffs {
        let has_icfr_or_enforcement = diffs.iter().filter(|d| d.is_material).any(|d| {
            d.risk_keywords.is_some_and(|raw| {
                raw.split([',', ';'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .any(|kw| {
                        let kw_low = kw.to_ascii_lowercase();
                        let proxy_clawback = d.form == "DEF 14A"
                            && d.item_code == "clawback"
                            && kw_low == "restatement";
                        !proxy_clawback && super::regime::is_icfr_or_enforcement_keyword(&kw_low)
                    })
            })
        });
        if has_icfr_or_enforcement {
            push(EmpiricalFlag::UnresolvedIcfrOrEnforcementShock);
        }
    }
    if let Some(events) = inputs.acute_events {
        let (_, has_debt_obligation, form_144_count) =
            summarize_acute_events_90d(events, as_of_date);
        if has_debt_obligation {
            push(EmpiricalFlag::SecDebtObligationEvent);
        }
        if form_144_count >= 2 {
            push(EmpiricalFlag::Form144SupplyCluster);
        }
    }

    match regime.regime {
        Some(ContrarianRegime::ContrarianNeglect) => push(EmpiricalFlag::ContrarianNeglect),
        Some(ContrarianRegime::CrowdedContestedCompounder) => {
            push(EmpiricalFlag::CrowdedContestedCompounder);
        }
        Some(ContrarianRegime::ContestedCompounder) => push(EmpiricalFlag::ContestedCompounder),
        Some(ContrarianRegime::CrowdedValueTrap) => push(EmpiricalFlag::CrowdedValueTrap),
        Some(ContrarianRegime::ValueTrap) => push(EmpiricalFlag::ValueTrap),
        Some(ContrarianRegime::CrowdedRichDivergence) => {
            push(EmpiricalFlag::CrowdedRichDivergence);
        }
        Some(ContrarianRegime::RichMultipleDivergence) => {
            push(EmpiricalFlag::RichMultipleDivergence);
        }
        Some(ContrarianRegime::FundamentalDeterioration) => {
            push(EmpiricalFlag::FundamentalDeterioration);
        }
        None => {}
    }

    flags
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlagDescriptor {
    pub code: &'static str,
    pub label: &'static str,
    pub plain_english: &'static str,
    pub tone: SignalTone,
}

#[must_use]
pub fn describe_flag(code: &str) -> FlagDescriptor {
    match code {
        "wiki_attention_spike" => FlagDescriptor {
            code: "wiki_attention_spike",
            label: "Wikipedia attention spike",
            plain_english: "Wikipedia pageviews surged sharply above the 90-day baseline alongside concurrent market, news, or filing co-movement.",
            tone: SignalTone::Warning,
        },
        "finra_short_top_decile" => FlagDescriptor {
            code: "finra_short_top_decile",
            label: "Short-volume share in top 10% of 90-day history",
            plain_english: "Daily off-exchange TRF short-volume share sits in the top decile of the trailing 90-day distribution; off-exchange short volume reflects market-maker fills on buy flow as well as shorting, not standalone bearish positioning.",
            tone: SignalTone::Plain,
        },
        "finra_short_bottom_decile" => FlagDescriptor {
            code: "finra_short_bottom_decile",
            label: "Short-volume share in bottom 10% of 90-day history",
            plain_english: "Daily off-exchange TRF short-volume share sits in the bottom decile of the trailing 90-day distribution; off-exchange short volume reflects market-maker liquidity flow rather than standalone directional positioning.",
            tone: SignalTone::Plain,
        },
        "insider_cluster_buying" => FlagDescriptor {
            code: "insider_cluster_buying",
            label: "Multiple insiders made discretionary buys",
            plain_english: "Two or more distinct corporate insiders committed personal capital via open-market purchases.",
            tone: SignalTone::Positive,
        },
        "insider_heavy_selling" => FlagDescriptor {
            code: "insider_heavy_selling",
            label: "Heavy discretionary insider selling",
            plain_english: "Multiple recent non-routine discretionary insider sales occurred with zero offsetting insider buying.",
            tone: SignalTone::Danger,
        },
        "insider_exercise_financed_selling" => FlagDescriptor {
            code: "insider_exercise_financed_selling",
            label: "Sells financed by option exercises",
            plain_english: "At least half of recent insider dollar sales were paired with option exercises rather than outright stake reductions.",
            tone: SignalTone::Warning,
        },
        "odds_sharp_move" => FlagDescriptor {
            code: "odds_sharp_move",
            label: "Sharp prediction-market odds move",
            plain_english: "Linked prediction-market contract probabilities shifted by at least 10 percentage points over 7 days.",
            tone: SignalTone::Warning,
        },
        "analyst_crowded_buy" => FlagDescriptor {
            code: "analyst_crowded_buy",
            label: "Crowded analyst buy consensus",
            plain_english: "Sell-side analysts are >=85% Buy-rated, leaving expectations asymmetric against negative surprises.",
            tone: SignalTone::Warning,
        },
        "analyst_crowded_sell_or_hold" => FlagDescriptor {
            code: "analyst_crowded_sell_or_hold",
            label: "Crowded analyst sell/hold consensus",
            plain_english: "Sell-side buy share sits at or below 25%, reflecting depressed consensus expectations.",
            tone: SignalTone::Positive,
        },
        "news_volume_spike" => FlagDescriptor {
            code: "news_volume_spike",
            label: "News volume spike",
            plain_english: "Unique news story velocity jumped into the top 5% of 90-day history across multiple publishers.",
            tone: SignalTone::Warning,
        },
        "news_narrative_spike_no_catalyst" => FlagDescriptor {
            code: "news_narrative_spike_no_catalyst",
            label: "News spike without a clear catalyst",
            plain_english: "Media coverage spiked sharply while fewer than 40% of stories referenced hard corporate catalysts.",
            tone: SignalTone::Warning,
        },
        "news_volume_spike_catalyst_unavailable" => FlagDescriptor {
            code: "news_volume_spike_catalyst_unavailable",
            label: "News spike with unavailable catalyst share",
            plain_english: "Media coverage spiked sharply, but catalyst-share classification data is unavailable to confirm or rule out a hard corporate catalyst.",
            tone: SignalTone::Warning,
        },
        "retail_chatter_spike" => FlagDescriptor {
            code: "retail_chatter_spike",
            label: "Retail chatter spike",
            plain_english: "Social retail mention volume surged into the top decile or doubled alongside a top-25 rank jump.",
            tone: SignalTone::Warning,
        },
        "valuation_pe_bottom_quintile_5y" => FlagDescriptor {
            code: "valuation_pe_bottom_quintile_5y",
            label: "P/E in bottom 20% of 5-year history",
            plain_english: "Trailing earnings multiple trades in the cheapest quintile of its 5-year historical range.",
            tone: SignalTone::Positive,
        },
        "valuation_pb_bottom_quintile_5y" => FlagDescriptor {
            code: "valuation_pb_bottom_quintile_5y",
            label: "Price/book in bottom 20% of 5-year history",
            plain_english: "Price-to-book multiple trades in the bottom quintile of its 5-year historical range.",
            tone: SignalTone::Positive,
        },
        "valuation_ev_ebitda_bottom_quintile_5y" => FlagDescriptor {
            code: "valuation_ev_ebitda_bottom_quintile_5y",
            label: "EV/EBITDA in bottom 20% of 5-year history",
            plain_english: "Enterprise-value-to-EBITDA multiple trades in the bottom quintile of its 5-year range.",
            tone: SignalTone::Positive,
        },
        "valuation_pe_top_quintile_5y" => FlagDescriptor {
            code: "valuation_pe_top_quintile_5y",
            label: "P/E in top 20% of 5-year history",
            plain_english: "Trailing P/E multiple sits in the most expensive quintile of its 5-year history.",
            tone: SignalTone::Danger,
        },
        "valuation_pb_top_quintile_5y" => FlagDescriptor {
            code: "valuation_pb_top_quintile_5y",
            label: "Price/book in top 20% of 5-year history",
            plain_english: "Price-to-book ratio sits in the most expensive quintile of its 5-year history.",
            tone: SignalTone::Danger,
        },
        "valuation_ev_ebitda_top_quintile_5y" => FlagDescriptor {
            code: "valuation_ev_ebitda_top_quintile_5y",
            label: "EV/EBITDA in top 20% of 5-year history",
            plain_english: "EV/EBITDA sits in the most expensive quintile of its 5-year history.",
            tone: SignalTone::Danger,
        },
        "valuation_dislocation_positive_revisions" => FlagDescriptor {
            code: "valuation_dislocation_positive_revisions",
            label: "Low valuation with positive revisions",
            plain_english: "Multiples sit in the bottom 5-year quintile even as 30-day consensus EPS estimates are revising upward.",
            tone: SignalTone::Positive,
        },
        "valuation_cheap_falling_estimates" => FlagDescriptor {
            code: "valuation_cheap_falling_estimates",
            label: "Low valuation with falling estimates",
            plain_english: "Low headline multiples coincide with downward EPS revisions, signaling potential value-trap risk.",
            tone: SignalTone::Warning,
        },
        "valuation_rich_falling_estimates" => FlagDescriptor {
            code: "valuation_rich_falling_estimates",
            label: "High valuation with falling estimates",
            plain_english: "Expensive 5-year multiples combined with deteriorating earnings estimates create multiple-compression risk.",
            tone: SignalTone::Danger,
        },
        "sloan_accruals_high" => FlagDescriptor {
            code: "sloan_accruals_high",
            label: "Sloan accruals high (earnings run ahead of cash flow)",
            plain_english: "Non-cash accounting accruals exceed 10% of average assets, indicating reported earnings significantly outpace cash generation.",
            tone: SignalTone::Danger,
        },
        "sloan_accruals_elevated" => FlagDescriptor {
            code: "sloan_accruals_elevated",
            label: "Sloan accruals elevated",
            plain_english: "Accruals sit between 5% and 10% of average assets, warranting closer inspection of working-capital cash conversion.",
            tone: SignalTone::Warning,
        },
        "beneish_m_manipulation_window" => FlagDescriptor {
            code: "beneish_m_manipulation_window",
            label: "Beneish M-score in manipulation window",
            plain_english: "Beneish M-Score exceeds -1.49, matching historical accounting-manipulation patterns across receivables, margins, and accruals.",
            tone: SignalTone::Danger,
        },
        "beneish_m_grey_zone" => FlagDescriptor {
            code: "beneish_m_grey_zone",
            label: "Beneish M-score in grey zone",
            plain_english: "Beneish M-Score sits between -1.78 and -1.49, indicating borderline aggressive accounting ratios.",
            tone: SignalTone::Warning,
        },
        "piotroski_weak" => FlagDescriptor {
            code: "piotroski_weak",
            label: "Weak Piotroski F-score",
            plain_english: "Fundamental F-Score is 3 or lower across profitability, leverage, and efficiency checks.",
            tone: SignalTone::Warning,
        },
        "high_sbc_burn" => FlagDescriptor {
            code: "high_sbc_burn",
            label: "High stock-based compensation burn",
            plain_english: "Stock-based compensation is >=15% of revenue, >=4% of market cap, or >=50% of operating cash flow (with SBC >=5% of revenue), monotonically flagging heavy dilution relative to cash generation.",
            tone: SignalTone::Danger,
        },
        "chronic_dilution" => FlagDescriptor {
            code: "chronic_dilution",
            label: "Chronic share dilution (5y CAGR at least 5%)",
            plain_english: "Diluted share count expanded at >=5% annualized over 5 years, persistently eroding per-share ownership.",
            tone: SignalTone::Danger,
        },
        "ar_outpacing_revenue" => FlagDescriptor {
            code: "ar_outpacing_revenue",
            label: "Receivables outpacing revenue",
            plain_english: "Accounts receivable stretched at least 15% faster than revenue YoY with DSO expanding at least 5.0 days, signaling potential channel stuffing or slower collections.",
            tone: SignalTone::Warning,
        },
        "inventory_outpacing_revenue" => FlagDescriptor {
            code: "inventory_outpacing_revenue",
            label: "Inventory outpacing revenue",
            plain_english: "Inventory stretched at least 15% faster than revenue YoY with DIO expanding at least 5.0 days, raising demand-slowdown or obsolescence risk.",
            tone: SignalTone::Warning,
        },
        "compounding_moat" => FlagDescriptor {
            code: "compounding_moat",
            label: "Compounding moat (5y ROIC at least 15%)",
            plain_english: "5-year median ROIC is at least 15%, indicating durable capital efficiency above typical cost of capital.",
            tone: SignalTone::Positive,
        },
        "buyback_mirage" => FlagDescriptor {
            code: "buyback_mirage",
            label: "Buyback mirage (repurchases fail to shrink share count)",
            plain_english: "Cash spent on gross share buybacks failed to reduce diluted share count YoY or was offset >=75% by stock-based compensation.",
            tone: SignalTone::Danger,
        },
        "uncovered_payout" => FlagDescriptor {
            code: "uncovered_payout",
            label: "Uncovered cash dividend payout",
            plain_english: "Common cash dividends exceed SBC-adjusted free cash flow (or REIT FFO proxy), forcing payouts from cash reserves or new debt.",
            tone: SignalTone::Danger,
        },
        "refinancing_cliff" => FlagDescriptor {
            code: "refinancing_cliff",
            label: "Near-term debt refinancing cliff",
            plain_english: "Trailing interest coverage looks adequate (>=2.5x), but repricing maturing short-term debt at current Treasury + credit spread rates pushes pro-forma coverage below 1.75x or consumes >25% of FCF.",
            tone: SignalTone::Danger,
        },
        "sec_acute_distress_shock" => FlagDescriptor {
            code: "sec_acute_distress_shock",
            label: "Acute SEC distress/governance shock (90d)",
            plain_english: "Trailing 90-day submissions contain an 8-K Item 4.01 (auditor change), 4.02 (non-reliance/restatement), 2.04 (debt acceleration), or uncured late-filing NT 10-K/10-Q notice.",
            tone: SignalTone::Danger,
        },
        "unresolved_icfr_or_enforcement_shock" => FlagDescriptor {
            code: "unresolved_icfr_or_enforcement_shock",
            label: "Unresolved ICFR / enforcement / restatement disclosure",
            plain_english: "Material SEC filing diff discloses unresolved internal-control weakness, regulatory subpoena/investigation, or accounting restatement.",
            tone: SignalTone::Danger,
        },
        "sec_debt_obligation_event" => FlagDescriptor {
            code: "sec_debt_obligation_event",
            label: "New direct financial obligation (8-K Item 2.03)",
            plain_english: "Company reported a new direct financial obligation or off-balance-sheet commitment within the trailing 90 days.",
            tone: SignalTone::Warning,
        },
        "form_144_supply_cluster" => FlagDescriptor {
            code: "form_144_supply_cluster",
            label: "Clustered Form 144 planned insider sales",
            plain_english: "Two or more Form 144 notices of proposed insider sales were filed within the trailing 90 days.",
            tone: SignalTone::Warning,
        },
        "contrarian_neglect" => FlagDescriptor {
            code: "contrarian_neglect",
            label: "Contrarian neglect (cheap multiples + muted attention + intact fundamentals)",
            plain_english: "Compressed valuation coincides with intact cash-conversion/accrual forensics, zero 90-day acute SEC distress shocks, and muted retail chatter.",
            tone: SignalTone::Positive,
        },
        "crowded_contested_compounder" => FlagDescriptor {
            code: "crowded_contested_compounder",
            label: "Crowded contested compounder (cheap high-ROIC compounder + elevated attention + forensic disconfirmation)",
            plain_english: "Low multiples on a high-ROIC cash-generative compounder (5y ROIC >= 15% and positive SBC-adjusted FCF) coincide with baseline-elevated crowd attention and active forensic or positioning disconfirmation.",
            tone: SignalTone::Warning,
        },
        "contested_compounder" => FlagDescriptor {
            code: "contested_compounder",
            label: "Contested compounder (cheap high-ROIC compounder + forensic disconfirmation)",
            plain_english: "Low multiples on a high-ROIC cash-generative compounder (5y ROIC >= 15% and positive SBC-adjusted FCF) coincide with active forensic or positioning disconfirmation without baseline-elevated crowd attention.",
            tone: SignalTone::Warning,
        },
        "crowded_value_trap" => FlagDescriptor {
            code: "crowded_value_trap",
            label: "Crowded value trap (cheap multiples + elevated attention + forensic disconfirmation)",
            plain_english: "Low multiples coincide with baseline-elevated retail/news attention and active forensic or positioning disconfirmation.",
            tone: SignalTone::Danger,
        },
        "value_trap" => FlagDescriptor {
            code: "value_trap",
            label: "Value trap (cheap multiples + forensic disconfirmation)",
            plain_english: "Low multiples coincide with active forensic or positioning disconfirmation without baseline-elevated crowd attention.",
            tone: SignalTone::Danger,
        },
        "crowded_rich_divergence" => FlagDescriptor {
            code: "crowded_rich_divergence",
            label: "Crowded hype / fundamental divergence (rich multiples + elevated attention + forensic disconfirmation)",
            plain_english: "Expensive multiples coincide with baseline-elevated crowd attention and active cash-conversion, dilution, or SEC forensic warnings.",
            tone: SignalTone::Danger,
        },
        "rich_multiple_divergence" => FlagDescriptor {
            code: "rich_multiple_divergence",
            label: "Rich multiple / fundamental divergence (rich multiples + forensic disconfirmation)",
            plain_english: "Expensive multiples coincide with active cash-conversion, dilution, or SEC forensic warnings without elevated crowd hype.",
            tone: SignalTone::Warning,
        },
        "fundamental_deterioration" => FlagDescriptor {
            code: "fundamental_deterioration",
            label: "Fundamental deterioration (neutral/unconfirmed valuation + forensic disconfirmation)",
            plain_english: "Active forensic, cash-conversion, or SEC distress triggers detected without confirmed cheap or rich valuation extremes.",
            tone: SignalTone::Danger,
        },
        "crowded_fundamental_deterioration" => FlagDescriptor {
            code: "crowded_fundamental_deterioration",
            label: "Crowded fundamental deterioration (neutral/unconfirmed valuation + elevated attention + forensic disconfirmation)",
            plain_english: "Active forensic, cash-conversion, or SEC distress triggers coincide with baseline-elevated crowd attention without confirmed cheap or rich valuation extremes.",
            tone: SignalTone::Danger,
        },
        "bullish" => FlagDescriptor {
            code: "bullish",
            label: "Bullish",
            plain_english: "Linked prediction contract resolves YES in a direction favorable to the thesis.",
            tone: SignalTone::Plain,
        },
        "bearish" => FlagDescriptor {
            code: "bearish",
            label: "Bearish",
            plain_english: "Linked prediction contract resolves YES in a direction adverse to the thesis.",
            tone: SignalTone::Plain,
        },
        "macro" => FlagDescriptor {
            code: "macro",
            label: "Macro",
            plain_english: "Linked prediction contract tracks a broader macro condition.",
            tone: SignalTone::Plain,
        },
        _ => FlagDescriptor {
            code: "unknown",
            label: "Empirical flag",
            plain_english: "Triggered deterministic rule on persisted filing or market data.",
            tone: SignalTone::Plain,
        },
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
    #[expect(
        clippy::cast_possible_truncation,
        reason = "clamped to 0.0..=100.0 so rounded value always fits in i64"
    )]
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
    if !value.is_finite() {
        return format!("n/a {unit}");
    }
    if unit == "persons" {
        let rounded = value.round();
        if !(i64::MIN as f64..9_223_372_036_854_775_808.0).contains(&rounded) {
            return format!("n/a {unit}");
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "value is explicitly range-checked within i64 bounds"
        )]
        let n = rounded as i64;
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
    let recession_odds_high = super::select_diagnostic_recession_market(markets, as_of)
        .is_some_and(|m| m.consensus_prob_pct >= 30.0);
    let low_claims = find_fred("ICSA").is_some_and(|s| s.percentile_52w.is_some_and(|p| p <= 35.0));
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
        && (fund.latest_value >= 10.0
            || (fund.latest_value >= 5.0 && fund.percentile_52w.is_some_and(|p| p >= 85.0)))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::repo::SecXbrlQuarterRecord;
    use crate::stats::issuers::IssuerClass;
    use crate::stats::{ContrarianConvictionTier, ForensicsInput};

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
            ..Default::default()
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
            ..Default::default()
        });
        let inputs = EmpiricalFlagInputs {
            forensics: Some(&f),
            ..Default::default()
        };
        let flags = evaluate_empirical_flags(&inputs);
        assert!(flags.is_empty(), "got {flags:?}");
    }

    #[test]
    fn degraded_or_stale_crowd_telemetry_blocks_contrarian_neglect() {
        let rows = vec![
            fy_row("2024-12-31", 90.0, 120.0, 1000.0, 950.0),
            fy_row("2025-12-31", 100.0, 130.0, 1000.0, 1000.0),
        ];
        let forensics = crate::stats::compute_forensics(ForensicsInput {
            rows: &rows,
            issuer: IssuerClass::GeneralCorporate,
            cik: None,
            ..Default::default()
        });
        let valuation = ValuationStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-12-10".into()),
            sources: vec!["finnhub".into()],
            confidence_flag: None,
            market_cap_usd: None,
            enterprise_value_usd: None,
            pe_ttm: Some(10.0),
            pe_ttm_5y_median: Some(20.0),
            pe_ttm_5y_pctl: Some(15.0),
            forward_pe: None,
            pb: None,
            pb_5y_median: None,
            pb_5y_pctl: None,
            ev_ebitda: None,
            ev_ebitda_5y_median: None,
            ev_ebitda_5y_pctl: None,
            fcf_yield_pct: None,
            operating_margin_ttm_pct: None,
            net_cash_pct_mcap: None,
            gross_buyback_yield_pct: None,
            net_diluted_share_chg_yoy_pct: None,
            week_52_high_usd: None,
            week_52_low_usd: None,
            ev_components: None,
            fcf_yield_basis: None,
            suppressed_multiples: Vec::new(),
            pe_5y_band: None,
            pb_5y_band: None,
            ev_ebitda_5y_band: None,
            fcf_yield_tone: None,
            buyback_yield_tone: None,
            pe_suppression_reason: None,
            earnings_yield_ttm_pct: None,
            pe_ttm_display: None,
            forward_earnings_yield_pct: None,
            forward_pe_display: None,
            valuation_history_basis: None,
            pit_history_null_reason: None,
        };
        let fresh_chatter = RetailChatterStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-12-10".into()),
            source: Some("apewisdom".into()),
            sample_days: 30,
            rank: None,
            rank_24h_ago: None,
            mentions_24h: Some(0),
            mentions_24h_ago: None,
            upvotes_24h: None,
            percentile_90d: Some(15.0),
            mentions_log_mad_z: None,
            percentile_band: None,
            mentions_24h_ratio: None,
        };

        let ok_inputs = EmpiricalFlagInputs {
            valuation: Some(&valuation),
            forensics: Some(&forensics),
            retail_chatter: Some(&fresh_chatter),
            as_of: Some("2026-12-11"),
            crowd_telemetry_degraded: false,
            ..Default::default()
        };
        assert_eq!(
            classify_contrarian_regime(&ok_inputs).regime,
            Some(ContrarianRegime::ContrarianNeglect)
        );
        assert!(evaluate_empirical_flags(&ok_inputs).contains(&"contrarian_neglect".to_string()));

        let degraded_inputs = EmpiricalFlagInputs {
            crowd_telemetry_degraded: true,
            ..ok_inputs
        };
        assert_eq!(classify_contrarian_regime(&degraded_inputs).regime, None);
        assert!(
            !evaluate_empirical_flags(&degraded_inputs).contains(&"contrarian_neglect".to_string())
        );

        let stale_chatter = RetailChatterStats {
            as_of: Some("2026-11-01".into()),
            ..fresh_chatter.clone()
        };
        let stale_inputs = EmpiricalFlagInputs {
            retail_chatter: Some(&stale_chatter),
            ..ok_inputs
        };
        assert_eq!(classify_contrarian_regime(&stale_inputs).regime, None);
        assert!(
            !evaluate_empirical_flags(&stale_inputs).contains(&"contrarian_neglect".to_string())
        );
    }

    #[test]
    fn regime_selling_leg_mirrors_heavy_selling_guards_and_cluster_floor() {
        use crate::stats::{DiscretionaryClusterBuy30d, compute_insider_stats};

        let compressed_val = ValuationStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-12-10".into()),
            sources: vec!["finnhub".into()],
            confidence_flag: None,
            market_cap_usd: None,
            enterprise_value_usd: None,
            pe_ttm: Some(10.0),
            pe_ttm_5y_median: Some(20.0),
            pe_ttm_5y_pctl: Some(12.0),
            forward_pe: None,
            pb: None,
            pb_5y_median: None,
            pb_5y_pctl: None,
            ev_ebitda: None,
            ev_ebitda_5y_median: None,
            ev_ebitda_5y_pctl: None,
            fcf_yield_pct: None,
            operating_margin_ttm_pct: None,
            net_cash_pct_mcap: None,
            gross_buyback_yield_pct: None,
            net_diluted_share_chg_yoy_pct: None,
            week_52_high_usd: None,
            week_52_low_usd: None,
            ev_components: None,
            fcf_yield_basis: None,
            suppressed_multiples: Vec::new(),
            pe_5y_band: None,
            pb_5y_band: None,
            ev_ebitda_5y_band: None,
            fcf_yield_tone: None,
            buyback_yield_tone: None,
            pe_suppression_reason: None,
            earnings_yield_ttm_pct: None,
            pe_ttm_display: None,
            forward_earnings_yield_pct: None,
            forward_pe_display: None,
            valuation_history_basis: None,
            pit_history_null_reason: None,
        };
        let muted_chatter = RetailChatterStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-12-10".into()),
            source: Some("apewisdom".into()),
            sample_days: 30,
            rank: None,
            rank_24h_ago: None,
            mentions_24h: Some(0),
            mentions_24h_ago: None,
            upvotes_24h: None,
            percentile_90d: Some(15.0),
            mentions_log_mad_z: None,
            percentile_band: None,
            mentions_24h_ratio: None,
        };
        let elevated_chatter = RetailChatterStats {
            rank: Some(5),
            mentions_24h: Some(50),
            percentile_90d: Some(92.0),
            ..muted_chatter.clone()
        };
        let rows = vec![
            fy_row("2024-12-31", 90.0, 120.0, 1000.0, 950.0),
            fy_row("2025-12-31", 100.0, 130.0, 1000.0, 1000.0),
        ];
        let clean = crate::stats::compute_forensics(ForensicsInput {
            rows: &rows,
            issuer: IssuerClass::GeneralCorporate,
            cik: None,
            ..Default::default()
        });

        let mut sells = compute_insider_stats(&[], true, 0);
        sells.status = MetricStatus::Ok;
        sells.other_sells.distinct_insiders = 2;
        sells.net_30d_window_end = Some("2026-12-01".into());

        // Two sales are below the InsiderHeavySelling floor: no disconfirmation leg.
        sells.other_sells.tx_count = 2;
        let res = classify_contrarian_regime(&EmpiricalFlagInputs {
            valuation: Some(&compressed_val),
            forensics: Some(&clean),
            retail_chatter: Some(&elevated_chatter),
            insiders: Some(&sells),
            as_of: Some("2026-12-11"),
            ..Default::default()
        });
        assert_eq!(res.regime, None, "2 sales must not feed CrowdedValueTrap");

        // Three fresh-window sales mirror the flag and feed the trap.
        sells.other_sells.tx_count = 3;
        let res = classify_contrarian_regime(&EmpiricalFlagInputs {
            valuation: Some(&compressed_val),
            forensics: Some(&clean),
            retail_chatter: Some(&elevated_chatter),
            insiders: Some(&sells),
            as_of: Some("2026-12-11"),
            ..Default::default()
        });
        assert_eq!(res.regime, Some(ContrarianRegime::CrowdedValueTrap));
        assert!(
            res.reasons
                .contains(&"discretionary_insider_selling_or_144_supply".to_string())
        );

        // A stale 30d window (>14d before as_of) suppresses the leg, as in the flag.
        sells.net_30d_window_end = Some("2026-11-01".into());
        let res = classify_contrarian_regime(&EmpiricalFlagInputs {
            valuation: Some(&compressed_val),
            forensics: Some(&clean),
            retail_chatter: Some(&elevated_chatter),
            insiders: Some(&sells),
            as_of: Some("2026-12-11"),
            ..Default::default()
        });
        assert_eq!(
            res.regime, None,
            "stale selling window must not feed the trap"
        );

        // A future-dated 30d window (>1d past as_of) or malformed date is also rejected.
        sells.net_30d_window_end = Some("2026-12-16".into());
        let res = classify_contrarian_regime(&EmpiricalFlagInputs {
            valuation: Some(&compressed_val),
            forensics: Some(&clean),
            retail_chatter: Some(&elevated_chatter),
            insiders: Some(&sells),
            as_of: Some("2026-12-11"),
            ..Default::default()
        });
        assert_eq!(
            res.regime, None,
            "future-dated selling window beyond +1d skew must not feed the trap"
        );
        assert!(
            !evaluate_empirical_flags(&EmpiricalFlagInputs {
                insiders: Some(&sells),
                as_of: Some("2026-12-11"),
                ..Default::default()
            })
            .contains(&"insider_heavy_selling".to_string()),
            "future-dated selling window must not emit insider_heavy_selling"
        );

        // +1d UTC skew stays within tolerance.
        sells.net_30d_window_end = Some("2026-12-12".into());
        let res = classify_contrarian_regime(&EmpiricalFlagInputs {
            valuation: Some(&compressed_val),
            forensics: Some(&clean),
            retail_chatter: Some(&elevated_chatter),
            insiders: Some(&sells),
            as_of: Some("2026-12-11"),
            ..Default::default()
        });
        assert_eq!(res.regime, Some(ContrarianRegime::CrowdedValueTrap));

        // Single-insider 30d buy cluster must not elevate ContrarianNeglect.
        let mut buys = compute_insider_stats(&[], true, 0);
        buys.status = MetricStatus::Ok;
        buys.discretionary_cluster_buy_30d = Some(DiscretionaryClusterBuy30d {
            distinct_insiders: 1,
            c_suite_insiders: 1,
            officer_insiders: 0,
            tx_count: 1,
            total_usd: 50_000.0,
            role_weighted_usd: 150_000.0,
            median_stake_increase_pct: None,
            window_start: Some("2026-11-11".into()),
            window_end: Some("2026-12-01".into()),
        });
        let res = classify_contrarian_regime(&EmpiricalFlagInputs {
            valuation: Some(&compressed_val),
            forensics: Some(&clean),
            retail_chatter: Some(&muted_chatter),
            insiders: Some(&buys),
            as_of: Some("2026-12-11"),
            ..Default::default()
        });
        assert_eq!(res.regime, Some(ContrarianRegime::ContrarianNeglect));
        assert_eq!(
            res.conviction_tier,
            Some(ContrarianConvictionTier::Standard),
            "single-insider cluster must not reach Elevated (flag floor is >=2)"
        );
        buys.discretionary_cluster_buy_30d
            .as_mut()
            .unwrap()
            .distinct_insiders = 2;
        let res = classify_contrarian_regime(&EmpiricalFlagInputs {
            valuation: Some(&compressed_val),
            forensics: Some(&clean),
            retail_chatter: Some(&muted_chatter),
            insiders: Some(&buys),
            as_of: Some("2026-12-11"),
            ..Default::default()
        });
        assert_eq!(
            res.conviction_tier,
            Some(ContrarianConvictionTier::Elevated)
        );
    }

    #[test]
    fn forensics_intact_rejects_roic_only_incomplete_beneish_and_trap_disqualifiers() {
        use super::super::{
            BeneishComponents, BeneishProfile, BeneishZone, DilutionBand, DilutionProfile,
            PeriodBasis, RefinancingStress, RefinancingTier, RoicProfile, SbcFcfProfile,
        };
        use crate::stats::capital::{BuybackEfficiency, CapitalStats, NetShareholderYield};

        let compressed_val = ValuationStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-12-10".into()),
            sources: vec!["finnhub".into()],
            confidence_flag: None,
            market_cap_usd: None,
            enterprise_value_usd: None,
            pe_ttm: Some(10.0),
            pe_ttm_5y_median: Some(20.0),
            pe_ttm_5y_pctl: Some(12.0),
            forward_pe: None,
            pb: None,
            pb_5y_median: None,
            pb_5y_pctl: None,
            ev_ebitda: None,
            ev_ebitda_5y_median: None,
            ev_ebitda_5y_pctl: None,
            fcf_yield_pct: None,
            operating_margin_ttm_pct: None,
            net_cash_pct_mcap: None,
            gross_buyback_yield_pct: None,
            net_diluted_share_chg_yoy_pct: None,
            week_52_high_usd: None,
            week_52_low_usd: None,
            ev_components: None,
            fcf_yield_basis: None,
            suppressed_multiples: Vec::new(),
            pe_5y_band: None,
            pb_5y_band: None,
            ev_ebitda_5y_band: None,
            fcf_yield_tone: None,
            buyback_yield_tone: None,
            pe_suppression_reason: None,
            earnings_yield_ttm_pct: None,
            pe_ttm_display: None,
            forward_earnings_yield_pct: None,
            forward_pe_display: None,
            valuation_history_basis: None,
            pit_history_null_reason: None,
        };
        let muted_chatter = RetailChatterStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-12-10".into()),
            source: Some("apewisdom".into()),
            sample_days: 30,
            rank: None,
            rank_24h_ago: None,
            mentions_24h: Some(0),
            mentions_24h_ago: None,
            upvotes_24h: None,
            percentile_90d: Some(15.0),
            mentions_log_mad_z: None,
            percentile_band: None,
            mentions_24h_ratio: None,
        };
        let elevated_chatter = RetailChatterStats {
            rank: Some(5),
            mentions_24h: Some(50),
            percentile_90d: Some(92.0),
            ..muted_chatter.clone()
        };

        let blank_forensics = |issuer_class: IssuerClass| ForensicsStats {
            issuer_class,
            sbc_fcf: MetricValue::unavailable(&["ocf"]),
            dilution: MetricValue::unavailable(&["diluted_shares"]),
            sloan_accruals: MetricValue::unavailable(&["net_income"]),
            piotroski: MetricValue::unavailable(&["net_income"]),
            beneish: MetricValue::unavailable(&["revenue"]),
            working_capital_divergence: MetricValue::unavailable(&["accounts_receivable"]),
            roic: MetricValue::unavailable(&["operating_income"]),
            refinancing_cliff: MetricValue::unavailable(&["short_term_debt"]),
            balance_sheet_delta: MetricValue::unavailable(&["total_debt"]),
            acute_sec_shocks_90d: Vec::new(),
            acute_sec_events_90d: Vec::new(),
        };

        // 1. ROIC-only Computed (even negative ROIC) must NOT qualify for ContrarianNeglect.
        let mut roic_only = blank_forensics(IssuerClass::GeneralCorporate);
        roic_only.roic = MetricValue::computed(
            RoicProfile {
                annual: vec![("2024-12-31".into(), -5.0), ("2025-12-31".into(), -8.0)],
                roic_5y_median_pct: Some(-6.5),
                roiic_3y_pct: None,
                roiic_5y_pct: None,
                note: String::new(),
                is_compounding_moat: false,
            },
            None,
        );
        let roic_inputs = EmpiricalFlagInputs {
            valuation: Some(&compressed_val),
            forensics: Some(&roic_only),
            retail_chatter: Some(&muted_chatter),
            as_of: Some("2026-12-11"),
            ..Default::default()
        };
        assert_eq!(classify_contrarian_regime(&roic_inputs).regime, None);

        // 2. Incomplete Beneish (m_score: None) alone must NOT qualify for ContrarianNeglect.
        let mut incomplete_ben = blank_forensics(IssuerClass::GeneralCorporate);
        incomplete_ben.beneish = MetricValue::computed(
            BeneishProfile {
                components: BeneishComponents {
                    dsri: Some(1.0),
                    gmi: Some(1.0),
                    aqi: Some(1.0),
                    sgi: Some(1.0),
                    depi: None,
                    sgai: None,
                    lvgi: None,
                    tata: None,
                },
                m_score: None,
                m_score_ex_hypergrowth: None,
                missing_components: vec!["DEPI".into()],
                restated_inputs: false,
                zone: BeneishZone::Incomplete,
                null_reason: None,
            },
            None,
        );
        let ben_inputs = EmpiricalFlagInputs {
            valuation: Some(&compressed_val),
            forensics: Some(&incomplete_ben),
            retail_chatter: Some(&muted_chatter),
            as_of: Some("2026-12-11"),
            ..Default::default()
        };
        assert_eq!(classify_contrarian_regime(&ben_inputs).regime, None);

        // Base intact forensics (clean Sloan) for testing newly added disqualifiers.
        let base_rows = vec![
            fy_row("2024-12-31", 90.0, 120.0, 1000.0, 950.0),
            fy_row("2025-12-31", 100.0, 130.0, 1000.0, 1000.0),
        ];
        let clean_forensics = crate::stats::compute_forensics(ForensicsInput {
            rows: &base_rows,
            issuer: IssuerClass::GeneralCorporate,
            cik: None,
            ..Default::default()
        });

        // 3. 3y-only ChronicDilution blocks ContrarianNeglect, emits chronic_dilution, and feeds CrowdedValueTrap.
        let mut dil_forensics = clean_forensics.clone();
        dil_forensics.dilution = MetricValue::computed(
            DilutionProfile {
                diluted_share_cagr_3y_pct: Some(7.5),
                diluted_share_cagr_5y_pct: None,
                net_share_change_5y_pct: None,
                gross_buybacks_5y_usd: None,
                net_cost_per_share_retired_usd: None,
                split_adjusted: true,
                headline_cagr_pct: Some(7.5),
                dilution_band: DilutionBand::ChronicDilution,
                headline_horizon_years: Some(3),
            },
            None,
        );
        let dil_muted = EmpiricalFlagInputs {
            valuation: Some(&compressed_val),
            forensics: Some(&dil_forensics),
            retail_chatter: Some(&muted_chatter),
            as_of: Some("2026-12-11"),
            ..Default::default()
        };
        assert_eq!(
            classify_contrarian_regime(&dil_muted).regime,
            Some(ContrarianRegime::ValueTrap)
        );
        assert!(evaluate_empirical_flags(&dil_muted).contains(&"chronic_dilution".to_string()));
        let dil_elevated = EmpiricalFlagInputs {
            retail_chatter: Some(&elevated_chatter),
            ..dil_muted
        };
        assert_eq!(
            classify_contrarian_regime(&dil_elevated).regime,
            Some(ContrarianRegime::CrowdedValueTrap)
        );

        // 4. SbcTurnsPositiveFcfNegative (even when sbc_pct_ocf < 50% and sbc_pct_rev < 15%)
        // blocks ContrarianNeglect and feeds CrowdedValueTrap.
        let mut sbc_flip = clean_forensics.clone();
        sbc_flip.sbc_fcf = MetricValue::computed(
            SbcFcfProfile {
                ocf_ttm_usd: 100.0,
                capex_ttm_usd: 60.0,
                sbc_ttm_usd: 45.0,
                revenue_ttm_usd: 1000.0,
                fcf_ttm_usd: 40.0,
                sbc_adjusted_fcf_ttm_usd: -5.0,
                sbc_pct_ocf: Some(45.0),
                sbc_pct_revenue: 4.5,
                confidence_flags: Vec::new(),
                period_basis: PeriodBasis::LatestFy,
                fcf_negative: false,
            },
            None,
        );
        let sbc_muted = EmpiricalFlagInputs {
            valuation: Some(&compressed_val),
            forensics: Some(&sbc_flip),
            retail_chatter: Some(&muted_chatter),
            as_of: Some("2026-12-11"),
            ..Default::default()
        };
        assert_eq!(
            classify_contrarian_regime(&sbc_muted).regime,
            Some(ContrarianRegime::ValueTrap)
        );
        let sbc_elevated = EmpiricalFlagInputs {
            retail_chatter: Some(&elevated_chatter),
            ..sbc_muted
        };
        assert_eq!(
            classify_contrarian_regime(&sbc_elevated).regime,
            Some(ContrarianRegime::CrowdedValueTrap)
        );

        // 5. RefinancingTier::Stressed blocks ContrarianNeglect and feeds CrowdedValueTrap.
        let stressed_cap = CapitalStats {
            issuer_class: IssuerClass::GeneralCorporate,
            waterfall_ttm: MetricValue::unavailable(&["ocf"]),
            waterfall_period_basis: None,
            buyback_efficiency: MetricValue::<BuybackEfficiency>::unavailable(&["buybacks"]),
            shareholder_yield: MetricValue::<NetShareholderYield>::unavailable(&["ocf"]),
            refinancing: MetricValue::computed(
                RefinancingStress {
                    debt_ebitda: Some(5.5),
                    interest_coverage: Some(1.2),
                    hy_oas_pct: Some(6.0),
                    ig_oas_pct: None,
                    tier: RefinancingTier::Stressed,
                },
                None,
            ),
        };
        let stress_muted = EmpiricalFlagInputs {
            valuation: Some(&compressed_val),
            forensics: Some(&clean_forensics),
            capital: Some(&stressed_cap),
            retail_chatter: Some(&muted_chatter),
            as_of: Some("2026-12-11"),
            ..Default::default()
        };
        assert_eq!(
            classify_contrarian_regime(&stress_muted).regime,
            Some(ContrarianRegime::ValueTrap)
        );
        let stress_elevated = EmpiricalFlagInputs {
            retail_chatter: Some(&elevated_chatter),
            ..stress_muted
        };
        assert_eq!(
            classify_contrarian_regime(&stress_elevated).regime,
            Some(ContrarianRegime::CrowdedValueTrap)
        );

        // 6. BankOrInsurer and Reit remain ineligible for ContrarianNeglect.
        for issuer in [IssuerClass::BankOrInsurer, IssuerClass::Reit] {
            let f = crate::stats::compute_forensics(ForensicsInput {
                rows: &base_rows,
                issuer,
                cik: None,
                ..Default::default()
            });
            let inputs = EmpiricalFlagInputs {
                valuation: Some(&compressed_val),
                forensics: Some(&f),
                retail_chatter: Some(&muted_chatter),
                as_of: Some("2026-12-11"),
                ..Default::default()
            };
            assert_eq!(classify_contrarian_regime(&inputs).regime, None);
        }
    }

    #[test]
    fn macro_synthesis_ignores_expired_recession_contracts() {
        use crate::service::FredSeriesSummary;
        use crate::stats::CrossVenueMacroMarket;
        use chrono::NaiveDate;

        let today = NaiveDate::from_ymd_opt(2026, 12, 11);
        let fred = vec![
            FredSeriesSummary {
                series_id: "SAHMREALTIME".into(),
                label: "Sahm Rule".into(),
                category: "Recession".into(),
                unit: "pp".into(),
                observation_date: "2026-11-01".into(),
                latest_value: -0.03,
                ..Default::default()
            },
            FredSeriesSummary {
                series_id: "ICSA".into(),
                label: "Initial Jobless Claims".into(),
                category: "Labor".into(),
                unit: "persons".into(),
                observation_date: "2026-12-05".into(),
                latest_value: 193_000.0,
                percentile_52w: Some(10.0),
                ..Default::default()
            },
        ];
        let expired = CrossVenueMacroMarket {
            category: "Recession".into(),
            title: "Stale 2025 recession?".into(),
            consensus_prob_pct: 90.0,
            spread_pp: None,
            polymarket_prob_pct: Some(90.0),
            kalshi_prob_pct: None,
            polymarket_volume_usd: Some(5_000_000.0),
            kalshi_notional_volume_usd: None,
            total_volume_usd: Some(5_000_000.0),
            end_date: Some("2026-06-30".into()),
            venues: vec!["polymarket".into()],
            urls: vec![],
            is_wide_spread: false,
        };
        let active_low = CrossVenueMacroMarket {
            category: "Recession".into(),
            title: "Will there be a recession in 2027?".into(),
            consensus_prob_pct: 20.0,
            spread_pp: None,
            polymarket_prob_pct: None,
            kalshi_prob_pct: Some(20.0),
            polymarket_volume_usd: None,
            kalshi_notional_volume_usd: Some(200_000.0),
            total_volume_usd: Some(200_000.0),
            end_date: Some("2028-01-31".into()),
            venues: vec!["kalshi".into()],
            urls: vec![],
            is_wide_spread: false,
        };
        let synth_low = evaluate_macro_regime_synthesis_as_of(
            &fred,
            &[],
            &[expired.clone(), active_low],
            None,
            &[],
            &[],
            None,
            today,
        );
        assert!(
            !synth_low
                .divergence_flags
                .iter()
                .any(|f| f.contains("Narrative vs. labor")),
            "expired 2025 contract should not trigger Narrative vs. labor: {:?}",
            synth_low.divergence_flags
        );

        let active_high = CrossVenueMacroMarket {
            category: "Recession".into(),
            title: "Will there be a recession in 2027?".into(),
            consensus_prob_pct: 35.0,
            spread_pp: None,
            polymarket_prob_pct: None,
            kalshi_prob_pct: Some(35.0),
            polymarket_volume_usd: None,
            kalshi_notional_volume_usd: Some(200_000.0),
            total_volume_usd: Some(200_000.0),
            end_date: Some("2028-01-31".into()),
            venues: vec!["kalshi".into()],
            urls: vec![],
            is_wide_spread: false,
        };
        let synth_high = evaluate_macro_regime_synthesis_as_of(
            &fred,
            &[],
            &[expired, active_high],
            None,
            &[],
            &[],
            None,
            today,
        );
        assert!(
            synth_high
                .divergence_flags
                .iter()
                .any(|f| f.contains("Narrative vs. labor")),
            "active 2027 contract >=30% should trigger Narrative vs. labor: {:?}",
            synth_high.divergence_flags
        );
    }

    #[test]
    fn news_spike_with_missing_catalyst_share_emits_explicit_unavailable_flag() {
        let news = NewsVelocityStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-12-11".into()),
            baseline_source: Some("finnhub".into()),
            sample_days: 45,
            confidence_flag: Some("high".into()),
            unique_clusters_3d: Some(6),
            raw_articles_3d: Some(10),
            syndication_ratio_3d: Some(1.67),
            distinct_publishers_3d: Some(3),
            median_90d_3d_clusters: Some(1.0),
            ratio_3d_to_90d_median: Some(6.0),
            percentile_90d: Some(97.0),
            log_mad_z: Some(3.1),
            poisson_tail_p: Some(0.0001),
            dominant_event_type: None,
            catalyst_share_pct: None,
            event_breakdown_3d: None,
            percentile_band: None,
            baseline_windows: None,
        };
        let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
            news_velocity: Some(&news),
            ..Default::default()
        });
        assert!(flags.contains(&"news_volume_spike".to_string()));
        assert!(
            flags.contains(&"news_volume_spike_catalyst_unavailable".to_string()),
            "missing catalyst_share_pct must emit explicit unavailable flag: {flags:?}"
        );
        assert!(
            !flags.contains(&"news_narrative_spike_no_catalyst".to_string()),
            "missing catalyst_share_pct must not claim narrative without catalyst: {flags:?}"
        );
    }

    #[test]
    fn wiki_attention_spike_description_accurately_states_co_movement() {
        let desc = describe_flag("wiki_attention_spike");
        assert!(
            !desc
                .plain_english
                .contains("without a verified corporate-only catalyst"),
            "wiki_attention_spike prose inverted co-movement gate: {}",
            desc.plain_english
        );
        assert!(
            desc.plain_english.contains("co-movement"),
            "wiki_attention_spike prose should describe concurrent co-movement: {}",
            desc.plain_english
        );
    }

    #[test]
    fn is_date_within_age_rejects_future_dates_beyond_one_day() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 11);
        assert!(is_date_within_age("2026-12-12", today, 7));
        assert!(is_date_within_age("2026-12-11", today, 7));
        assert!(is_date_within_age("2026-12-04", today, 7));
        assert!(!is_date_within_age("2026-12-03", today, 7));
        assert!(!is_date_within_age("2026-12-13", today, 7));
        assert!(!is_date_within_age("2026-12-18", today, 7));
    }

    #[test]
    fn contrarian_neglect_fails_closed_when_as_of_or_cluster_window_end_missing() {
        use super::super::{DiscretionaryClusterBuy30d, compute_insider_stats};

        let rows = vec![
            fy_row("2024-12-31", 90.0, 120.0, 1000.0, 950.0),
            fy_row("2025-12-31", 100.0, 130.0, 1000.0, 1000.0),
        ];
        let forensics = crate::stats::compute_forensics(ForensicsInput {
            rows: &rows,
            issuer: IssuerClass::GeneralCorporate,
            cik: None,
            ..Default::default()
        });
        let valuation = ValuationStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-12-10".into()),
            sources: vec!["finnhub".into()],
            confidence_flag: None,
            market_cap_usd: None,
            enterprise_value_usd: None,
            pe_ttm: Some(10.0),
            pe_ttm_5y_median: Some(20.0),
            pe_ttm_5y_pctl: Some(15.0),
            forward_pe: None,
            pb: None,
            pb_5y_median: None,
            pb_5y_pctl: None,
            ev_ebitda: None,
            ev_ebitda_5y_median: None,
            ev_ebitda_5y_pctl: None,
            fcf_yield_pct: None,
            operating_margin_ttm_pct: None,
            net_cash_pct_mcap: None,
            gross_buyback_yield_pct: None,
            net_diluted_share_chg_yoy_pct: None,
            week_52_high_usd: None,
            week_52_low_usd: None,
            ev_components: None,
            fcf_yield_basis: None,
            suppressed_multiples: Vec::new(),
            pe_5y_band: None,
            pb_5y_band: None,
            ev_ebitda_5y_band: None,
            fcf_yield_tone: None,
            buyback_yield_tone: None,
            pe_suppression_reason: None,
            earnings_yield_ttm_pct: None,
            pe_ttm_display: None,
            forward_earnings_yield_pct: None,
            forward_pe_display: None,
            valuation_history_basis: None,
            pit_history_null_reason: None,
        };
        let muted_chatter_no_as_of = RetailChatterStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: None,
            source: Some("apewisdom".into()),
            sample_days: 30,
            rank: None,
            rank_24h_ago: None,
            mentions_24h: Some(0),
            mentions_24h_ago: None,
            upvotes_24h: None,
            percentile_90d: Some(15.0),
            mentions_log_mad_z: None,
            percentile_band: None,
            mentions_24h_ratio: None,
        };
        assert_eq!(
            classify_contrarian_regime(&EmpiricalFlagInputs {
                valuation: Some(&valuation),
                forensics: Some(&forensics),
                retail_chatter: Some(&muted_chatter_no_as_of),
                as_of: Some("2026-12-11"),
                ..Default::default()
            })
            .regime,
            None,
            "missing retail_chatter.as_of must fail closed"
        );

        let muted_wiki_no_as_of = WikiStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: None,
            slug: Some("Test".into()),
            slug_verified: true,
            spike_context: None,
            avg_7d_views_per_day: Some(100.0),
            median_90d_views_per_day: Some(150.0),
            ratio_7d_to_90d_median: Some(0.67),
            percentile_90d: Some(20.0),
            log_z_score: None,
            log_mad_z: None,
            sample_days: 40,
            percentile_band: None,
            is_possible_redirect: false,
        };
        assert_eq!(
            classify_contrarian_regime(&EmpiricalFlagInputs {
                valuation: Some(&valuation),
                forensics: Some(&forensics),
                wiki: Some(&muted_wiki_no_as_of),
                as_of: Some("2026-12-11"),
                ..Default::default()
            })
            .regime,
            None,
            "missing wiki.as_of must fail closed"
        );

        let fresh_wiki = WikiStats {
            as_of: Some("2026-12-10".into()),
            ..muted_wiki_no_as_of
        };
        let mut insiders_missing_window_end = compute_insider_stats(&[], true, 0);
        insiders_missing_window_end.status = MetricStatus::Ok;
        insiders_missing_window_end.discretionary_cluster_buy_30d =
            Some(DiscretionaryClusterBuy30d {
                distinct_insiders: 2,
                c_suite_insiders: 1,
                officer_insiders: 1,
                tx_count: 2,
                total_usd: 50_000.0,
                role_weighted_usd: 150_000.0,
                median_stake_increase_pct: None,
                window_start: Some("2026-11-11".into()),
                window_end: None,
            });
        let res = classify_contrarian_regime(&EmpiricalFlagInputs {
            valuation: Some(&valuation),
            forensics: Some(&forensics),
            wiki: Some(&fresh_wiki),
            insiders: Some(&insiders_missing_window_end),
            as_of: Some("2026-12-11"),
            ..Default::default()
        });
        assert_eq!(res.regime, Some(ContrarianRegime::ContrarianNeglect));
        assert_eq!(
            res.conviction_tier,
            Some(ContrarianConvictionTier::Standard),
            "missing discretionary_cluster_buy_30d.window_end must fail closed on Elevated tier"
        );
    }

    #[test]
    fn macro_divergence_flags_cot_split_and_credit_funding_boundaries() {
        use super::super::CftcCotStats;
        use crate::service::FredSeriesSummary;

        let today = NaiveDate::from_ymd_opt(2026, 12, 11);
        let mk_cot = |as_of: &str, status: MetricStatus, div_pp: f64| CftcCotStats {
            status,
            reason: None,
            as_of: Some(as_of.into()),
            contract_code: "13874A".into(),
            market_name: "E-MINI S&P 500".into(),
            open_interest_contracts: Some(1_000_000.0),
            noncomm_long_contracts: None,
            noncomm_short_contracts: None,
            noncomm_net_contracts: None,
            noncomm_net_pct_oi: Some(2.0),
            noncomm_net_4w_change_contracts: None,
            percentile_52w: Some(50.0),
            sample_weeks: if status == MetricStatus::Ok { 26 } else { 25 },
            report_type: Some("tff".into()),
            fast_money_label: Some("Leveraged Money".into()),
            slow_money_label: Some("Asset Managers".into()),
            fast_money_net_contracts: None,
            fast_money_net_pct_oi: Some(-8.0),
            fast_money_percentile_52w: Some(40.0),
            slow_money_net_contracts: None,
            slow_money_net_pct_oi: Some(7.0),
            slow_money_percentile_52w: Some(60.0),
            fast_vs_slow_divergence_pp: Some(div_pp),
            percentile_band: None,
            fast_slow_divergence_elevated: false,
        };

        // 14.9pp below threshold, Thin (<26w) blocked, 22d stale blocked; 15.0pp + Ok + 21d fires.
        let s_below = evaluate_macro_regime_synthesis_as_of(
            &[],
            &[mk_cot("2026-11-20", MetricStatus::Ok, 14.9)],
            &[],
            None,
            &[],
            &[],
            None,
            today,
        );
        assert!(!s_below.divergence_flags.iter().any(|f| f.contains("split")));

        let s_thin = evaluate_macro_regime_synthesis_as_of(
            &[],
            &[mk_cot("2026-11-20", MetricStatus::Thin, 20.0)],
            &[],
            None,
            &[],
            &[],
            None,
            today,
        );
        assert!(!s_thin.divergence_flags.iter().any(|f| f.contains("split")));

        let s_stale = evaluate_macro_regime_synthesis_as_of(
            &[],
            &[mk_cot("2026-11-19", MetricStatus::Ok, 20.0)], // 22 days old
            &[],
            None,
            &[],
            &[],
            None,
            today,
        );
        assert!(!s_stale.divergence_flags.iter().any(|f| f.contains("split")));

        let s_fire = evaluate_macro_regime_synthesis_as_of(
            &[],
            &[mk_cot("2026-11-20", MetricStatus::Ok, 15.0)], // exactly 21 days old
            &[],
            None,
            &[],
            &[],
            None,
            today,
        );
        assert!(
            s_fire.divergence_flags.iter().any(|f| f.contains("split")),
            "15.0pp + Ok + 21d should trigger COT split: {:?}",
            s_fire.divergence_flags
        );

        // Credit vs funding boundaries: HY <= 20th pctl AND (SOFR-IORB >= 10bps OR >= 85th pctl).
        let mk_fred = |id: &str, val: f64, pctl: f64| FredSeriesSummary {
            series_id: id.into(),
            label: id.into(),
            category: "Credit".into(),
            unit: "bps".into(),
            observation_date: "2026-12-10".into(),
            latest_value: val,
            percentile_52w: Some(pctl),
            ..Default::default()
        };
        let cf_no_hy = evaluate_macro_regime_synthesis_as_of(
            &[
                mk_fred("BAMLH0A0HYM2", 3.0, 20.1),
                mk_fred("DERIVED_SOFR_IORB_BPS", 12.0, 90.0),
            ],
            &[],
            &[],
            None,
            &[],
            &[],
            None,
            today,
        );
        assert!(
            !cf_no_hy
                .divergence_flags
                .iter()
                .any(|f| f.contains("Credit vs. funding"))
        );

        let cf_no_fund = evaluate_macro_regime_synthesis_as_of(
            &[
                mk_fred("BAMLH0A0HYM2", 3.0, 20.0),
                mk_fred("DERIVED_SOFR_IORB_BPS", 9.9, 84.9),
            ],
            &[],
            &[],
            None,
            &[],
            &[],
            None,
            today,
        );
        assert!(
            !cf_no_fund
                .divergence_flags
                .iter()
                .any(|f| f.contains("Credit vs. funding"))
        );

        let cf_pctl_fire = evaluate_macro_regime_synthesis_as_of(
            &[
                mk_fred("BAMLH0A0HYM2", 3.0, 20.0),
                mk_fred("DERIVED_SOFR_IORB_BPS", 5.0, 85.0),
            ],
            &[],
            &[],
            None,
            &[],
            &[],
            None,
            today,
        );
        assert!(
            cf_pctl_fire
                .divergence_flags
                .iter()
                .any(|f| f.contains("Credit vs. funding"))
        );

        let cf_bps_fire = evaluate_macro_regime_synthesis_as_of(
            &[
                mk_fred("BAMLH0A0HYM2", 3.0, 15.0),
                mk_fred("DERIVED_SOFR_IORB_BPS", 10.0, 60.0),
            ],
            &[],
            &[],
            None,
            &[],
            &[],
            None,
            today,
        );
        assert!(
            cf_bps_fire
                .divergence_flags
                .iter()
                .any(|f| f.contains("Credit vs. funding"))
        );
    }

    #[test]
    fn test_regime_flag_labels_name_all_active_axes() {
        let cases = [
            (
                "contrarian_neglect",
                &["cheap", "muted attention", "intact"][..],
            ),
            ("value_trap", &["cheap", "forensic disconfirmation"][..]),
            (
                "crowded_value_trap",
                &["cheap", "elevated attention", "forensic disconfirmation"][..],
            ),
            (
                "rich_multiple_divergence",
                &["rich", "forensic disconfirmation"][..],
            ),
            (
                "crowded_rich_divergence",
                &["rich", "elevated attention", "forensic disconfirmation"][..],
            ),
            (
                "fundamental_deterioration",
                &["neutral/unconfirmed valuation", "forensic disconfirmation"][..],
            ),
            (
                "crowded_fundamental_deterioration",
                &[
                    "neutral/unconfirmed valuation",
                    "elevated attention",
                    "forensic disconfirmation",
                ][..],
            ),
        ];
        for (code, expected_terms) in cases {
            let desc = describe_flag(code);
            assert_eq!(desc.code, code, "unknown flag code {code}");
            let low = desc.label.to_ascii_lowercase();
            for term in expected_terms {
                assert!(
                    low.contains(term),
                    "Flag '{code}' label '{}' missing active axis '{term}'",
                    desc.label
                );
            }
        }
    }
}
