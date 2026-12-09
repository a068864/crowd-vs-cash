//! Accounting forensics & value-trap defense (Phase 1).
//!
//! All arithmetic is deterministic and offline: inputs are persisted SEC XBRL facts
//! (`SecXbrlQuarterRecord`). Sector-sensitive metrics are typed as
//! `MetricValue<T>` and structurally return `NotApplicable` for
//! `IssuerClass::BankOrInsurer` / `Reit` where the accounting makes them meaningless.
//! Missing facts never coerce to `0.0`.
use std::collections::HashMap;

use chrono::NaiveDate;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::db::repo::SecXbrlQuarterRecord;

use super::issuers::{IssuerClass, MetricValue, PeriodBasis, Provenance};
use super::{median, round2, round4};

/// NOPAT proxy: operating income * (1 - 21% US statutory tax rate) for positive EBIT.
/// Cash taxes are not reliably tagged in `companyfacts`; documented simplification.
const STATUTORY_TAX_RATE: f64 = 0.21;
const NOPAT_PROXY_NOTE: &str =
    "nopat proxy = operating income * (1 - 21% statutory tax rate); cash taxes not tagged; ASC 842 operating leases excluded from IC to match GAAP EBIT";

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
    #[schemars(description = "Names of components that could not be computed.")]
    pub missing_components: Vec<String>,
    #[serde(default)]
    #[schemars(
        description = "True when an input period's newest filing is an amendment (10-K/A, 10-Q/A): the M-Score may reflect restated figures rather than as-originally-reported."
    )]
    pub restated_inputs: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Working-capital divergence: YoY growth spread of AR vs revenue and inventory vs revenue/COGS (pp)."
)]
pub struct WorkingCapitalDivergenceProfile {
    #[schemars(description = "YoY AR growth minus revenue growth (pp).")]
    pub ar_growth_minus_revenue_pp: f64,
    #[schemars(description = "YoY inventory growth minus revenue growth (pp).")]
    pub inventory_growth_minus_revenue_pp: Option<f64>,
    #[schemars(description = "YoY inventory growth minus COGS growth (pp).")]
    pub inventory_growth_minus_cogs_pp: Option<f64>,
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
}

#[derive(Debug, Clone, Copy)]
pub struct ForensicsInput<'a> {
    pub rows: &'a [SecXbrlQuarterRecord],
    pub issuer: IssuerClass,
    pub cik: Option<&'a str>,
}

#[derive(Debug, Clone, Deserialize)]
struct FactMetaLite {
    accession_no: String,
    form: String,
    filed: String,
    concept: String,
}

/// Primary XBRL tags per bucket field, used in `Unavailable.missing_inputs`.
const FIELD_TAGS: &[(&str, &str)] = &[
    ("revenue", "us-gaap:Revenues"),
    ("ocf", "us-gaap:NetCashProvidedByUsedInOperatingActivities"),
    (
        "capex",
        "us-gaap:PaymentsToAcquirePropertyPlantAndEquipment",
    ),
    ("sbc", "us-gaap:ShareBasedCompensation"),
    ("net_income", "us-gaap:NetIncomeLoss"),
    ("da", "us-gaap:DepreciationDepletionAndAmortization"),
    ("operating_income", "us-gaap:OperatingIncomeLoss"),
    (
        "diluted_shares",
        "us-gaap:WeightedAverageNumberOfDilutedSharesOutstanding",
    ),
    ("total_assets", "us-gaap:Assets"),
    ("current_assets", "us-gaap:AssetsCurrent"),
    ("current_liabilities", "us-gaap:LiabilitiesCurrent"),
    (
        "accounts_receivable",
        "us-gaap:AccountsReceivableNetCurrent",
    ),
    ("inventory", "us-gaap:InventoryNet"),
    ("ppe_net", "us-gaap:PropertyPlantAndEquipmentNet"),
    ("goodwill_intangibles", "us-gaap:Goodwill"),
    (
        "operating_lease_liability",
        "us-gaap:OperatingLeaseLiability",
    ),
    ("total_liabilities", "us-gaap:Liabilities"),
    ("total_debt", "us-gaap:LongTermDebtNoncurrent"),
    (
        "cash_st_inv",
        "us-gaap:CashCashEquivalentsAndShortTermInvestments",
    ),
    ("cogs", "us-gaap:CostOfGoodsAndServicesSold"),
    ("sga", "us-gaap:SellingGeneralAndAdministrationExpense"),
    ("buybacks", "us-gaap:PaymentsForRepurchaseOfCommonStock"),
    ("equity", "us-gaap:StockholdersEquity"),
    ("interest_expense", "us-gaap:InterestExpense"),
    ("dividends_paid", "us-gaap:PaymentsOfDividendsCommonStock"),
    ("acquisitions", "us-gaap:PaymentsToAcquireBusinessesGross"),
    ("debt_repayment", "us-gaap:RepaymentsOfLongTermDebt"),
    (
        "debt_issuance",
        "us-gaap:ProceedsFromIssuanceOfLongTermDebt",
    ),
    (
        "cash_change",
        "us-gaap:NetIncreaseDecreaseInCashCashEquivalentsAndRestrictedCash",
    ),
];

fn missing_tags(fields: &[&str]) -> Vec<String> {
    fields
        .iter()
        .filter_map(|f| {
            FIELD_TAGS
                .iter()
                .find(|(k, _)| k == f)
                .map(|(_, t)| (*t).to_string())
        })
        .collect()
}

/// `Unavailable` with the canonical XBRL tags for each missing bucket field.
pub(crate) fn unavailable_fields<T>(fields: &[&str]) -> MetricValue<T> {
    MetricValue::Unavailable {
        missing_inputs: missing_tags(fields),
    }
}

/// TTM free cash flow (OCF minus |capex|) from the best available window:
/// summed TTM quarterly rows (when complete and not shadowed by a newer FY), else the latest FY row.
pub fn ttm_fcf_usd(rows: &[SecXbrlQuarterRecord]) -> Option<f64> {
    let fq = quarterly_rows(rows);
    let q_fcf = if fq.len() == 4 {
        let ocf = fq
            .iter()
            .map(|r| r.ocf_usd.filter(|v| v.is_finite()))
            .sum::<Option<f64>>();
        let capex = fq
            .iter()
            .map(|r| r.capex_usd.filter(|v| v.is_finite()).map(f64::abs))
            .sum::<Option<f64>>();
        ocf.zip(capex)
            .map(|(o, c)| o - c)
            .filter(|v| v.is_finite())
    } else {
        None
    };
    if let Some(fcf) = q_fcf {
        return Some(fcf);
    }
    let mut fy_rows: Vec<&SecXbrlQuarterRecord> =
        rows.iter().filter(|r| r.fiscal_period == "FY").collect();
    fy_rows.sort_by(|a, b| a.period_end.cmp(&b.period_end));
    let f = fy(&fy_rows, 0)?;
    let fcf = f.ocf_usd.filter(|v| v.is_finite())? - f.capex_usd.filter(|v| v.is_finite())?.abs();
    fcf.is_finite().then_some(fcf)
}

/// Realized free-cash-flow CAGR (fraction) from annual rows spanning 3..=5 trailing
/// fiscal years (up to 6 annual rows), rounded to 4 decimals; `None` when either endpoint
/// is missing or not strictly positive (CAGR is undefined for negative bases).
pub fn fcf_cagr_5y(rows: &[SecXbrlQuarterRecord]) -> Option<f64> {
    let mut fy_rows: Vec<&SecXbrlQuarterRecord> =
        rows.iter().filter(|r| r.fiscal_period == "FY").collect();
    fy_rows.sort_by(|a, b| a.period_end.cmp(&b.period_end));
    if fy_rows.len() > 6 {
        fy_rows.drain(..fy_rows.len() - 6);
    }
    let fcf = |r: &SecXbrlQuarterRecord| {
        let v =
            r.ocf_usd.filter(|v| v.is_finite())? - r.capex_usd.filter(|v| v.is_finite())?.abs();
        v.is_finite().then_some(v).filter(|v| *v > 0.0)
    };
    let latest = fcf(fy_rows.last()?)?;
    let earliest = fcf(fy_rows.first()?)?;
    let years = (NaiveDate::parse_from_str(&fy_rows.last()?.period_end, "%Y-%m-%d").ok()?
        - NaiveDate::parse_from_str(&fy_rows.first()?.period_end, "%Y-%m-%d").ok()?)
    .num_days() as f64
        / 365.25;
    if years < 3.0 {
        return None;
    }
    Some(round4((latest / earliest).powf(1.0 / years) - 1.0))
}

/// Audit-trail provenance for the FCF base: OCF + capex provenance of the latest row.
pub fn fcf_provenance(rows: &[SecXbrlQuarterRecord], cik: Option<&str>) -> Option<Provenance> {
    let fq = quarterly_rows(rows);
    let rec = match fq.last() {
        Some(l) => *l,
        None => {
            let mut fy_rows: Vec<&SecXbrlQuarterRecord> =
                rows.iter().filter(|r| r.fiscal_period == "FY").collect();
            fy_rows.sort_by(|a, b| a.period_end.cmp(&b.period_end));
            fy(&fy_rows, 0)?
        }
    };
    provenance(rec, &["ocf", "capex"], cik)
}

