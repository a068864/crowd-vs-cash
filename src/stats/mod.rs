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
mod issuers;
mod macro_metrics;
mod markets;
mod math;
mod news_velocity;
mod positioning;
mod regime;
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
    AccrualBand, AnalystCrowding, BeneishZone, ConfidenceCap, ContrarianConvictionTier,
    ContrarianRegime, ContrarianRegimeAssessment, CrowdState, DataReadiness, DilutionBand,
    ExpectationsStance, FedDominantOutcome, ForensicTrigger, InsiderRegime, MetricUnit,
    PercentileBand, SignalTone, TriageBucket, ValuationState, classify_percentile_band,
    classify_signed_tone,
};
pub use diff::{
    DiffSeverity, MetricMove, MetricMoveKind, PrimaryEventChange, SnapshotDiff, SnapshotDiffReport,
    SnapshotDiffStatus, diff_snapshots,
};
pub use eps_revisions::{
    EpsRevisionStats, compute_eps_revision_stats, compute_eps_revision_stats_with_alignment,
    compute_eps_revision_stats_with_splits,
};
pub use expectations::{
    ExpectationsStats, ImpliedGrowthCell, compute_expectations,
    compute_expectations_with_cagr_outcome, implied_fcf_cagr,
};
pub use filing_diff::{
    ANNUAL_REPORT_SECTIONS, FILING_DIFF_EXTRACTOR_VERSION, FilingSectionContext, FilingText,
    KeywordSentenceContext, PROXY_SECTIONS, QUARTERLY_REPORT_SECTIONS, RedlineComputation,
    RedlineKind, RedlineToken, RiskFactorsBaselineMode, RiskFactorsBodyKind, SectionSpec,
    classify_diff_excerpt_noise, classify_keyword_sentence_context,
    classify_net_added_paragraph_risk_keywords,
    classify_net_added_paragraph_risk_keywords_in_section, classify_paragraph_risk_keywords,
    classify_paragraph_risk_keywords_in_section, classify_risk_factors_body,
    compute_filing_text_diffs, compute_filing_text_diffs_with_annual_baseline,
    detect_modal_hardening, format_diff_baseline, is_risk_factors_stub_paragraph,
    needs_annual_risk_factors_baseline, new_priority_8k_items, parse_redline_from_provenance,
    parse_redline_from_provenance_value, parse_redline_tokens_from_provenance,
    strip_date_rollforwards,
};
pub(crate) use flags::evaluate_empirical_flags_with_regime;
pub use flags::{
    ANALYST_CROWDED_BUY_PCT, ANALYST_CROWDED_SELL_HOLD_PCT, COT_MAX_AGE_DAYS, COT_SPLIT_MIN_DIV_PP,
    EmpiricalFlag, EmpiricalFlagInputs, FlagDescriptor, MacroRegimeSynthesis,
    classify_contrarian_regime, describe_flag, evaluate_empirical_flags,
    evaluate_macro_regime_synthesis, evaluate_macro_regime_synthesis_as_of,
    fred_series_max_age_days, is_wiki_spiking,
};
pub use forensics::{
    AcuteSecEventSummary, BalanceSheetDeltaProfile, BeneishComponents, BeneishProfile,
    DilutionProfile, FcfCagrOutcome, ForensicsInput, ForensicsStats, PeriodicFilingRef,
    PiotroskiComponents, PiotroskiProfile, RefinancingCliffProfile, RefinancingRateBasis,
    RoicProfile, SbcFcfProfile, SloanProfile, WorkingCapitalDivergenceProfile,
    canonicalize_xbrl_rows, compute_forensics, compute_refinancing_cliff, fcf_cagr_5y,
    fcf_cagr_5y_detailed, fcf_provenance, fiscal_period_label, sbc_adjusted_fcf_cagr_5y,
    sbc_adjusted_fcf_cagr_5y_detailed, sbc_adjusted_fcf_provenance, ttm_fcf_usd,
    ttm_sbc_adjusted_fcf_usd,
};
pub(crate) use forensics::{
    apply_material_debt_shock_to_acute_events, apply_material_debt_shock_to_forensics,
    derive_quarter_from_fy_anchors,
    summarize_acute_sec_events_90d,
};
pub use fundamentals::{
    AnalystRatingStats, EarningsStats, MarketQuoteStats, RecentFilingsStats, SecFundamentalsStats,
    UpcomingEarningsSummary, compute_analyst_rating_stats, compute_earnings_stats,
    compute_earnings_stats_with_alignment, compute_quote_stats, compute_sec_fundamentals_stats,
    find_prior_year_period,
};
pub use issuers::{
    IssuerClass, MetricNullReason, MetricValue, PeriodBasis, Provenance, is_retailer_leases,
};
pub use crate::db::repo::AcuteEventDetails;
pub use macro_metrics::{
    CONFLICTING_MACRO_TRANSMISSION_SIGNALS, CopperGoldMetric, CopperGoldStance,
    DERIVED_HY_IG_SPREAD_SPEC, DERIVED_NET_LIQUIDITY_SPEC, DERIVED_SOFR_IORB_SPEC,
    DERIVED_VIX_VIX3M_SPEC, MacroCatalystDate, MacroCotDiff, MacroDiagnostics, MacroDiffWindow,
    MacroHistoricalDiff, MacroSeriesDiff, MacroTransmissionChain, SahmLaborDecomposition,
    SahmLaborStatus, TransmissionLink, TransmissionStageState, YieldCurveState, build_upcoming_macro_catalysts, classify_fred_level_band,
    compute_copper_gold_metric, compute_hy_ig_spread_series, compute_macro_diagnostics,
    compute_macro_historical_diff, compute_net_liquidity_series, compute_sofr_iorb_spread_series,
    compute_vix_vix3m_ratio_series, compute_yield_curve_states, fomc_decision_date_for_month,
    fred_level_band_anchor_for_value, fred_level_band_anchors,
    has_conflicting_macro_transmission_signals, is_fomc_meeting_past, is_us_federal_holiday,
};
pub(crate) use macro_metrics::{
    MARKET_PRICING_UNAVAILABLE_SUMMARY, select_diagnostic_recession_market,
};
pub use markets::{
    CrossVenueMacroMarket, ImpliedFedMeetingPath, LinkedMarketStats, PredictionMarketsStats,
    compute_implied_fed_path, compute_implied_fed_path_as_of, compute_prediction_markets_stats,
    is_primary_signal_eligible, merge_cross_venue_macro_markets,
};
pub use math::{
    bisect_monotone, empirical_percentile, is_percentile_guard_feasible, log_mad_z,
    max_achievable_mid_rank_percentile, mean, median, min_achievable_mid_rank_percentile,
    rolling_dated_means, round1, round2, round4, standard_log_z, standard_z_score, std_dev_sample,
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
    CftcCotStats, DiscretionaryClusterBuy30d, FinraShortStats, InsiderBucket, InsiderEvalContext,
    InsiderStats, TenPctOwnerSummary, apply_insider_sync_meta,
    apply_insider_sync_meta_with_freshness, compute_cftc_cot_stats, compute_finra_short_stats,
    compute_insider_stats, compute_insider_stats_with_context, count_14d_clusters,
};
pub use regime::{
    BeneishCounterfactualOutcome, DebtObligationMateriality, FilingDiffGateInput,
    ForensicGateAssessment, NtFilingState, RegimeThresholds, assess_debt_obligation_materiality,
    beneish_hypergrowth_suppression, classify_crowd, classify_nt_filing_state, classify_regime,
    classify_valuation, classify_valuation_with_forensics, evaluate_beneish_counterfactual,
    evaluate_forensic_gate, has_cheap_valuation_anchor, is_cash_generative_compounder,
    is_icfr_or_enforcement_keyword, is_item_203_event_material_debt_shock,
    is_restatement_disclosure_keyword, is_severe_filing_distress_keyword,
    sloan_hypergrowth_suppression, wc_hypergrowth_suppression,
};
pub use retail_chatter::{RetailChatterStats, compute_retail_chatter_stats};
pub(crate) use valuation::ttm_xbrl_sum;
pub use valuation::{
    EvComponents, PER_SHARE_CLASS_DIVERGENCE_RATIO, PeSuppressionReason, PitValuationHistory,
    ShareClassAlignment, SuppressedMetric, ValuationStats, as_of_filed_xbrl,
    compute_pit_5y_valuation_percentiles, compute_valuation_stats,
    compute_valuation_stats_for_issuer, compute_valuation_stats_with_earnings,
    compute_valuation_stats_with_history, detect_share_class_alignment,
    detect_vendor_per_share_alignment, valuation_yield_percentile,
};

