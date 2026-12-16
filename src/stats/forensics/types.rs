use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::db::repo::{
    EquityDailyPriceRecord, SecAcuteEventKind, SecAcuteEventRecord, SecXbrlQuarterRecord,
};

use super::super::classifications::{AccrualBand, BeneishZone, DilutionBand};
use super::super::issuers::{IssuerClass, MetricNullReason, MetricValue, PeriodBasis};
use super::super::regime::NtFilingState;
use super::refinancing::RefinancingCliffProfile;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Summary of an intra-quarter SEC acute event within the 90-day lookback window."
)]
pub struct AcuteSecEventSummary {
    #[schemars(description = "Typed acute event classification.")]
    pub event_kind: SecAcuteEventKind,
    #[schemars(description = "SEC form type (e.g. 8-K, NT 10-Q, 144, SC 13D).")]
    pub form: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "SEC 8-K item code when applicable (e.g. 2.03, 2.04, 4.01, 4.02, 5.02)."
    )]
    pub item_code: Option<String>,
    #[schemars(description = "ISO filing date (YYYY-MM-DD) used for lookback window anchoring.")]
    pub filing_date: String,
    #[schemars(description = "SEC accession number.")]
    pub accession_no: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Direct clickable SEC EDGAR Archives index URL for this filing.")]
    pub edgar_url: Option<String>,
    #[schemars(
        description = "True for acute governance/accounting shocks (4.01, 4.02, 2.04, NT 10-K/Q)."
    )]
    pub is_distress_shock: bool,
    #[schemars(description = "Human-readable event description.")]
    pub label: String,
    #[serde(default, skip_serializing_if = "NtFilingState::is_none")]
    #[schemars(
        description = "Orthogonal SEC Rule 12b-25 filing lifecycle state for NT 10-Q / NT 10-K events."
    )]
    pub nt_filing_state: NtFilingState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "SEC Rule 12b-25 subsequent-filing cure note when applicable (e.g. NT 10-Q cured 2026-12-09)."
    )]
    pub cure_annotation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Item 2.03 direct financial obligation principal amount (USD).")]
    pub obligation_principal_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Item 2.03 distress/covenant-breach indicator.")]
    pub obligation_distress_indicator: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Form 144 seller name.")]
    pub seller_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Form 144 seller relationship to issuer.")]
    pub seller_relationship: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Form 144 planned shares to sell.")]
    pub planned_shares: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Form 144 planned aggregate sale value (USD).")]
    pub planned_value_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Form 144 Rule 10b5-1 plan flag.")]
    pub is_10b5_1: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Form 144 approximate sale date (YYYY-MM-DD).")]
    pub approx_sale_date: Option<String>,
}

