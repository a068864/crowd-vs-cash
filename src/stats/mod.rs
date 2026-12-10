mod attention;
mod capital;
mod classifications;
mod diff;
mod eps_revisions;
mod expectations;
mod filing_diff;
mod flags;
mod forensics;
mod fundamentals;
pub mod issuers;
mod macro_metrics;
mod markets;
mod math;
mod news_velocity;
mod positioning;
mod retail_chatter;
mod valuation;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use attention::{
    WikiSpikeContext, WikiStats, apply_wiki_spike_filter, compute_wiki_stats,
    detect_financial_co_movement, verify_wiki_slug,
};
pub use capital::{
    BuybackEfficiency, CapitalInput, CapitalStats, NetShareholderYield, RefinancingStress,
    RefinancingTier, WaterfallStep, compute_capital,
};
pub use classifications::{
    AccrualBand, AnalystCrowding, BeneishZone, ContrarianConvictionTier, ContrarianRegime,
    ContrarianRegimeAssessment, DataReadiness, DilutionBand, ExpectationsStance,
    FedDominantOutcome, InsiderRegime, MetricUnit, PercentileBand, SignalTone, TriageBucket,
    ValueTrapFlag, classify_percentile_band, classify_signed_tone,
};
pub use diff::{
    DiffSeverity, DiffThresholds, MetricMove, MetricMoveKind, PrimaryEventChange, SnapshotDiff,
    SnapshotDiffReport, SnapshotDiffStatus, diff_snapshots, diff_snapshots_with_thresholds,
};
pub use eps_revisions::{EpsRevisionStats, compute_eps_revision_stats};
pub use expectations::{
    ExpectationsStats, ImpliedGrowthCell, TerminalValue, compute_expectations, forward_dcf,
    implied_fcf_cagr,
};
pub use filing_diff::{
    ANNUAL_REPORT_SECTIONS, FilingText, PROXY_SECTIONS, QUARTERLY_REPORT_SECTIONS, RISK_KEYWORDS,
    RedlineKind, RedlineToken, SectionDiff, SectionSpec, classify_diff_excerpt_noise,
    compute_filing_text_diffs, compute_redline_tokens, detect_modal_hardening, diff_section,
    extract_section, format_diff_baseline, is_cross_reference_boilerplate, is_numeric_table_row,
    is_toc_or_page_artifact, new_priority_8k_items, normalize_paragraph_for_diff,
    parse_redline_tokens_from_provenance, section_priority_weight, strip_date_rollforwards,
};
pub use flags::{
    ANALYST_CROWDED_BUY_PCT, ANALYST_CROWDED_SELL_HOLD_PCT, COT_MAX_AGE_DAYS, COT_SPLIT_MIN_DIV_PP,
    EmpiricalFlag, EmpiricalFlagInputs, FlagDescriptor, MacroRegimeSynthesis,
    classify_contrarian_regime, describe_flag, evaluate_empirical_flags,
    evaluate_macro_regime_synthesis, evaluate_macro_regime_synthesis_as_of,
    fred_series_max_age_days, is_piotroski_weak, is_wiki_spiking,
};
pub use forensics::{
    AcuteSecEventSummary, BalanceSheetDeltaProfile, BeneishComponents, BeneishProfile,
    DilutionProfile, ForensicsInput, ForensicsStats, PiotroskiComponents, PiotroskiProfile,
    RefinancingCliffProfile, RefinancingRateBasis, RoicProfile, SbcFcfProfile, SloanProfile,
    WorkingCapitalDivergenceProfile, compute_forensics, compute_refinancing_cliff, fcf_cagr_5y,
    fcf_provenance, ttm_fcf_usd,
};
pub use fundamentals::{
    AnalystRatingStats, EarningsStats, MarketQuoteStats, RecentFilingsStats, SecFundamentalsStats,
    UpcomingEarningsSummary, compute_analyst_rating_stats, compute_earnings_stats,
    compute_quote_stats, compute_sec_fundamentals_stats, find_prior_year_period,
};
pub use issuers::{
    IssuerClass, MetricNullReason, MetricValue, PeriodBasis, Provenance, is_retailer_leases,
};
pub use macro_metrics::{
    CopperGoldMetric, DERIVED_HY_IG_SPREAD_SPEC, DERIVED_NET_LIQUIDITY_SPEC,
    DERIVED_SOFR_IORB_SPEC, DERIVED_VIX_VIX3M_SPEC, MacroCatalystDate, MacroCotDiff,
    MacroDiagnostics, MacroDiffWindow, MacroHistoricalDiff, MacroSeriesDiff,
    MacroTransmissionChain, SahmLaborDecomposition, TransmissionLink, YieldCurveState,
    build_upcoming_macro_catalysts, classify_fred_level_band, compute_copper_gold_metric,
    compute_hy_ig_spread_series, compute_macro_diagnostics, compute_macro_historical_diff,
    compute_net_liquidity_series, compute_sofr_iorb_spread_series, compute_vix_vix3m_ratio_series,
    compute_yield_curve_states, fomc_decision_date_for_month, fred_level_band_anchors,
    is_fomc_meeting_past, is_us_federal_holiday,
};
pub use markets::{
    CrossVenueMacroMarket, ImpliedFedMeetingPath, LinkedMarketStats, PredictionMarketsStats,
    compute_implied_fed_path, compute_implied_fed_path_as_of, compute_prediction_markets_stats,
    effective_liquidity_usd, is_primary_signal_eligible, merge_cross_venue_macro_markets,
    passes_liquidity_gate,
};
pub use math::{
    bisect_monotone, empirical_percentile, log_mad_z, mean, median, rolling_dated_means, round1,
    round2, round4,
};
pub use news_velocity::{
    EventBreakdown3d, MacroNarrativeSurge, MacroNewsVelocityStats, NewsVelocityStats,
    classify_headline_event_type, compute_macro_news_velocity, compute_news_velocity_stats,
    poisson_upper_tail,
};
pub(crate) use news_velocity::{
    STORY_CLUSTER_CONTAINMENT_THRESHOLD, STORY_CLUSTER_JACCARD_THRESHOLD, STORY_CLUSTER_MIN_TOKENS,
    STORY_CLUSTER_WINDOW_SECS, extract_publisher_name,
};
pub use positioning::{
    CftcCotStats, DiscretionaryClusterBuy30d, FinraShortStats, InsiderBucket, InsiderRoleTier,
    InsiderStats, TenPctOwnerSummary, apply_insider_sync_meta, classify_insider_role,
    compute_cftc_cot_stats, compute_finra_short_stats, compute_insider_stats,
    compute_stake_change_pct, count_14d_clusters,
};
pub use retail_chatter::{RetailChatterStats, compute_retail_chatter_stats};
pub(crate) use valuation::ttm_xbrl_sum;
pub use valuation::{
    EvComponents, SuppressedMetric, ValuationStats, compute_valuation_stats,
    compute_valuation_stats_for_issuer,
};