pub fn compute_forensics(input: ForensicsInput) -> ForensicsStats {
    let mut fy = input
        .rows
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .collect::<Vec<_>>();
    fy.sort_by(|a, b| a.period_end.cmp(&b.period_end));
    let fq = quarterly_rows(input.rows);

    ForensicsStats {
        issuer_class: input.issuer,
        sbc_fcf: compute_sbc_fcf(&fy, &fq, input.issuer, input.cik),
        dilution: compute_dilution(&fy, input.cik),
        sloan_accruals: compute_sloan(&fy, input.issuer, input.cik),
        piotroski: compute_piotroski(&fy, input.issuer, input.cik),
        beneish: compute_beneish(&fy, input.issuer, input.cik),
        working_capital_divergence: compute_wc_divergence(&fy, input.issuer, input.cik),
        roic: compute_roic(&fy, input.issuer, input.cik),
    }
}

/// Quarterly rows sorted ascending, filtered to the most recent complete 4-quarter
/// trailing window: adjacent quarter-ends must be 60..=125 days apart, total span
/// 240..=305 days, and not shadowed by a strictly newer annual FY row.
pub(crate) fn quarterly_rows(rows: &[SecXbrlQuarterRecord]) -> Vec<&SecXbrlQuarterRecord> {
    let mut fq: Vec<&SecXbrlQuarterRecord> =
        rows.iter().filter(|r| r.fiscal_period != "FY").collect();
    fq.sort_by(|a, b| a.period_end.cmp(&b.period_end));
    let latest_fy_end = rows
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .map(|r| r.period_end.as_str())
        .max();
    let n = fq.len();
    if n < 4 {
        return Vec::new();
    }
    let tail = &fq[n - 4..];
    if latest_fy_end.is_some_and(|fy_end| fy_end > tail[3].period_end.as_str()) {
        return Vec::new();
    }
    let dates: Option<Vec<NaiveDate>> = tail
        .iter()
        .map(|r| NaiveDate::parse_from_str(&r.period_end, "%Y-%m-%d").ok())
        .collect();
    let Some(dates) = dates else {
        return Vec::new();
    };
    let pairwise_ok = dates
        .windows(2)
        .all(|w| (60..=125).contains(&(w[1] - w[0]).num_days()));
    let span_ok = (240..=305).contains(&(dates[3] - dates[0]).num_days());
    if !(pairwise_ok && span_ok) {
        return Vec::new();
    }
    tail.to_vec()
}

pub(crate) fn consecutive_fy_pair<'a>(
    fy_rows: &[&'a SecXbrlQuarterRecord],
) -> Option<(&'a SecXbrlQuarterRecord, &'a SecXbrlQuarterRecord)> {
    let t = fy(fy_rows, 0)?;
    let p = fy(fy_rows, 1)?;
    let dt = NaiveDate::parse_from_str(&t.period_end, "%Y-%m-%d").ok()?;
    let dp = NaiveDate::parse_from_str(&p.period_end, "%Y-%m-%d").ok()?;
    (330..=400).contains(&(dt - dp).num_days()).then_some((t, p))
}

pub(crate) fn fy<'a>(
    fy_rows: &[&'a SecXbrlQuarterRecord],
    back: usize,
) -> Option<&'a SecXbrlQuarterRecord> {
    let n = fy_rows.len();
    if n > back {
        Some(fy_rows[n - 1 - back])
    } else {
        None
    }
}

pub(crate) fn opt(v: Option<f64>) -> bool {
    v.is_some_and(|x| x.is_finite())
}

fn edgar_url(cik: Option<&str>, accn: &str) -> String {
    match cik {
        Some(cik) if !cik.is_empty() && !accn.is_empty() => format!(
            "https://www.sec.gov/Archives/edgar/data/{}/{}/",
            cik.trim_start_matches('0'),
            accn.replace('-', "")
        ),
        _ => String::new(),
    }
}

/// Builds a `Provenance` for a set of bucket-field provenance keys of one record.
pub(crate) fn provenance(
    rec: &SecXbrlQuarterRecord,
    fields: &[&str],
    cik: Option<&str>,
) -> Option<Provenance> {
    let map: HashMap<String, FactMetaLite> =
        serde_json::from_str(rec.fact_provenance_json.as_deref()?).ok()?;
    let built: Vec<Option<Provenance>> = fields
        .iter()
        .filter_map(|f| map.get(*f))
        .map(|m| {
            Some(Provenance {
                accession_no: m.accession_no.clone(),
                form: m.form.clone(),
                filed_date: m.filed.clone(),
                period_end: rec.period_end.clone(),
                xbrl_tags: vec![m.concept.clone()],
                edgar_url: edgar_url(cik, &m.accession_no),
            })
        })
        .collect();
    let parts: Vec<Option<&Provenance>> = built.iter().map(|o| o.as_ref()).collect();
    Provenance::merge(&parts)
}

fn sum_window(series: &[&[Option<f64>]], picks: &[usize]) -> Option<Vec<f64>> {
    series
        .iter()
        .map(|s| {
            if picks.iter().any(|&i| i >= s.len()) {
                None
            } else {
                picks
                    .iter()
                    .map(|&i| s[i].filter(|v| v.is_finite()))
                    .sum::<Option<f64>>()
                    .filter(|v| v.is_finite())
            }
        })
        .collect()
}

fn compute_sbc_fcf(
    fy_rows: &[&SecXbrlQuarterRecord],
    fq: &[&SecXbrlQuarterRecord],
    issuer: IssuerClass,
    cik: Option<&str>,
) -> MetricValue<SbcFcfProfile> {
    if matches!(issuer, IssuerClass::BankOrInsurer | IssuerClass::Reit) {
        return MetricValue::not_applicable(issuer, "FCF");
    }
    let ocf_series: Vec<Option<f64>> = fq.iter().map(|r| r.ocf_usd).collect();
    let capex_series: Vec<Option<f64>> = fq.iter().map(|r| r.capex_usd).collect();
    let sbc_series: Vec<Option<f64>> = fq.iter().map(|r| r.sbc_usd).collect();
    let rev_series: Vec<Option<f64>> = fq.iter().map(|r| r.revenue_usd).collect();
    let picks: Vec<usize> = (0..4).collect();
    let Some(vals) = sum_window(
        &[&ocf_series, &capex_series, &sbc_series, &rev_series],
        &picks,
    ) else {
        // Fall back to the latest FY figures when the quarterly window is incomplete.
        let Some(latest) = fy(fy_rows, 0) else {
            return unavailable_fields(&["ocf", "capex", "sbc", "revenue"]);
        };
        if !(opt(latest.ocf_usd)
            && opt(latest.capex_usd)
            && opt(latest.revenue_usd)
            && opt(latest.sbc_usd))
        {
            return unavailable_fields(&["ocf", "capex", "sbc", "revenue"]);
        }
        return finish_sbc_fcf(
            latest.ocf_usd.unwrap(),
            latest.capex_usd.unwrap(),
            latest.sbc_usd.unwrap(),
            latest.revenue_usd.unwrap(),
            PeriodBasis::LatestFy,
            provenance(latest, &["ocf", "capex", "sbc", "revenue"], cik),
        );
    };
    let (ocf, capex, sbc, rev) = (vals[0], vals[1], vals[2], vals[3]);
    let last = fq.last().copied();
    let prov = last.and_then(|r| provenance(r, &["ocf", "capex", "sbc", "revenue"], cik));
    finish_sbc_fcf(ocf, capex, sbc, rev, PeriodBasis::Ttm4Q, prov)
}

fn finish_sbc_fcf(
    ocf: f64,
    capex: f64,
    sbc: f64,
    revenue: f64,
    basis: PeriodBasis,
    provenance: Option<Provenance>,
) -> MetricValue<SbcFcfProfile> {
    if !(ocf.is_finite()
        && ocf.abs() > f64::EPSILON
        && capex.is_finite()
        && sbc.is_finite()
        && revenue.is_finite()
        && revenue > 0.0)
    {
        return unavailable_fields(&["ocf", "capex", "sbc", "revenue"]);
    }
    let capex = capex.abs();
    let fcf = ocf - capex;
    // OCF <= 0 makes an SBC/OCF ratio meaningless (sign inversion, near-zero
    // explosion); report null with an explicit basis note instead.
    let sbc_pct_ocf = (ocf > 0.0).then(|| round2(sbc / ocf * 100.0));
    let sbc_pct_revenue = sbc / revenue * 100.0;
    let confidence_flags = if ocf <= 0.0 {
        vec!["negative_ocf".to_string()]
    } else {
        Vec::new()
    };
    MetricValue::Computed {
        value: SbcFcfProfile {
            ocf_ttm_usd: round2(ocf),
            capex_ttm_usd: round2(capex),
            sbc_ttm_usd: round2(sbc),
            revenue_ttm_usd: round2(revenue),
            fcf_ttm_usd: round2(fcf),
            sbc_adjusted_fcf_ttm_usd: round2(fcf - sbc),
            sbc_pct_ocf,
            sbc_pct_revenue: round2(sbc_pct_revenue),
            confidence_flags,
            period_basis: basis,
        },
        provenance,
    }
}