/// Minimal periodic filing date reference used for SEC Rule 12b-25 `NT` cure checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PeriodicFilingRef {
    pub form: String,
    pub filing_date: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Forensic fundamental engine output for one issuer; each metric is a typed MetricValue."
)]
pub struct ForensicsStats {
    #[schemars(description = "Issuer class derived from SEC SIC codes.")]
    pub issuer_class: IssuerClass,
    #[schemars(description = "TTM SBC-adjusted free-cash-flow profile.")]
    pub sbc_fcf: MetricValue<SbcFcfProfile>,
    #[schemars(description = "Dilution profile: share CAGR and net share change.")]
    pub dilution: MetricValue<DilutionProfile>,
    #[schemars(description = "Sloan accrual ratio profile.")]
    pub sloan_accruals: MetricValue<SloanProfile>,
    #[schemars(description = "Piotroski F-Score profile.")]
    pub piotroski: MetricValue<PiotroskiProfile>,
    #[schemars(description = "Beneish M-Score profile.")]
    pub beneish: MetricValue<BeneishProfile>,
    #[schemars(description = "AR/inventory growth divergence versus revenue.")]
    pub working_capital_divergence: MetricValue<WorkingCapitalDivergenceProfile>,
    #[schemars(description = "ROIC series and incremental returns profile.")]
    pub roic: MetricValue<RoicProfile>,
    #[schemars(
        description = "Near-term debt rollover stress test and RefinancingCliff classification."
    )]
    pub refinancing_cliff: MetricValue<RefinancingCliffProfile>,
    #[serde(default = "default_unavailable_bs_delta")]
    #[schemars(
        description = "Structured XBRL gross debt and operating-lease balance delta versus prior fiscal year-end (or prior-year period)."
    )]
    pub balance_sheet_delta: MetricValue<BalanceSheetDeltaProfile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(
        description = "Active 90-day governance, accounting, and default shocks (8-K Items 4.01, 4.02, 2.04, NT 10-K/Q)."
    )]
    pub acute_sec_shocks_90d: Vec<AcuteSecEventSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(
        description = "All intra-quarter SEC acute events detected in the trailing 90-day window."
    )]
    pub acute_sec_events_90d: Vec<AcuteSecEventSummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "TTM cash flow quality: FCF = OCF - CapEx; SBC-adjusted FCF = OCF - CapEx - SBC."
)]
pub struct SbcFcfProfile {
    #[schemars(description = "TTM operating cash flow (USD).")]
    pub ocf_ttm_usd: f64,
    #[schemars(description = "TTM capital expenditure, positive magnitude (USD).")]
    pub capex_ttm_usd: f64,
    #[schemars(description = "TTM share-based compensation expense (USD).")]
    pub sbc_ttm_usd: f64,
    #[schemars(description = "TTM revenue (USD).")]
    pub revenue_ttm_usd: f64,
    #[schemars(description = "TTM free cash flow: OCF minus capex (USD).")]
    pub fcf_ttm_usd: f64,
    #[schemars(description = "TTM FCF minus SBC (USD).")]
    pub sbc_adjusted_fcf_ttm_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "SBC as a percent of OCF (0-100); null when OCF <= 0 (see confidence_flags)."
    )]
    pub sbc_pct_ocf: Option<f64>,
    #[schemars(description = "SBC as a percent of revenue (0-100).")]
    pub sbc_pct_revenue: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(
        description = "Basis notes; 'negative_ocf' marks sbc_pct_ocf null because OCF <= 0."
    )]
    pub confidence_flags: Vec<String>,
    #[serde(default = "default_ttm_basis")]
    #[schemars(
        description = "Period basis: 'ttm_4q' (summed trailing four quarters) or 'latest_fy' (annual fallback when the quarterly window is incomplete)."
    )]
    pub period_basis: PeriodBasis,
    #[serde(default)]
    #[schemars(description = "True when TTM FCF is strictly negative.")]
    pub fcf_negative: bool,
}

fn default_ttm_basis() -> PeriodBasis {
    PeriodBasis::Ttm4Q
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "True dilution: diluted share CAGR over 3y/5y (split-consistent), net share change vs. gross buyback spend."
)]
pub struct DilutionProfile {
    #[schemars(description = "3-year diluted-share CAGR (percent, 0-100), split-adjusted.")]
    pub diluted_share_cagr_3y_pct: Option<f64>,
    #[schemars(description = "5-year diluted-share CAGR (percent, 0-100), split-adjusted.")]
    pub diluted_share_cagr_5y_pct: Option<f64>,
    #[schemars(description = "Net share count change over 5 years (percent, 0-100).")]
    pub net_share_change_5y_pct: Option<f64>,
    #[schemars(description = "Total buyback dollars spent over 5 years (USD).")]
    pub gross_buybacks_5y_usd: Option<f64>,
    #[schemars(description = "Average dollars spent per share actually retired (USD).")]
    pub net_cost_per_share_retired_usd: Option<f64>,
    #[schemars(description = "Whether the share series required split adjustment.")]
    pub split_adjusted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Headline share CAGR (prefers 5y, falls back to 3y).")]
    pub headline_cagr_pct: Option<f64>,
    #[serde(default)]
    #[schemars(description = "Pre-classified dilution trajectory band.")]
    pub dilution_band: DilutionBand,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Horizon in years (5 or 3) backing headline_cagr_pct.")]
    pub headline_horizon_years: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Sloan accrual ratio = (Net Income - OCF) / Average Total Assets; high persistent values flag low earnings quality."
)]
pub struct SloanProfile {
    #[schemars(description = "Sloan accrual ratio (fraction).")]
    pub ratio: f64,
    #[schemars(description = "Latest annual net income (USD).")]
    pub net_income_usd: f64,
    #[schemars(description = "Latest annual operating cash flow (USD).")]
    pub ocf_usd: f64,
    #[schemars(description = "Average total assets across the two annual periods (USD).")]
    pub avg_total_assets_usd: f64,
    #[serde(default)]
    #[schemars(description = "Sloan accrual ratio expressed as a percentage (ratio * 100).")]
    pub ratio_pct: f64,
    #[serde(default)]
    #[schemars(description = "Pre-classified Sloan accrual band.")]
    pub band: AccrualBand,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Explicit fiscal period label (e.g. FY25) for the Sloan accrual calculation."
    )]
    pub period_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