pub(crate) const WIKI_MIN_SAMPLE_DAYS: usize = 30;
pub(crate) const FINRA_MIN_SAMPLE_DAYS: usize = 20;
pub(crate) const CFTC_MIN_SAMPLE_WEEKS: usize = 26;
pub(crate) const ANALYST_MIN_COUNT: i64 = 5;
pub(crate) const PREDICTION_MIN_LIQUIDITY_USD: f64 = 10_000.0;
pub(crate) const PREDICTION_MAX_SPREAD_PP: f64 = 10.0;
pub(crate) const NEWS_VELOCITY_MIN_SAMPLE_DAYS: usize = 30;
pub(crate) const NEWS_MIN_BASELINE_WINDOWS: usize = 8;
pub(crate) const NEWS_SPIKE_FULL_BASELINE_WINDOWS: usize = 19;
pub(crate) const NEWS_SPIKE_SHORT_BASELINE_PCTL: f64 = 90.0;
/// Standalone `news_volume_spike` 90-day empirical percentile gate when full baseline depth
/// (`N >= 19` 72h windows) is present; short baselines (`N = 8..18`) use `NEWS_SPIKE_SHORT_BASELINE_PCTL`.
pub(crate) const NEWS_SPIKE_STANDALONE_PCTL: f64 = 95.0;
/// Softer 90-day empirical percentile gate used only by `detect_financial_co_movement`
/// when already paired with a concurrent Wikipedia pageview spike (`NEWS_SPIKE_STANDALONE_PCTL` = 95.0).
pub(crate) const NEWS_CORROBORATION_PCTL: f64 = 85.0;
/// Minimum share (%) of 3-day news clusters referencing hard corporate/regulatory/analyst
/// catalysts to classify a spike as catalyst-backed rather than narrative-only.
pub(crate) const NEWS_HARD_CATALYST_MIN_SHARE_PCT: f64 = 40.0;
pub(crate) const RETAIL_CHATTER_MIN_SAMPLE_DAYS: usize = 30;
pub(crate) const EPS_REVISION_MIN_SPAN_DAYS: usize = 23;
pub(crate) const VALUATION_MIN_HISTORY_POINTS: usize = 4;