fn compute_dilution(
    fy_rows: &[&SecXbrlQuarterRecord],
    cik: Option<&str>,
) -> MetricValue<DilutionProfile> {
    // Take the trailing contiguous suffix of annual rows with finite positive diluted shares
    // so one missing oldest FY does not discard a valid recent 3y/5y profile.
    let mut suffix_start = fy_rows.len();
    for (idx, r) in fy_rows.iter().enumerate().rev() {
        if r.diluted_shares.is_some_and(|v| v.is_finite() && v > 0.0) {
            suffix_start = idx;
        } else {
            break;
        }
    }
    let valid_fy = &fy_rows[suffix_start..];
    let counts: Vec<f64> = valid_fy
        .iter()
        .filter_map(|r| r.diluted_shares.filter(|v| v.is_finite() && *v > 0.0))
        .collect();
    if counts.len() < 3 {
        return unavailable_fields(&["diluted_shares"]);
    }
    // Split handling: a >=2x jump between consecutive annual counts means an unadjusted
    // split boundary; restrict CAGR windows to the consistent post-jump tail.
    let mut split_adjusted = false;
    let mut base = 0usize;
    for i in 1..counts.len() {
        if counts[i] >= counts[i - 1] * 2.0 || counts[i] <= counts[i - 1] / 2.0 {
            base = i;
            split_adjusted = true;
        }
    }
    let tail = &counts[base..];
    let latest = *tail.last().unwrap();
    let cagr = |back: usize| -> Option<f64> {
        if back + 1 > tail.len() || latest <= 0.0 {
            return None;
        }
        let prior = tail[tail.len() - 1 - back];
        if prior <= 0.0 {
            return None;
        }
        Some(((latest / prior).powf(1.0 / back as f64) - 1.0) * 100.0)
    };
    // 5-year net share change and buybacks require 6 split-free annual points
    // (year 0 through year 5) so the 5 annual buyback flows match the 5-year share delta.
    let (net_change, gross_buybacks, cost_per_share) = if tail.len() >= 6 {
        let prior = tail[tail.len() - 6];
        let net = (prior > 0.0).then_some((latest - prior) / prior * 100.0);
        let gross: Option<f64> = valid_fy[valid_fy.len() - 5..]
            .iter()
            .map(|r| r.buybacks_usd.filter(|v| v.is_finite()).map(f64::abs))
            .sum::<Option<f64>>()
            .filter(|v| v.is_finite());
        let cost = match (gross, net) {
            (Some(g), Some(n)) if n < -0.5 && g > 0.0 => {
                let retired = prior - latest;
                Some(round2(g / retired)).filter(|c| c.is_finite() && *c > 0.0)
            }
            _ => None,
        };
        (net.map(round2), gross.map(round2), cost)
    } else {
        (None, None, None)
    };
    MetricValue::Computed {
        value: DilutionProfile {
            diluted_share_cagr_3y_pct: cagr(3).map(round2),
            diluted_share_cagr_5y_pct: cagr(5).map(round2),
            net_share_change_5y_pct: net_change,
            gross_buybacks_5y_usd: gross_buybacks,
            net_cost_per_share_retired_usd: cost_per_share,
            split_adjusted,
        },
        provenance: fy_rows
            .last()
            .and_then(|r| provenance(r, &["diluted_shares", "buybacks"], cik)),
    }
}