#[schemars(
    description = "Piotroski F-Score boolean components (each None when its input is missing)."
)]
pub struct PiotroskiComponents {
    #[schemars(description = "ROA positive in the latest year.")]
    pub roa_positive: Option<bool>,
    #[schemars(description = "Operating cash flow positive in the latest year.")]
    pub cfo_positive: Option<bool>,
    #[schemars(description = "ROA improved versus the prior year.")]
    pub roa_improving: Option<bool>,
    #[schemars(description = "OCF exceeds net income (earnings quality).")]
    pub accruals_quality: Option<bool>,
    #[schemars(description = "Long-term debt leverage decreased.")]
    pub leverage_decreasing: Option<bool>,
    #[schemars(description = "Current ratio improved.")]
    pub liquidity_improving: Option<bool>,
    #[schemars(description = "Gross margin improved.")]
    pub margin_improving: Option<bool>,
    #[schemars(description = "Asset turnover improved.")]
    pub turnover_improving: Option<bool>,
    #[schemars(description = "Diluted share count did not increase.")]
    pub no_dilution: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Piotroski F-Score 0-9 with the full boolean breakdown preserved.")]
pub struct PiotroskiProfile {
    #[schemars(description = "Boolean component breakdown.")]
    pub components: PiotroskiComponents,
    #[schemars(description = "Piotroski F-Score, 0-9.")]
    pub score: i64,
    #[serde(default = "default_available_components")]
    #[schemars(
        description = "How many of the 9 components were actually computable; the score covers only these. piotroski_weak fires on incomplete profiles only when even the best case stays weak."
    )]
    pub available_components: i64,
    #[schemars(description = "Period end of the latest annual row.")]
    pub latest_period_end: String,
    #[schemars(description = "Period end of the prior-year annual row.")]
    pub prior_period_end: String,
    #[serde(default)]
    #[schemars(description = "Pre-classified weak Piotroski flag (best-case score <= 3).")]
    pub is_weak: bool,
}