pub const WIKI_MIN_SAMPLE_DAYS: usize = 30;
pub const FINRA_MIN_SAMPLE_DAYS: usize = 20;
pub const CFTC_MIN_SAMPLE_WEEKS: usize = 26;
pub const ANALYST_MIN_COUNT: i64 = 5;
pub const PREDICTION_MIN_LIQUIDITY_USD: f64 = 10_000.0;
pub const PREDICTION_MAX_SPREAD_PP: f64 = 10.0;
pub const NEWS_VELOCITY_MIN_SAMPLE_DAYS: usize = 30;
pub const RETAIL_CHATTER_MIN_SAMPLE_DAYS: usize = 30;
pub const EPS_REVISION_MIN_SPAN_DAYS: usize = 23;
pub const VALUATION_MIN_HISTORY_POINTS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Deterministic data-hygiene status for a metric section: ok (passes sample and validity guards), thin (insufficient sample depth; percentiles nulled), missing (no data or not applicable), or suspect (artifact detected such as unverified Wikipedia slug or IPO liquidity window)."
)]
pub enum MetricStatus {
    Ok,
    Thin,
    Missing,
    Suspect,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Token-efficient columnar table for homogeneous arrays; each row aligns positionally with `columns`."
)]
pub struct CompactTable {
    #[schemars(description = "Ordered column names for each row in `rows`.")]
    pub columns: Vec<String>,
    #[schemars(description = "Data rows aligned positionally with `columns`.")]
    pub rows: Vec<Vec<Value>>,
}

impl CompactTable {
    #[must_use]
    pub fn new(columns: &[&str], rows: Vec<Vec<Value>>) -> Self {
        Self {
            columns: columns.iter().map(|s| (*s).to_string()).collect(),
            rows,
        }
    }

    #[must_use]
    pub fn cell<'a>(&self, row: &'a [Value], column: &str) -> Option<&'a Value> {
        self.columns
            .iter()
            .position(|name| name == column)
            .and_then(|index| row.get(index))
    }
}