fn compute_sloan(
    fy_rows: &[&SecXbrlQuarterRecord],
    issuer: IssuerClass,
    cik: Option<&str>,
) -> MetricValue<SloanProfile> {
    if issuer != IssuerClass::GeneralCorporate {
        return MetricValue::not_applicable(issuer, "Sloan accruals");
    }
    let Some(latest) = fy(fy_rows, 0) else {
        return unavailable_fields(&["net_income", "ocf", "total_assets"]);
    };
    let Some(prev) = fy(fy_rows, 1) else {
        return unavailable_fields(&["total_assets"]);
    };
    let (ni, ocf, ta, ta_prev) = (
        latest.net_income_usd,
        latest.ocf_usd,
        latest.total_assets_usd,
        prev.total_assets_usd,
    );
    let missing: Vec<&str> = [
        ni.is_none_or(|v| !v.is_finite()).then_some("net_income"),
        ocf.is_none_or(|v| !v.is_finite()).then_some("ocf"),
        ta.is_none_or(|v| !v.is_finite()).then_some("total_assets"),
        ta_prev
            .is_none_or(|v| !v.is_finite())
            .then_some("total_assets"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !missing.is_empty() {
        return unavailable_fields(&missing);
    }
    let ta_val = ta.unwrap();
    let ta_prev_val = ta_prev.unwrap();
    if ta_val <= 1.0 || ta_prev_val <= 1.0 {
        return unavailable_fields(&["total_assets"]);
    }
    let avg_ta = (ta_val + ta_prev_val) / 2.0;
    MetricValue::Computed {
        value: SloanProfile {
            ratio: round4((ni.unwrap() - ocf.unwrap()) / avg_ta),
            net_income_usd: round2(ni.unwrap()),
            ocf_usd: round2(ocf.unwrap()),
            avg_total_assets_usd: round2(avg_ta),
        },
        provenance: provenance(latest, &["net_income", "ocf", "total_assets"], cik),
    }
}

/// Piotroski F_ΔLEVER basis: prefers financial debt (`total_debt_usd / TA`) over
/// total liabilities (`total_liabilities_usd / TA`) so operating-liability growth
/// (AP, deferred revenue) does not masquerade as rising financial leverage.
fn piotroski_leverage_pair(t: &SecXbrlQuarterRecord, p: &SecXbrlQuarterRecord) -> Option<(f64, f64)> {
    let ta = t.total_assets_usd.filter(|v| v.is_finite() && *v > 1.0)?;
    let pa = p.total_assets_usd.filter(|v| v.is_finite() && *v > 1.0)?;
    match (
        t.total_debt_usd.filter(|v| v.is_finite() && *v >= 0.0),
        p.total_debt_usd.filter(|v| v.is_finite() && *v >= 0.0),
    ) {
        (Some(td), Some(pd)) => Some((td / ta, pd / pa)),
        _ => match (
            t.total_liabilities_usd.filter(|v| v.is_finite() && *v >= 0.0),
            p.total_liabilities_usd.filter(|v| v.is_finite() && *v >= 0.0),
        ) {
            (Some(tl), Some(pl)) => Some((tl / ta, pl / pa)),
            _ => None,
        },
    }
}

/// Beneish LVGI basis: `(CL + LTD) / TA` approximated by `TL / TA` when liabilities are
/// reported on one basis for both years, else `Debt / TA` for both.
fn beneish_leverage_pair(t: &SecXbrlQuarterRecord, p: &SecXbrlQuarterRecord) -> Option<(f64, f64)> {
    let ta = t.total_assets_usd.filter(|v| v.is_finite() && *v > 1.0)?;
    let pa = p.total_assets_usd.filter(|v| v.is_finite() && *v > 1.0)?;
    match (
        t.total_liabilities_usd.filter(|v| v.is_finite() && *v >= 0.0),
        p.total_liabilities_usd.filter(|v| v.is_finite() && *v >= 0.0),
    ) {
        (Some(tl), Some(pl)) => Some((tl / ta, pl / pa)),
        _ => match (
            t.total_debt_usd.filter(|v| v.is_finite() && *v >= 0.0),
            p.total_debt_usd.filter(|v| v.is_finite() && *v >= 0.0),
        ) {
            (Some(td), Some(pd)) => Some((td / ta, pd / pa)),
            _ => None,
        },
    }
}

fn compute_piotroski(
    fy_rows: &[&SecXbrlQuarterRecord],
    issuer: IssuerClass,
    cik: Option<&str>,
) -> MetricValue<PiotroskiProfile> {
    if issuer != IssuerClass::GeneralCorporate {
        return MetricValue::not_applicable(issuer, "Piotroski F-Score");
    }
    let Some((t, p)) = consecutive_fy_pair(fy_rows) else {
        return unavailable_fields(&["net_income", "ocf", "total_assets"]);
    };
    let roa = |r: &SecXbrlQuarterRecord| match (r.net_income_usd, r.total_assets_usd) {
        (Some(ni), Some(ta)) if ni.is_finite() && ta.is_finite() && ta > 1.0 => Some(ni / ta),
        _ => None,
    };
    let current_ratio =
        |r: &SecXbrlQuarterRecord| match (r.current_assets_usd, r.current_liabilities_usd) {
            (Some(ca), Some(cl)) if ca.is_finite() && cl.is_finite() && cl > 1.0 => Some(ca / cl),
            _ => None,
        };
    let gross_margin = |r: &SecXbrlQuarterRecord| match (r.revenue_usd, r.cogs_usd) {
        (Some(rev), Some(cogs)) if rev.is_finite() && cogs.is_finite() && rev > 1.0 => {
            Some((rev - cogs) / rev)
        }
        _ => None,
    };
    let turnover = |r: &SecXbrlQuarterRecord| match (r.revenue_usd, r.total_assets_usd) {
        (Some(rev), Some(ta)) if rev.is_finite() && ta.is_finite() && ta > 1.0 => Some(rev / ta),
        _ => None,
    };
    let cmp_up = |a: Option<f64>, b: Option<f64>| {
        a.zip(b)
            .filter(|(a, b)| a.is_finite() && b.is_finite())
            .map(|(a, b)| a > b)
    };
    let no_dilution = match (t.diluted_shares, p.diluted_shares) {
        (Some(a), Some(b)) if a.is_finite() && b.is_finite() && a > 0.0 && b > 0.0 => {
            let ratio = a / b;
            // Unadjusted >=2x split jump makes YoY share comparison invalid.
            if !(0.5..=2.0).contains(&ratio) {
                None
            } else {
                Some(a <= b * 1.005)
            }
        }
        _ => None,
    };
    let components = PiotroskiComponents {
        roa_positive: t.net_income_usd.filter(|v| v.is_finite()).map(|v| v > 0.0),
        cfo_positive: t.ocf_usd.filter(|v| v.is_finite()).map(|v| v > 0.0),
        roa_improving: cmp_up(roa(t), roa(p)),
        accruals_quality: match (t.ocf_usd, t.net_income_usd) {
            (Some(o), Some(n)) if o.is_finite() && n.is_finite() => Some(o > n),
            _ => None,
        },
        leverage_decreasing: piotroski_leverage_pair(t, p)
            .map(|(lt, lp)| lt < lp || (lt == 0.0 && lp == 0.0)),
        liquidity_improving: cmp_up(current_ratio(t), current_ratio(p)),
        margin_improving: cmp_up(gross_margin(t), gross_margin(p)),
        turnover_improving: cmp_up(turnover(t), turnover(p)),
        no_dilution,
    };
    let available = [
        components.roa_positive,
        components.cfo_positive,
        components.roa_improving,
        components.accruals_quality,
        components.leverage_decreasing,
        components.liquidity_improving,
        components.margin_improving,
        components.turnover_improving,
        components.no_dilution,
    ]
    .into_iter()
    .filter(|v| v.is_some())
    .count();
    if available < 6 {
        // Report the inputs that are actually missing, not a fixed list.
        let fin = |v: Option<f64>| v.is_some_and(|v| v.is_finite());
        let pos = |v: Option<f64>| v.is_some_and(|v| v.is_finite() && v > 1.0);
        let mut missing: Vec<&str> = Vec::new();
        if !(fin(t.net_income_usd) && fin(p.net_income_usd)) {
            missing.push("net_income");
        }
        if !(fin(t.ocf_usd) && fin(p.ocf_usd)) {
            missing.push("ocf");
        }
        if !(pos(t.total_assets_usd) && pos(p.total_assets_usd)) {
            missing.push("total_assets");
        }
        if !(fin(t.revenue_usd) && fin(p.revenue_usd)) {
            missing.push("revenue");
        }
        if !(fin(t.cogs_usd) && fin(p.cogs_usd)) {
            missing.push("cogs");
        }
        // Leverage needs Liabilities on both years or Debt on both (see leverage_pair).
        if !(fin(t.total_liabilities_usd) && fin(p.total_liabilities_usd))
            && !(fin(t.total_debt_usd) && fin(p.total_debt_usd))
        {
            missing.push("total_liabilities");
        }
        if !(fin(t.current_assets_usd) && fin(p.current_assets_usd)) {
            missing.push("current_assets");
        }
        if !(fin(t.current_liabilities_usd) && fin(p.current_liabilities_usd)) {
            missing.push("current_liabilities");
        }
        if !(fin(t.diluted_shares) && fin(p.diluted_shares)) {
            missing.push("diluted_shares");
        }
        return unavailable_fields(&missing);
    }
    let score = [
        components.roa_positive,
        components.cfo_positive,
        components.roa_improving,
        components.accruals_quality,
        components.leverage_decreasing,
        components.liquidity_improving,
        components.margin_improving,
        components.turnover_improving,
        components.no_dilution,
    ]
    .into_iter()
    .map(|v| i64::from(v == Some(true)))
    .sum();
    MetricValue::Computed {
        value: PiotroskiProfile {
            components,
            score,
            available_components: available as i64,
            latest_period_end: t.period_end.clone(),
            prior_period_end: p.period_end.clone(),
        },
        provenance: provenance(
            t,
            &[
                "net_income",
                "ocf",
                "total_assets",
                "cogs",
                "diluted_shares",
            ],
            cik,
        ),
    }
}

fn compute_beneish(
    fy_rows: &[&SecXbrlQuarterRecord],
    issuer: IssuerClass,
    cik: Option<&str>,
) -> MetricValue<BeneishProfile> {
    if issuer != IssuerClass::GeneralCorporate {
        return MetricValue::not_applicable(issuer, "Beneish M-Score");
    }
    let Some((t, p)) = consecutive_fy_pair(fy_rows) else {
        return unavailable_fields(&["accounts_receivable", "revenue", "total_assets"]);
    };
    let pos_ratio = |a: Option<f64>, b: Option<f64>, min_denom: f64| match (a, b) {
        (Some(x), Some(y)) if x.is_finite() && y.is_finite() && x >= 0.0 && y > min_denom => {
            let v = x / y;
            v.is_finite().then_some(v)
        }
        _ => None,
    };
    let ar_rev = |r: &SecXbrlQuarterRecord| pos_ratio(r.accounts_receivable_usd, r.revenue_usd, 1.0);
    let gm = |r: &SecXbrlQuarterRecord| match (r.revenue_usd, r.cogs_usd) {
        (Some(rev), Some(cogs)) if rev.is_finite() && cogs.is_finite() && rev > 1.0 => {
            let m = (rev - cogs) / rev;
            (m.is_finite() && m > 1e-4).then_some(m)
        }
        _ => None,
    };
    let soft_assets = |r: &SecXbrlQuarterRecord| match (
        r.total_assets_usd,
        r.current_assets_usd,
        r.ppe_net_usd,
    ) {
        (Some(ta), Some(ca), Some(ppe))
            if ta.is_finite() && ca.is_finite() && ppe.is_finite() && ta > 1.0 =>
        {
            let sa = 1.0 - (ca + ppe) / ta;
            (sa.is_finite() && sa > 1e-4).then_some(sa)
        }
        _ => None,
    };
    let dep_ratio = |r: &SecXbrlQuarterRecord| match (r.da_usd, r.ppe_net_usd) {
        (Some(da), Some(ppe))
            if da.is_finite() && ppe.is_finite() && da >= 0.0 && ppe > 1.0 && (da + ppe) > 1.0 =>
        {
            let d = da / (da + ppe);
            (d.is_finite() && d > 1e-4).then_some(d)
        }
        _ => None,
    };
    let sga_rev = |r: &SecXbrlQuarterRecord| pos_ratio(r.sga_usd, r.revenue_usd, 1.0);
    let tata = |r: &SecXbrlQuarterRecord| match (r.net_income_usd, r.ocf_usd, r.total_assets_usd) {
        (Some(ni), Some(ocf), Some(ta))
            if ni.is_finite() && ocf.is_finite() && ta.is_finite() && ta > 1.0 =>
        {
            let v = (ni - ocf) / ta;
            v.is_finite().then_some(v)
        }
        _ => None,
    };
    let mut missing: Vec<String> = Vec::new();
    let mut push_missing = |name: &str, v: Option<f64>| {
        if v.is_none() {
            missing.push(name.to_string());
        }
    };
    let components = BeneishComponents {
        dsri: pos_ratio(ar_rev(t), ar_rev(p), 1e-4),
        gmi: pos_ratio(gm(p), gm(t), 1e-4),
        aqi: pos_ratio(soft_assets(t), soft_assets(p), 1e-4),
        sgi: pos_ratio(t.revenue_usd, p.revenue_usd, 1.0),
        depi: pos_ratio(dep_ratio(p), dep_ratio(t), 1e-4),
        sgai: pos_ratio(sga_rev(t), sga_rev(p), 1e-4),
        lvgi: beneish_leverage_pair(t, p).and_then(|(lt, lp)| pos_ratio(Some(lt), Some(lp), 1e-4)),
        tata: tata(t),
    };
    push_missing("DSRI", components.dsri);
    push_missing("GMI", components.gmi);
    push_missing("AQI", components.aqi);
    push_missing("SGI", components.sgi);
    push_missing("DEPI", components.depi);
    push_missing("SGAI", components.sgai);
    push_missing("LVGI", components.lvgi);
    push_missing("TATA", components.tata);
    let present = [
        components.dsri,
        components.gmi,
        components.aqi,
        components.sgi,
        components.depi,
        components.sgai,
        components.lvgi,
        components.tata,
    ]
    .into_iter()
    .filter(|v| v.is_some())
    .count();
    if present < 4 {
        return unavailable_fields(&[
            "accounts_receivable",
            "revenue",
            "total_assets",
            "cogs",
            "sga",
            "da",
            "ppe_net",
        ]);
    }
    let m_score = if present == 8 {
        let c = &components;
        Some(round4(
            -4.84
                + 0.920 * c.dsri.unwrap()
                + 0.528 * c.gmi.unwrap()
                + 0.404 * c.aqi.unwrap()
                + 0.892 * c.sgi.unwrap()
                + 0.115 * c.depi.unwrap()
                - 0.172 * c.sgai.unwrap()
                + 4.679 * c.tata.unwrap()
                - 0.327 * c.lvgi.unwrap(),
        ))
    } else {
        None
    };
    MetricValue::Computed {
        value: BeneishProfile {
            components,
            m_score,
            missing_components: missing,
            // Amendment forms are the restatement vehicle: the newest filing
            // for an input period is an amended return, so the M-Score may
            // reflect restated figures rather than as-originally-reported.
            restated_inputs: t.form.ends_with("/A") || p.form.ends_with("/A"),
        },
        provenance: provenance(
            t,
            &[
                "accounts_receivable",
                "revenue",
                "total_assets",
                "cogs",
                "sga",
                "da",
                "ppe_net",
                "net_income",
                "ocf",
            ],
            cik,
        ),
    }
}

fn compute_wc_divergence(
    fy_rows: &[&SecXbrlQuarterRecord],
    issuer: IssuerClass,
    cik: Option<&str>,
) -> MetricValue<WorkingCapitalDivergenceProfile> {
    if issuer != IssuerClass::GeneralCorporate {
        return MetricValue::not_applicable(issuer, "working-capital divergence");
    }
    let (Some(t), Some(p)) = (fy(fy_rows, 0), fy(fy_rows, 1)) else {
        return unavailable_fields(&["accounts_receivable", "revenue"]);
    };
    let growth = |now: Option<f64>, prior: Option<f64>| match (now, prior) {
        (Some(n), Some(pr)) if pr.is_finite() && pr > 0.0 && n.is_finite() => {
            Some((n - pr) / pr * 100.0)
        }
        _ => None,
    };
    let ar_g = growth(t.accounts_receivable_usd, p.accounts_receivable_usd);
    let rev_g = growth(t.revenue_usd, p.revenue_usd);
    let inv_g = growth(t.inventory_usd, p.inventory_usd);
    let cogs_g = growth(t.cogs_usd, p.cogs_usd);
    let Some(ar_g) = ar_g else {
        return unavailable_fields(&["accounts_receivable", "revenue"]);
    };
    let Some(rev_g) = rev_g else {
        return unavailable_fields(&["revenue"]);
    };
    MetricValue::Computed {
        value: WorkingCapitalDivergenceProfile {
            ar_growth_minus_revenue_pp: round2(ar_g - rev_g),
            inventory_growth_minus_revenue_pp: inv_g.map(|g| round2(g - rev_g)),
            inventory_growth_minus_cogs_pp: inv_g.zip(cogs_g).map(|(g, cg)| round2(g - cg)),
        },
        provenance: provenance(
            t,
            &["accounts_receivable", "inventory", "revenue", "cogs"],
            cik,
        ),
    }
}

fn compute_roic(
    fy_rows: &[&SecXbrlQuarterRecord],
    issuer: IssuerClass,
    cik: Option<&str>,
) -> MetricValue<RoicProfile> {
    if issuer != IssuerClass::GeneralCorporate {
        return MetricValue::not_applicable(issuer, "ROIC");
    }
    // Invested capital = Total Debt + Common Equity + Preferred Stock + Minority Interest
    // - Excess Cash. Requires finite, present debt, equity, and cash (no silent zero-fill).
    // ASC 842 operating lease liabilities are intentionally excluded to stay symmetric with
    // GAAP operating income (which already deducts 100% of operating lease expense).
    let invested = |r: &SecXbrlQuarterRecord| -> Option<f64> {
        let td = r.total_debt_usd.filter(|v| v.is_finite() && *v >= 0.0)?;
        let eq = r.equity_usd.filter(|v| v.is_finite())?;
        let cash = r.cash_st_inv_usd.filter(|v| v.is_finite() && *v >= 0.0)?;
        let pref = r
            .preferred_stock_usd
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0); // zero-fill: optional balance-sheet component absent for most issuers
        let nci = r
            .minority_interest_usd
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0); // zero-fill: optional balance-sheet component absent for most issuers
        // Reserve 2% of revenue as operating cash when revenue is available so cash-rich
        // asset-light firms do not collapse IC to near-zero.
        let operating_cash = r
            .revenue_usd
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(0.0, |rev| 0.02 * rev);
        let excess_cash = (cash - operating_cash).max(0.0);
        let ic = td + eq + pref + nci - excess_cash;
        ic.is_finite().then_some(ic).filter(|v| *v > 0.0)
    };
    let nopat_of = |r: &SecXbrlQuarterRecord| -> Option<f64> {
        let ebit = r.operating_income_usd.filter(|v| v.is_finite())?;
        Some(if ebit > 0.0 {
            ebit * (1.0 - STATUTORY_TAX_RATE)
        } else {
            ebit
        })
    };
    let mut annual: Vec<(String, f64)> = Vec::new();
    let mut prev_fy_ic: Option<(NaiveDate, f64)> = None;
    for r in fy_rows {
        let ic_end = invested(r);
        let cur_date = NaiveDate::parse_from_str(&r.period_end, "%Y-%m-%d").ok();
        let avg_ic = match (prev_fy_ic, cur_date, ic_end) {
            (Some((pd, pic)), Some(cd), Some(cic)) if (330..=400).contains(&(cd - pd).num_days()) => {
                Some((pic + cic) / 2.0)
            }
            (_, _, Some(cic)) => Some(cic),
            _ => None,
        };
        if let (Some(cd), Some(cic)) = (cur_date, ic_end) {
            prev_fy_ic = Some((cd, cic));
        }
        let Some(nopat) = nopat_of(r) else {
            continue;
        };
        let Some(ic) = avg_ic.filter(|v| v.is_finite() && *v > 0.0) else {
            continue;
        };
        annual.push((r.period_end.clone(), round2(nopat / ic * 100.0)));
    }
    if annual.len() < 2 {
        return unavailable_fields(&["operating_income", "equity", "total_debt", "cash_st_inv"]);
    }
    let last5: Vec<f64> = annual.iter().rev().take(5).map(|(_, v)| *v).collect();
    let roic_5y_median = median(&last5).map(round2);
    let roiic = |back: usize| -> Option<f64> {
        let n = fy_rows.len();
        if n <= back {
            return None;
        }
        let t = fy_rows[n - 1];
        let p = fy_rows[n - 1 - back];
        let dt = NaiveDate::parse_from_str(&t.period_end, "%Y-%m-%d").ok()?;
        let dp = NaiveDate::parse_from_str(&p.period_end, "%Y-%m-%d").ok()?;
        let span_days = (dt - dp).num_days();
        let min_days = (back as i64) * 330;
        let max_days = (back as i64) * 400;
        if !(min_days..=max_days).contains(&span_days) {
            return None;
        }
        let nopat_t = nopat_of(t)?;
        let nopat_p = nopat_of(p)?;
        let ic_t = invested(t)?;
        let ic_p = invested(p)?;
        let d_ic = ic_t - ic_p;
        // Incremental ROIC is only economically meaningful when invested capital actually grew;
        // shrinking IC sign-inverts growing compounders and shrinking distressed firms.
        if !d_ic.is_finite() || d_ic <= 1.0 || d_ic / ic_p < 0.01 {
            return None;
        }
        Some(round2((nopat_t - nopat_p) / d_ic * 100.0))
    };
    MetricValue::Computed {
        value: RoicProfile {
            annual,
            roic_5y_median_pct: roic_5y_median,
            roiic_3y_pct: roiic(3),
            roiic_5y_pct: roiic(5),
            note: NOPAT_PROXY_NOTE.to_string(),
        },
        provenance: fy_rows.last().and_then(|r| {
            provenance(
                r,
                &[
                    "operating_income",
                    "equity",
                    "total_debt",
                    "cash_st_inv",
                    "operating_lease_liability",
                ],
                cik,
            )
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(period_end: &str, fp: &str) -> SecXbrlQuarterRecord {
        SecXbrlQuarterRecord {
            symbol: "TEST".into(),
            period_end: period_end.into(),
            fiscal_period: fp.into(),
            form: "10-K".into(),
            updated_at: 0,
            ..Default::default()
        }
    }

    fn set(r: &mut SecXbrlQuarterRecord, f: impl FnOnce(&mut SecXbrlQuarterRecord)) {
        f(r);
    }

    fn three_year_gc_rows() -> Vec<SecXbrlQuarterRecord> {
        let mut rows = Vec::new();
        // Three FYs: stable SBC, mild accruals
        for (i, (pe, ni, ocf, ta, rev)) in [
            ("2021-12-31", 100.0, 120.0, 1000.0, 500.0),
            ("2022-12-31", 150.0, 170.0, 1200.0, 600.0),
            ("2023-12-31", 200.0, 230.0, 1500.0, 700.0),
        ]
        .into_iter()
        .enumerate()
        {
            let mut r = rec(pe, "FY");
            set(&mut r, |r| {
                r.net_income_usd = Some(ni);
                r.ocf_usd = Some(ocf);
                r.total_assets_usd = Some(ta);
                r.revenue_usd = Some(rev);
                r.operating_income_usd = Some(ni * 1.2);
                r.equity_usd = Some(ta * 0.6);
                r.total_debt_usd = Some(ta * 0.2);
                r.cash_st_inv_usd = Some(100.0);
                r.diluted_shares = Some(100.0 + 5.0 * i as f64);
                r.sbc_usd = Some(30.0);
                r.capex_usd = Some(60.0);
                r.current_assets_usd = Some(ta * 0.4);
                r.current_liabilities_usd = Some(ta * 0.3);
                r.cogs_usd = Some(rev * 0.5);
                r.sga_usd = Some(rev * 0.2);
                r.ppe_net_usd = Some(ta * 0.4);
                r.accounts_receivable_usd = Some(rev * 0.15);
                r.inventory_usd = Some(rev * 0.1);
                r.total_liabilities_usd = Some(ta * 0.45);
                r.da_usd = Some(80.0);
            });
            rows.push(r);
        }
        // Ensure YoY improvements across the Piotroski signals (except no_dilution).
        let last = rows.last_mut().unwrap();
        last.total_assets_usd = Some(1300.0);
        last.total_debt_usd = Some(234.0);
        last.total_liabilities_usd = Some(546.0);
        last.current_liabilities_usd = Some(364.0);
        last.cogs_usd = Some(336.0);
        rows
    }

    #[test]
    fn gc_issuer_computes_all_core_metrics() {
        let rows = three_year_gc_rows();
        let stats = compute_forensics(ForensicsInput {
            rows: &rows,
            issuer: IssuerClass::GeneralCorporate,
            cik: Some("0000320193"),
        });
        assert!(stats.sbc_fcf.is_computed());
        assert!(stats.dilution.is_computed());
        assert!(stats.sloan_accruals.is_computed());
        assert!(stats.piotroski.is_computed());
        assert!(stats.beneish.is_computed());
        assert!(stats.working_capital_divergence.is_computed());
        assert!(stats.roic.is_computed());
        let sloan = stats.sloan_accruals.as_value().unwrap();
        // (200 - 230) / ((1300 + 1200)/2)
        assert!((sloan.ratio - (-30.0 / 1250.0)).abs() < 1e-4);
        let pio = stats.piotroski.as_value().unwrap();
        assert_eq!(pio.score, 8); // all 9 improving except no_dilution (shares grew 105->110)
        let ben = stats.beneish.as_value().unwrap();
        assert!(ben.m_score.is_some());
        assert!(ben.missing_components.is_empty());
    }

    #[test]
    fn bank_issuer_gets_not_applicable_not_zero() {
        let rows = three_year_gc_rows();
        let stats = compute_forensics(ForensicsInput {
            rows: &rows,
            issuer: IssuerClass::BankOrInsurer,
            cik: None,
        });
        assert!(matches!(stats.sbc_fcf, MetricValue::NotApplicable { .. }));
        assert!(matches!(
            stats.sloan_accruals,
            MetricValue::NotApplicable { .. }
        ));
        assert!(matches!(stats.piotroski, MetricValue::NotApplicable { .. }));
        assert!(matches!(stats.beneish, MetricValue::NotApplicable { .. }));
        assert!(matches!(stats.roic, MetricValue::NotApplicable { .. }));
        assert!(stats.dilution.is_computed()); // share counts valid for banks
    }

    #[test]
    fn reit_issuer_gets_not_applicable_fcf() {
        let rows = three_year_gc_rows();
        let stats = compute_forensics(ForensicsInput {
            rows: &rows,
            issuer: IssuerClass::Reit,
            cik: None,
        });
        assert!(matches!(stats.sbc_fcf, MetricValue::NotApplicable { .. }));
    }

    #[test]
    fn missing_tags_yield_unavailable_listing_inputs() {
        let _rows = three_year_gc_rows();
        let mut minimal = rec("2023-12-31", "FY");
        minimal.net_income_usd = Some(10.0);
        let rows = vec![minimal];
        let stats = compute_forensics(ForensicsInput {
            rows: &rows,
            issuer: IssuerClass::GeneralCorporate,
            cik: None,
        });
        match stats.sloan_accruals {
            MetricValue::Unavailable { missing_inputs } => {
                assert_eq!(missing_inputs, vec!["us-gaap:Assets".to_string()]);
            }
            other => panic!("expected Unavailable, got {other:?}"),
        }
    }

    #[test]
    fn negative_fcf_is_computed_not_dropped() {
        let mut r = rec("2023-12-31", "FY");
        r.ocf_usd = Some(-50.0);
        r.capex_usd = Some(20.0);
        r.revenue_usd = Some(100.0);
        r.sbc_usd = Some(10.0);
        let stats = compute_sbc_fcf(&[&r], &[], IssuerClass::GeneralCorporate, None);
        let v = stats.as_value().unwrap();
        assert_eq!(v.fcf_ttm_usd, -70.0);
        assert_eq!(v.sbc_adjusted_fcf_ttm_usd, -80.0);
    }

    #[test]
    fn split_jump_restricts_cagr_window() {
        let mut rows: Vec<SecXbrlQuarterRecord> = Vec::new();
        for (pe, sh) in [
            ("2020-12-31", 1000.0),
            ("2021-12-31", 2000.0), // 2:1 split
            ("2022-12-31", 2020.0),
            ("2023-12-31", 2030.0),
            ("2024-12-31", 2040.0),
            ("2025-12-31", 2050.0),
        ] {
            let mut r = rec(pe, "FY");
            r.diluted_shares = Some(sh);
            rows.push(r);
        }
        let stats = compute_dilution(&rows.iter().collect::<Vec<_>>(), None);
        let v = stats.as_value().unwrap();
        assert!(v.split_adjusted);
        assert!(v.net_share_change_5y_pct.is_none());
        assert!(v.net_cost_per_share_retired_usd.is_none());
        let ratio: f64 = 2050.0 / 2020.0;
        let c3 = v.diluted_share_cagr_3y_pct.unwrap();
        assert!((c3 - (ratio.powf(1.0 / 3.0) - 1.0) * 100.0).abs() < 1e-2);
    }

    #[test]
    fn sbc_fcf_annual_fallback_rejects_zero_ocf_and_quarterly_keeps_edgar_url() {
        let mut zero_ocf = rec("2025-12-31", "FY");
        zero_ocf.ocf_usd = Some(0.0);
        zero_ocf.capex_usd = Some(10.0);
        zero_ocf.sbc_usd = Some(5.0);
        zero_ocf.revenue_usd = Some(100.0);
        assert!(matches!(
            compute_sbc_fcf(
                &[&zero_ocf],
                &[],
                IssuerClass::GeneralCorporate,
                Some("0000320193")
            ),
            MetricValue::Unavailable { .. }
        ));

        let prov_json = r#"{"ocf":{"accession_no":"0000320193-25-000001","form":"10-Q","filed":"2025-11-01","concept":"us-gaap:NetCashProvidedByUsedInOperatingActivities"}}"#;
        let q_rows: Vec<SecXbrlQuarterRecord> =
            ["2025-03-31", "2025-06-30", "2025-09-30", "2025-12-31"]
                .into_iter()
                .enumerate()
                .map(|(i, pe)| {
                    let mut r = rec(pe, &format!("Q{}", i + 1));
                    r.ocf_usd = Some(50.0);
                    r.capex_usd = Some(10.0);
                    r.sbc_usd = Some(15.0);
                    r.revenue_usd = Some(100.0);
                    r.fact_provenance_json = Some(prov_json.into());
                    r
                })
                .collect();
        let fq: Vec<&SecXbrlQuarterRecord> = q_rows.iter().collect();
        match compute_sbc_fcf(&[], &fq, IssuerClass::GeneralCorporate, Some("0000320193")) {
            MetricValue::Computed {
                provenance: Some(p),
                ..
            } => {
                assert!(
                    p.edgar_url.contains("320193"),
                    "missing edgar_url: {:?}",
                    p.edgar_url
                );
            }
            other => panic!("expected Computed with provenance, got {other:?}"),
        }
    }

    #[test]
    fn beneish_missing_components_reported() {
        let mut rows: Vec<SecXbrlQuarterRecord> = Vec::new();
        for pe in ["2022-12-31", "2023-12-31"] {
            let mut r = rec(pe, "FY");
            r.revenue_usd = Some(600.0);
            r.net_income_usd = Some(50.0);
            r.ocf_usd = Some(40.0);
            r.total_assets_usd = Some(1200.0);
            r.accounts_receivable_usd = Some(90.0);
            r.current_assets_usd = Some(400.0);
            r.ppe_net_usd = Some(500.0);
            rows.push(r);
        }
        let stats = compute_beneish(
            &rows.iter().collect::<Vec<_>>(),
            IssuerClass::GeneralCorporate,
            None,
        );
        match stats {
            MetricValue::Computed { value, .. } => {
                assert!(value.m_score.is_none());
                assert_eq!(value.missing_components.len(), 4);
                assert!(value.missing_components.contains(&"SGAI".to_string()));
            }
            other => panic!("expected Computed partial, got {other:?}"),
        }
    }

    #[test]
    fn sbc_pct_ocf_never_reports_negative_burn_on_cash_burning_ocf() {
        let mut r = rec("2023-12-31", "FY");
        set(&mut r, |r| {
            r.ocf_usd = Some(-50.0);
            r.capex_usd = Some(10.0);
            r.sbc_usd = Some(30.0);
            r.revenue_usd = Some(300.0);
        });
        let stats = compute_sbc_fcf(&[&r], &[], IssuerClass::GeneralCorporate, None);
        let v = stats.as_value().unwrap();
        // Hand-computed: OCF = -50, SBC = 30 -> the OCF ratio is undefined
        // (would read -60%); it must be None with an explicit basis note.
        assert_eq!(v.sbc_pct_ocf, None);
        assert!(v.confidence_flags.contains(&"negative_ocf".to_string()));
        assert!((v.sbc_pct_revenue - 10.0).abs() < 1e-9);
        assert_eq!(v.fcf_ttm_usd, -60.0);
        assert_eq!(v.sbc_adjusted_fcf_ttm_usd, -90.0);
    }

    #[test]
    fn high_sbc_burn_fires_when_sbc_materially_drives_a_cash_burn() {
        use crate::stats::{EmpiricalFlagInputs, evaluate_empirical_flags};
        let forensics = ForensicsStats {
            issuer_class: IssuerClass::GeneralCorporate,
            // OCF = -50, SBC = 30: SBC covers 60% of the burn magnitude while
            // the revenue share (10%) stays under the 15% branch.
            sbc_fcf: MetricValue::Computed {
                value: SbcFcfProfile {
                    ocf_ttm_usd: -50.0,
                    capex_ttm_usd: 10.0,
                    sbc_ttm_usd: 30.0,
                    revenue_ttm_usd: 300.0,
                    fcf_ttm_usd: -60.0,
                    sbc_adjusted_fcf_ttm_usd: -90.0,
                    sbc_pct_ocf: None,
                    sbc_pct_revenue: 10.0,
                    confidence_flags: vec!["negative_ocf".to_string()],
                    period_basis: PeriodBasis::Ttm4Q,
                },
                provenance: None,
            },
            dilution: MetricValue::Unavailable {
                missing_inputs: Vec::new(),
            },
            sloan_accruals: MetricValue::Unavailable {
                missing_inputs: Vec::new(),
            },
            piotroski: MetricValue::Unavailable {
                missing_inputs: Vec::new(),
            },
            beneish: MetricValue::Unavailable {
                missing_inputs: Vec::new(),
            },
            working_capital_divergence: MetricValue::Unavailable {
                missing_inputs: Vec::new(),
            },
            roic: MetricValue::Unavailable {
                missing_inputs: Vec::new(),
            },
        };
        let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
            forensics: Some(&forensics),
            ..EmpiricalFlagInputs::default()
        });
        assert!(
            flags.contains(&"high_sbc_burn".to_string()),
            "SBC at 60% of the burn magnitude must fire high_sbc_burn: {flags:?}"
        );
    }

    #[test]
    fn piotroski_leverage_compares_one_basis_across_years() {
        // t reports both Liabilities (900) and debt (250); the prior year
        // reports only debt (300). Same basis (debt/TA): 0.25 < 0.30 ->
        // leverage fell. Cross basis (old behavior): 0.90 vs 0.30 -> "rose".
        let mut t = rec("2024-12-31", "FY");
        set(&mut t, |r| {
            r.total_assets_usd = Some(1000.0);
            r.total_liabilities_usd = Some(900.0);
            r.total_debt_usd = Some(250.0);
        });
        let mut p = rec("2023-12-31", "FY");
        set(&mut p, |r| {
            r.total_assets_usd = Some(1000.0);
            r.total_debt_usd = Some(300.0);
        });
        for r in [&mut t, &mut p] {
            set(r, |r| {
                r.net_income_usd = Some(100.0);
                r.ocf_usd = Some(120.0);
                r.revenue_usd = Some(500.0);
                r.cogs_usd = Some(300.0);
                r.current_assets_usd = Some(400.0);
                r.current_liabilities_usd = Some(200.0);
                r.diluted_shares = Some(1000.0);
            });
        }
        // Rows must be ascending (fy(0) = newest FY row): 2023 debt-only, 2024 TL+debt.
        let rows = [p, t];
        let stats = compute_piotroski(
            &rows.iter().collect::<Vec<_>>(),
            IssuerClass::GeneralCorporate,
            None,
        );
        let v = stats.as_value().unwrap();
        assert_eq!(
            v.components.leverage_decreasing,
            Some(true),
            "leverage must be judged on one basis (debt/TA): {v:?}"
        );
    }

    #[test]
    fn piotroski_roa_and_turnover_are_none_on_negative_total_assets() {
        // Negative book equity: TA = -500 in the current year sign-inverts
        // ROA and asset turnover; the components must be unavailable instead.
        let mut t = rec("2024-12-31", "FY");
        set(&mut t, |r| {
            r.total_assets_usd = Some(-500.0);
            r.net_income_usd = Some(100.0);
        });
        let mut p = rec("2023-12-31", "FY");
        set(&mut p, |r| {
            r.total_assets_usd = Some(1000.0);
            r.net_income_usd = Some(50.0);
        });
        for r in [&mut t, &mut p] {
            set(r, |r| {
                r.ocf_usd = Some(120.0);
                r.revenue_usd = Some(500.0);
                r.cogs_usd = Some(300.0);
                r.total_liabilities_usd = Some(600.0);
                r.current_assets_usd = Some(400.0);
                r.current_liabilities_usd = Some(200.0);
                r.diluted_shares = Some(1000.0);
            });
        }
        // Ascending order: the 2024 negative-TA row is the "current" year.
        let rows = [p, t];
        let stats = compute_piotroski(
            &rows.iter().collect::<Vec<_>>(),
            IssuerClass::GeneralCorporate,
            None,
        );
        let v = stats.as_value().unwrap();
        assert_eq!(v.components.roa_improving, None);
        assert_eq!(v.components.turnover_improving, None);
    }

    #[test]
    fn beneish_refuses_m_score_on_negative_total_assets() {
        // All 8 components are "present" under the old abs-guard, but the
        // current year's TA = -500 sign-inverts AQI, TATA and LVGI; the
        // M-Score basis is corrupt and the components must report missing.
        let mut rows: Vec<SecXbrlQuarterRecord> = Vec::new();
        for (pe, ta) in [("2023-12-31", 1000.0), ("2024-12-31", -500.0)] {
            let mut r = rec(pe, "FY");
            set(&mut r, |r| {
                r.revenue_usd = Some(600.0);
                r.cogs_usd = Some(400.0);
                r.sga_usd = Some(100.0);
                r.net_income_usd = Some(50.0);
                r.ocf_usd = Some(40.0);
                r.accounts_receivable_usd = Some(90.0);
                r.current_assets_usd = Some(400.0);
                r.ppe_net_usd = Some(500.0);
                r.da_usd = Some(50.0);
                r.total_assets_usd = Some(ta);
                r.total_liabilities_usd = Some(900.0);
            });
            rows.push(r);
        }
        let stats = compute_beneish(
            &rows.iter().collect::<Vec<_>>(),
            IssuerClass::GeneralCorporate,
            None,
        );
        match stats {
            MetricValue::Computed { value, .. } => {
                assert!(
                    value.m_score.is_none(),
                    "negative TA must not produce an M-Score: {:?}",
                    value.m_score
                );
                assert!(value.missing_components.contains(&"TATA".to_string()));
                assert!(value.missing_components.contains(&"LVGI".to_string()));
            }
            other => panic!("expected Computed with missing components, got {other:?}"),
        }
    }

    #[test]
    fn sloan_rejects_negative_average_total_assets() {
        // TA: 100 (current) vs -300 (prior) -> avg = -100. The ratio
        // (NI - OCF)/avg would be sign-inverted; the metric must be
        // Unavailable, never a fabricated negative accrual ratio.
        let mut t = rec("2024-12-31", "FY");
        set(&mut t, |r| {
            r.net_income_usd = Some(50.0);
            r.ocf_usd = Some(0.0);
            r.total_assets_usd = Some(100.0);
        });
        let mut p = rec("2023-12-31", "FY");
        set(&mut p, |r| {
            r.net_income_usd = Some(50.0);
            r.ocf_usd = Some(0.0);
            r.total_assets_usd = Some(-300.0);
        });
        let rows = [t, p];
        let stats = compute_sloan(
            &rows.iter().collect::<Vec<_>>(),
            IssuerClass::GeneralCorporate,
            None,
        );
        assert!(
            matches!(stats, MetricValue::Unavailable { .. }),
            "negative avg TA must not yield a computed ratio: {stats:?}"
        );
    }

    #[test]
    fn piotroski_unavailable_reports_the_actually_missing_inputs() {
        // Missing: revenue (margin+turnover), total_liabilities (leverage),
        // current_liabilities (liquidity). Present: ni, ocf, TA, cogs, shares.
        // The old code always listed the same hardcoded five tags.
        let mut t = rec("2024-12-31", "FY");
        let mut p = rec("2023-12-31", "FY");
        for r in [&mut t, &mut p] {
            set(r, |r| {
                r.net_income_usd = Some(100.0);
                r.ocf_usd = Some(120.0);
                r.total_assets_usd = Some(1000.0);
                r.cogs_usd = Some(300.0);
                r.diluted_shares = Some(1000.0);
                r.current_assets_usd = Some(400.0);
            });
        }
        let rows = [p, t]; // ascending: fy(0) = newest
        let stats = compute_piotroski(
            &rows.iter().collect::<Vec<_>>(),
            IssuerClass::GeneralCorporate,
            None,
        );
        match stats {
            MetricValue::Unavailable { missing_inputs } => {
                assert!(
                    missing_inputs.contains(&"us-gaap:Revenues".to_string()),
                    "{missing_inputs:?}"
                );
                assert!(
                    missing_inputs.contains(&"us-gaap:Liabilities".to_string()),
                    "{missing_inputs:?}"
                );
                assert!(
                    missing_inputs
                        .contains(&"us-gaap:LiabilitiesCurrent".to_string()),
                    "{missing_inputs:?}"
                );
                assert!(
                    !missing_inputs.contains(&"us-gaap:NetIncomeLoss".to_string()),
                    "net_income is present: {missing_inputs:?}"
                );
                assert!(
                    !missing_inputs.contains(&"us-gaap:Assets".to_string()),
                    "total_assets is present: {missing_inputs:?}"
                );
                assert!(
                    !missing_inputs
                        .contains(&"us-gaap:WeightedAverageNumberOfDilutedSharesOutstanding".to_string()),
                    "diluted_shares is present: {missing_inputs:?}"
                );
            }
            other => panic!("expected Unavailable (5 of 9 components), got {other:?}"),
        }
    }

    #[test]
    fn piotroski_weak_requires_completeness_or_a_hopeless_best_case() {
        use crate::stats::{EmpiricalFlagInputs, evaluate_empirical_flags};
        let mk = |score: i64, available: i64, components: PiotroskiComponents| ForensicsStats {
            issuer_class: IssuerClass::GeneralCorporate,
            piotroski: MetricValue::Computed {
                value: PiotroskiProfile {
                    components,
                    score,
                    available_components: available,
                    latest_period_end: "2024-12-31".into(),
                    prior_period_end: "2023-12-31".into(),
                },
                provenance: None,
            },
            dilution: MetricValue::Unavailable {
                missing_inputs: Vec::new(),
            },
            sbc_fcf: MetricValue::Unavailable {
                missing_inputs: Vec::new(),
            },
            sloan_accruals: MetricValue::Unavailable {
                missing_inputs: Vec::new(),
            },
            beneish: MetricValue::Unavailable {
                missing_inputs: Vec::new(),
            },
            working_capital_divergence: MetricValue::Unavailable {
                missing_inputs: Vec::new(),
            },
            roic: MetricValue::Unavailable {
                missing_inputs: Vec::new(),
            },
        };
        let flags_of = |stats: &ForensicsStats| {
            evaluate_empirical_flags(&EmpiricalFlagInputs {
                forensics: Some(stats),
                ..EmpiricalFlagInputs::default()
            })
        };

        // Score 2 on a profile where only 2 of 9 components are computable:
        // the 7 missing ones could all have passed, so this cannot prove a
        // weak F-Score and must not fire.
        let excusable = mk(
            2,
            2,
            PiotroskiComponents {
                roa_positive: Some(true),
                cfo_positive: Some(true),
                ..Default::default()
            },
        );
        assert!(
            !flags_of(&excusable).contains(&"piotroski_weak".to_string()),
            "2 of 9 computable components cannot prove weakness"
        );

        // Complete and weak (1/9) fires.
        let complete_weak = mk(
            1,
            9,
            PiotroskiComponents {
                roa_positive: Some(true),
                cfo_positive: Some(false),
                roa_improving: Some(false),
                accruals_quality: Some(false),
                leverage_decreasing: Some(false),
                liquidity_improving: Some(false),
                margin_improving: Some(false),
                turnover_improving: Some(false),
                no_dilution: Some(false),
            },
        );
        assert!(
            flags_of(&complete_weak)
                .contains(&"piotroski_weak".to_string()),
            "1/9 complete must fire"
        );

        // Incomplete but hopeless: score 1 with 7 computable -> even the
        // best case (3/9) stays weak, so it fires despite the gap.
        let hopeless = mk(
            1,
            7,
            PiotroskiComponents {
                roa_positive: Some(true),
                cfo_positive: Some(false),
                roa_improving: Some(false),
                accruals_quality: Some(false),
                leverage_decreasing: Some(false),
                liquidity_improving: Some(false),
                margin_improving: Some(false),
                turnover_improving: None,
                no_dilution: None,
            },
        );
        assert!(
            flags_of(&hopeless).contains(&"piotroski_weak".to_string()),
            "best case 3/9 is still weak and must fire"
        );
    }

    #[test]
    fn piotroski_profile_reports_available_components() {
        // All 9 would pass except cogs and diluted shares are missing, so 7
        // are computable; the score covers only those (6 of 7 pass here).
        let mut t = rec("2024-12-31", "FY");
        let mut p = rec("2023-12-31", "FY");
        for r in [&mut t, &mut p] {
            set(r, |r| {
                r.net_income_usd = Some(100.0);
                r.ocf_usd = Some(120.0);
                r.total_assets_usd = Some(1000.0);
                r.revenue_usd = Some(500.0);
                r.total_liabilities_usd = Some(600.0);
                r.current_assets_usd = Some(400.0);
                r.current_liabilities_usd = Some(200.0);
            });
        }
        // Latest year improves everything measurable.
        set(&mut t, |r| {
            r.net_income_usd = Some(150.0);
            r.ocf_usd = Some(200.0);
            r.revenue_usd = Some(600.0);
            r.current_assets_usd = Some(500.0);
        });
        let rows = [p, t]; // ascending: fy(0) = newest
        let stats = compute_piotroski(
            &rows.iter().collect::<Vec<_>>(),
            IssuerClass::GeneralCorporate,
            None,
        );
        let v = stats.as_value().unwrap();
        assert_eq!(v.available_components, 7);
        // Hand-computed: roa+, cfo+, roa improving, accruals quality (200 > 150),
        // liquidity improving, turnover improving pass; leverage is flat.
        assert_eq!(v.score, 6);
    }

    #[test]
    fn sbc_fcf_period_basis_distinguishes_ttm_from_fy_fallback() {
        let mut r = rec("2025-12-31", "FY");
        set(&mut r, |r| {
            r.ocf_usd = Some(200.0);
            r.capex_usd = Some(50.0);
            r.sbc_usd = Some(30.0);
            r.revenue_usd = Some(400.0);
        });
        let fy_only = compute_sbc_fcf(&[&r], &[], IssuerClass::GeneralCorporate, None);
        match &fy_only {
            MetricValue::Computed { value, .. } => {
                assert_eq!(value.period_basis, PeriodBasis::LatestFy);
            }
            other => panic!("expected FY fallback profile, got {other:?}"),
        }

        let q_rows: Vec<SecXbrlQuarterRecord> =
            ["2025-03-31", "2025-06-30", "2025-09-30", "2025-12-31"]
                .into_iter()
                .enumerate()
                .map(|(i, pe)| {
                    let mut q = rec(pe, &format!("Q{}", i + 1));
                    set(&mut q, |q| {
                        q.ocf_usd = Some(50.0);
                        q.capex_usd = Some(10.0);
                        q.sbc_usd = Some(15.0);
                        q.revenue_usd = Some(100.0);
                    });
                    q
                })
                .collect();
        let fq: Vec<&SecXbrlQuarterRecord> = q_rows.iter().collect();
        let ttm = compute_sbc_fcf(&[], &fq, IssuerClass::GeneralCorporate, None);
        match &ttm {
            MetricValue::Computed { value, .. } => {
                assert_eq!(value.period_basis, PeriodBasis::Ttm4Q);
            }
            other => panic!("expected TTM profile, got {other:?}"),
        }
    }

    #[test]
    fn beneish_marks_restated_inputs_from_amendment_filings() {
        // Full component coverage, but the newest input period was filed as a
        // 10-K/A: the M-Score basis may be restated and must say so.
        let mut rows: Vec<SecXbrlQuarterRecord> = Vec::new();
        for (pe, form) in [("2023-12-31", "10-K"), ("2024-12-31", "10-K/A")] {
            let mut r = rec(pe, "FY");
            r.form = form.into();
            set(&mut r, |r| {
                r.revenue_usd = Some(600.0);
                r.cogs_usd = Some(400.0);
                r.sga_usd = Some(100.0);
                r.net_income_usd = Some(50.0);
                r.ocf_usd = Some(40.0);
                r.accounts_receivable_usd = Some(90.0);
                r.current_assets_usd = Some(400.0);
                r.ppe_net_usd = Some(500.0);
                r.da_usd = Some(50.0);
                r.total_assets_usd = Some(1000.0);
                r.total_liabilities_usd = Some(900.0);
            });
            rows.push(r);
        }
        let stats = compute_beneish(
            &rows.iter().collect::<Vec<_>>(),
            IssuerClass::GeneralCorporate,
            None,
        );
        match stats {
            MetricValue::Computed { value, .. } => {
                assert!(
                    value.restated_inputs,
                    "a 10-K/A input period must set restated_inputs"
                );
            }
            other => panic!("expected Computed profile, got {other:?}"),
        }

        // Unamended filings stay clean.
        let mut clean = rows;
        clean[1].form = "10-K".into();
        let stats = compute_beneish(
            &clean.iter().collect::<Vec<_>>(),
            IssuerClass::GeneralCorporate,
            None,
        );
        match stats {
            MetricValue::Computed { value, .. } => {
                assert!(!value.restated_inputs);
            }
            other => panic!("expected Computed profile, got {other:?}"),
        }
    }

    #[test]
    fn provenance_uses_fact_provenance_json() {
        let mut r = rec("2023-12-31", "FY");
        r.net_income_usd = Some(100.0);
        r.ocf_usd = Some(120.0);
        r.total_assets_usd = Some(1000.0);
        r.fact_provenance_json = Some(
            r#"{"net_income":{"accession_no":"0001","form":"10-K","filed":"2024-02-10","concept":"us-gaap:NetIncomeLoss"},"ocf":{"accession_no":"0001","form":"10-K","filed":"2024-02-10","concept":"us-gaap:NetCashProvidedByUsedInOperatingActivities"},"total_assets":{"accession_no":"0001","form":"10-K","filed":"2024-02-10","concept":"us-gaap:Assets"}}"#.into(),
        );
        let rows = [r.clone(), r];
        let stats = compute_sloan(
            &rows.iter().collect::<Vec<_>>(),
            IssuerClass::GeneralCorporate,
            Some("0000320193"),
        );
        match stats {
            MetricValue::Computed {
                provenance: Some(p),
                ..
            } => {
                assert_eq!(p.accession_no, "0001");
                assert_eq!(p.xbrl_tags.len(), 3);
                assert!(p.edgar_url.contains("320193"));
            }
            other => panic!("expected provenance, got {other:?}"),
        }
    }
}