fn default_available_components() -> i64 {
    // Profiles cached before this field existed are treated as complete so
    // piotroski_weak keeps its score-only behavior until the next resync.
    9
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
#[schemars(
    description = "Beneish M-Score 8-variable components; each None when its input is missing."
)]
pub struct BeneishComponents {
    #[schemars(description = "Days sales in receivables index.")]
    pub dsri: Option<f64>,
    #[schemars(description = "Gross margin index.")]
    pub gmi: Option<f64>,
    #[schemars(description = "Asset quality index.")]
    pub aqi: Option<f64>,
    #[schemars(description = "Sales growth index.")]
    pub sgi: Option<f64>,
    #[schemars(description = "Depreciation index.")]
    pub depi: Option<f64>,
    #[schemars(description = "SGA expense index.")]
    pub sgai: Option<f64>,
    #[schemars(description = "Leverage index.")]
    pub lvgi: Option<f64>,
    #[schemars(description = "Total accruals to total assets.")]
    pub tata: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Beneish M-Score with component breakdown; m_score is None until all 8 components are available. M > -1.49 historically flags manipulation window."
)]
pub struct BeneishProfile {
    #[schemars(description = "8-variable component breakdown.")]
    pub components: BeneishComponents,
    #[schemars(description = "Beneish M-Score; None until all 8 components are available.")]
    pub m_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Growth-neutral counterfactual Beneish M-Score when SGI >= 1.50: m_score - 0.892 * (sgi - 1.25)."
    )]
    pub m_score_ex_hypergrowth: Option<f64>,
    #[schemars(description = "Names of components that could not be computed.")]
    pub missing_components: Vec<String>,
    #[serde(default)]
    #[schemars(
        description = "True when an input period's newest filing is an amendment (10-K/A, 10-Q/A): the M-Score may reflect restated figures rather than as-originally-reported."
    )]
    pub restated_inputs: bool,
    #[serde(default)]
    #[schemars(description = "Pre-classified Beneish M-Score manipulation zone.")]
    pub zone: BeneishZone,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Typed null reason when m_score is absent.")]
    pub null_reason: Option<MetricNullReason>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Scale-invariant working-capital divergence: multiplicative AR/Inventory stretch ((1+g_item)/(1+g_base) - 1, %) and DSO/DIO day shifts."
)]
pub struct WorkingCapitalDivergenceProfile {
    #[serde(alias = "ar_growth_minus_revenue_pp")]
    #[schemars(
        description = "Scale-invariant AR stretch vs revenue: ((AR_t/Rev_t)/(AR_{t-1}/Rev_{t-1}) - 1) * 100 (%)."
    )]
    pub ar_stretch_pct: f64,
    #[serde(default, alias = "inventory_growth_minus_revenue_pp")]
    #[schemars(
        description = "Scale-invariant inventory stretch vs revenue: ((Inv_t/Rev_t)/(Inv_{t-1}/Rev_{t-1}) - 1) * 100 (%)."
    )]
    pub inventory_stretch_vs_revenue_pct: Option<f64>,
    #[serde(default, alias = "inventory_growth_minus_cogs_pp")]
    #[schemars(
        description = "Scale-invariant inventory stretch vs COGS: ((Inv_t/COGS_t)/(Inv_{t-1}/COGS_{t-1}) - 1) * 100 (%)."
    )]
    pub inventory_stretch_vs_cogs_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "YoY change in Days Sales Outstanding (days).")]
    pub delta_dso_days: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "YoY change in Days Inventory Outstanding (days).")]
    pub delta_dio_days: Option<f64>,
    #[serde(default)]
    #[schemars(
        description = "True when AR stretch >= 15.0% with delta DSO >= 5.0 days, or inventory stretch >= 15.0% with delta DIO >= 5.0 days."
    )]
    pub is_divergent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Explicit comparison period basis (e.g. FY25 YoY).")]
    pub period_basis: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Structured XBRL gross debt and ASC 842 operating lease balance changes vs. prior FY-end or YoY baseline."
)]
pub struct BalanceSheetDeltaProfile {
    #[schemars(
        description = "ISO period-end date (YYYY-MM-DD) of the latest balance sheet snapshot."
    )]
    pub current_period_end: String,
    #[schemars(
        description = "Short period label of the latest balance sheet snapshot (e.g. Q3'26, FY25)."
    )]
    pub current_period_label: String,
    #[schemars(
        description = "ISO period-end date (YYYY-MM-DD) of the comparison baseline snapshot."
    )]
    pub baseline_period_end: String,
    #[schemars(
        description = "Short period label of the comparison baseline snapshot (e.g. FY25)."
    )]
    pub baseline_period_label: String,
    #[schemars(description = "Human-readable comparison window label (e.g. Q3'26 vs FY25).")]
    pub comparison_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest total debt principal / carrying debt balance (USD).")]
    pub gross_debt_curr_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Baseline period total debt balance (USD).")]
    pub gross_debt_prev_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Signed change in gross debt vs. baseline (USD).")]
    pub gross_debt_delta_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Percentage change in gross debt vs. baseline (%).")]
    pub gross_debt_delta_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest ASC 842 operating lease liability balance (USD).")]
    pub operating_lease_curr_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Baseline period ASC 842 operating lease liability balance (USD).")]
    pub operating_lease_prev_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Signed change in operating lease liability vs. baseline (USD).")]
    pub operating_lease_delta_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Percentage change in operating lease liability vs. baseline (%).")]
    pub operating_lease_delta_pct: Option<f64>,
}

fn default_unavailable_bs_delta() -> MetricValue<BalanceSheetDeltaProfile> {
    MetricValue::unavailable(&["total_debt_usd", "operating_lease_liability_usd"])
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Capital efficiency: annual ROIC series (NOPAT proxy / invested capital), 5y median, and incremental ROIC over rolling 3y/5y windows."
)]
pub struct RoicProfile {
    #[schemars(description = "Annual (fiscal year, ROIC pct) series.")]
    pub annual: Vec<(String, f64)>,
    #[schemars(description = "Median annual ROIC over 5 years (pct).")]
    pub roic_5y_median_pct: Option<f64>,
    #[schemars(description = "Incremental ROIC over the trailing 3-year window (pct).")]
    pub roiic_3y_pct: Option<f64>,
    #[schemars(description = "Incremental ROIC over the trailing 5-year window (pct).")]
    pub roiic_5y_pct: Option<f64>,
    #[schemars(description = "Methodology note for the ROIC approximation.")]
    pub note: String,
    #[serde(default)]
    #[schemars(description = "True when 5-year median ROIC >= 15.0%.")]
    pub is_compounding_moat: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ForensicsInput<'a> {
    pub rows: &'a [SecXbrlQuarterRecord],
    pub issuer: IssuerClass,
    pub cik: Option<&'a str>,
    pub benchmark_5y_treasury_pct: Option<f64>,
    pub ig_oas_pct: Option<f64>,
    pub hy_oas_pct: Option<f64>,
    pub acute_events: &'a [SecAcuteEventRecord],
    pub as_of_date: Option<&'a str>,
    pub periodic_filings: &'a [PeriodicFilingRef],
    pub has_restatement_disclosure: bool,
    pub daily_prices: &'a [EquityDailyPriceRecord],
}