/// Every `(guard_name, min_sample_guard, percentile_threshold, is_upper_tail)` invariant pair.
pub const PERCENTILE_GUARD_PAIRS: &[(&str, usize, f64, bool)] = &[
    ("wiki_attention_high", WIKI_MIN_SAMPLE_DAYS, 85.0, true),
    ("wiki_attention_low", WIKI_MIN_SAMPLE_DAYS, 20.0, false),
    ("finra_short_high", FINRA_MIN_SAMPLE_DAYS, 90.0, true),
    ("cftc_cot_high", CFTC_MIN_SAMPLE_WEEKS, 90.0, true),
    ("cftc_cot_low", CFTC_MIN_SAMPLE_WEEKS, 10.0, false),
    (
        "news_spike_short_baseline",
        NEWS_MIN_BASELINE_WINDOWS,
        NEWS_SPIKE_SHORT_BASELINE_PCTL,
        true,
    ),
    (
        "news_spike_full_baseline",
        NEWS_SPIKE_FULL_BASELINE_WINDOWS,
        NEWS_SPIKE_STANDALONE_PCTL,
        true,
    ),
    (
        "news_corroboration",
        NEWS_MIN_BASELINE_WINDOWS,
        NEWS_CORROBORATION_PCTL,
        true,
    ),
    (
        "retail_chatter_spike",
        RETAIL_CHATTER_MIN_SAMPLE_DAYS,
        90.0,
        true,
    ),
    (
        "valuation_series_top_quintile",
        VALUATION_MIN_HISTORY_POINTS,
        80.0,
        true,
    ),
    (
        "valuation_series_bottom_quintile",
        VALUATION_MIN_HISTORY_POINTS,
        20.0,
        false,
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Deterministic data-hygiene status for a metric section: ok (passes sample and validity guards), thin (insufficient sample depth; percentiles nulled), missing (no data or not applicable), or suspect (artifact detected such as unverified Wikipedia slug or IPO liquidity window)."
)]
pub enum MetricStatus {
    Ok,
    Thin,
    #[default]
    Missing,
    Suspect,
}

impl MetricStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Thin => "thin",
            Self::Missing => "missing",
            Self::Suspect => "suspect",
        }
    }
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
        debug_assert!(
            rows.iter().all(|r| r.len() == columns.len()),
            "CompactTable row width mismatch (expected {} columns)",
            columns.len()
        );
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

    pub fn strip_column(&mut self, column: &str) -> bool {
        let Some(idx) = self.columns.iter().position(|c| c == column) else {
            return false;
        };
        self.columns.remove(idx);
        for row in &mut self.rows {
            if idx < row.len() {
                row.remove(idx);
            }
        }
        true
    }

    pub fn iter_contracts(&self) -> impl Iterator<Item = ContractTableRow<'_>> {
        self.rows.iter().map(|row| ContractTableRow {
            venue: self.cell(row, "venue").and_then(Value::as_str).unwrap_or(""),
            external_id: self
                .cell(row, "external_id")
                .and_then(Value::as_str)
                .unwrap_or(""),
            title: self.cell(row, "title").and_then(Value::as_str).unwrap_or(""),
            relation: self
                .cell(row, "relation")
                .and_then(Value::as_str)
                .unwrap_or(""),
            link_basis: self
                .cell(row, "link_basis")
                .and_then(Value::as_str)
                .unwrap_or("narrative_only"),
            yes_prob_pct: self
                .cell(row, "yes_prob_pct")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite()),
            delta_7d_pp: self
                .cell(row, "delta_7d_pp")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite()),
            thin_or_context_only: self
                .cell(row, "thin_or_context_only")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            url: self.cell(row, "url").and_then(Value::as_str),
        })
    }

    pub fn iter_filings(&self) -> impl Iterator<Item = FilingTableRow<'_>> {
        self.rows.iter().map(|row| FilingTableRow {
            date: self.cell(row, "date").and_then(Value::as_str).unwrap_or(""),
            summary: self
                .cell(row, "summary")
                .and_then(Value::as_str)
                .unwrap_or(""),
            url: self.cell(row, "url").and_then(Value::as_str),
        })
    }

    pub fn iter_headlines(&self) -> impl Iterator<Item = HeadlineTableRow<'_>> {
        self.rows.iter().map(|row| HeadlineTableRow {
            date: self.cell(row, "date").and_then(Value::as_str),
            source: self.cell(row, "source").and_then(Value::as_str),
            text: self.cell(row, "text").and_then(Value::as_str).unwrap_or(""),
            url: self.cell(row, "url").and_then(Value::as_str),
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ContractTableRow<'a> {
    pub venue: &'a str,
    pub external_id: &'a str,
    pub title: &'a str,
    pub relation: &'a str,
    pub link_basis: &'a str,
    pub yes_prob_pct: Option<f64>,
    pub delta_7d_pp: Option<f64>,
    pub thin_or_context_only: bool,
    pub url: Option<&'a str>,
}

#[derive(Debug, Clone, Copy)]
pub struct FilingTableRow<'a> {
    pub date: &'a str,
    pub summary: &'a str,
    pub url: Option<&'a str>,
}

#[derive(Debug, Clone, Copy)]
pub struct HeadlineTableRow<'a> {
    pub date: Option<&'a str>,
    pub source: Option<&'a str>,
    pub text: &'a str,
    pub url: Option<&'a str>,
}
