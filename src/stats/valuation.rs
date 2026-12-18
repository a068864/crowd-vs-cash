use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, NaiveDate};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::db::repo::{
    CompanyValuationRecord, EarningsRecord, EquityDailyPriceRecord, MarketQuoteRecord,
    SecXbrlQuarterRecord,
};
use crate::sources::finnhub::FinnhubMetricSeries;

use super::forensics::{
    canonicalize_xbrl_rows, is_unadjusted_split_jump, normalized_basic_shares,
    normalized_diluted_shares,
};
use super::{
    MetricStatus, PercentileBand, SignalTone, VALUATION_MIN_HISTORY_POINTS,
    classify_percentile_band, empirical_percentile, find_prior_year_period, median, round2,
};

pub const PER_SHARE_CLASS_DIVERGENCE_RATIO: f64 = 3.0;
const XBRL_VS_VENDOR_MCAP_TOLERANCE: f64 = 0.15;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShareClassAlignment {
    Aligned,
    Mismatched {
        quote_price_usd: f64,
        vendor_52w_low_usd: Option<f64>,
        vendor_52w_high_usd: Option<f64>,
    },
    EconomicShareRatioMismatch {
        quote_price_usd: f64,
        xbrl_shares: f64,
        vendor_implied_shares: f64,
        ratio: f64,
    },
}

impl ShareClassAlignment {
    #[must_use]
    pub const fn is_mismatched(&self) -> bool {
        matches!(
            self,
            Self::Mismatched { .. } | Self::EconomicShareRatioMismatch { .. }
        )
    }

    #[must_use]
    pub const fn is_vendor_per_share_mismatched(&self) -> bool {
        matches!(self, Self::Mismatched { .. })
    }

    #[must_use]
    pub fn reason(&self) -> Option<String> {
        match *self {
            Self::Aligned => None,
            Self::Mismatched {
                quote_price_usd,
                vendor_52w_low_usd: Some(lo),
                vendor_52w_high_usd: Some(hi),
            } => Some(format!(
                "Finnhub 52w range (${lo}..${hi}) diverges >3x from quote price (${quote_price_usd:.2}); vendor per-share metrics quarantined"
            )),
            Self::Mismatched {
                quote_price_usd,
                vendor_52w_low_usd,
                vendor_52w_high_usd,
            } => match vendor_52w_low_usd.or(vendor_52w_high_usd) {
                Some(anchor) => Some(format!(
                    "Finnhub 52w anchor (${anchor}) diverges >3x from quote price (${quote_price_usd:.2}); vendor per-share metrics quarantined"
                )),
                None => Some(format!(
                    "Finnhub per-share anchor diverges >3x from quote price (${quote_price_usd:.2}); vendor per-share metrics quarantined"
                )),
            },
            Self::EconomicShareRatioMismatch {
                quote_price_usd,
                xbrl_shares,
                vendor_implied_shares,
                ratio,
            } => Some(format!(
                "XBRL shares ({xbrl_shares:.0}) diverge {ratio:.2}x from vendor-implied shares ({vendor_implied_shares:.0}) at ${quote_price_usd:.2} (ADR/unit ratio mismatch); refusing price*XBRL_shares"
            )),
        }
    }
}

#[must_use]
pub fn detect_vendor_per_share_alignment(
    quote_price: Option<f64>,
    val_cache: Option<&CompanyValuationRecord>,
) -> ShareClassAlignment {
    let Some(px) = quote_price.filter(|v| v.is_finite() && *v > 0.0) else {
        return ShareClassAlignment::Aligned;
    };
    let lo = val_cache
        .and_then(|v| v.week_52_low)
        .filter(|v| v.is_finite() && *v > 0.0);
    let hi = val_cache
        .and_then(|v| v.week_52_high)
        .filter(|v| v.is_finite() && *v > 0.0);
    if lo.is_some_and(|l| px * PER_SHARE_CLASS_DIVERGENCE_RATIO < l)
        || hi.is_some_and(|h| px > h * PER_SHARE_CLASS_DIVERGENCE_RATIO)
    {
        ShareClassAlignment::Mismatched {
            quote_price_usd: px,
            vendor_52w_low_usd: lo.map(round2),
            vendor_52w_high_usd: hi.map(round2),
        }
    } else {
        ShareClassAlignment::Aligned
    }
}

/// Evaluates share-class alignment using:
/// 1. 52w vendor range vs live quote (>3x catch for BRK.B vs BRK.A), and
/// 2. XBRL economic diluted shares vs `vendor_entity_mcap / vendor_reference_price`
///    (eliminating intraday move skew via `prev_close` and distinguishing US dual-class
///    common shares with consolidated diluted EPS from ADR/unit-ratio mismatches).
#[must_use]
pub fn detect_share_class_alignment(
    quote: Option<&MarketQuoteRecord>,
    val_cache: Option<&CompanyValuationRecord>,
    xbrl_rows: &[SecXbrlQuarterRecord],
    daily_prices: &[EquityDailyPriceRecord],
) -> ShareClassAlignment {
    let px_opt = quote.map(|q| q.price).filter(|v| v.is_finite() && *v > 0.0);
    let range_check = detect_vendor_per_share_alignment(px_opt, val_cache);
    if range_check.is_mismatched() {
        return range_check;
    }
    let Some(px) = px_opt else {
        return ShareClassAlignment::Aligned;
    };
    let vendor_currency_usd = val_cache
        .and_then(|v| v.currency.as_deref())
        .is_none_or(|c| c.eq_ignore_ascii_case("USD"));
    if !vendor_currency_usd {
        return ShareClassAlignment::Aligned;
    }
    let Some(fm) = val_cache
        .and_then(|v| v.market_cap_usd)
        .filter(|v| v.is_finite() && *v > 0.0)
    else {
        return ShareClassAlignment::Aligned;
    };
    let prev_close = quote
        .and_then(|q| q.prev_close)
        .filter(|p| p.is_finite() && *p > 0.0);
    let ref_px = prev_close.unwrap_or(px);
    let vendor_implied_shares = fm / ref_px;
    if !vendor_implied_shares.is_finite() || vendor_implied_shares <= 0.0 {
        return ShareClassAlignment::Aligned;
    }

    let canonical_xbrl = canonicalize_xbrl_rows(xbrl_rows);
    let mut rows_sorted: Vec<&SecXbrlQuarterRecord> = canonical_xbrl.iter().collect();
    rows_sorted.sort_by(|a, b| {
        b.period_end
            .cmp(&a.period_end)
            .then_with(|| (a.fiscal_period == "FY").cmp(&(b.fiscal_period == "FY")))
    });
    let Some(latest_sh_row) = rows_sorted
        .into_iter()
        .find(|r| normalized_diluted_shares(r).is_some() || normalized_basic_shares(r).is_some())
    else {
        return ShareClassAlignment::Aligned;
    };
    let diluted_multi_class = latest_sh_row
        .fact_provenance_json
        .as_deref()
        .is_some_and(|raw| raw.contains("\"diluted_shares_multi_class\""));
    if diluted_multi_class {
        return ShareClassAlignment::Aligned;
    }
    let Some(raw_xbrl_dil) = normalized_diluted_shares(latest_sh_row) else {
        return ShareClassAlignment::Aligned;
    };
    let split_map = super::forensics::build_split_factor_map(daily_prices);
    let xbrl_dil = super::forensics::split_adjusted_shares(
        latest_sh_row,
        "diluted_shares",
        raw_xbrl_dil,
        &split_map,
    );
    let vendor_shares = val_cache
        .and_then(|v| v.shares_outstanding)
        .filter(|v| v.is_finite() && *v > 0.0);
    let vendor_shares_agree = vendor_shares
        .is_some_and(|vs| ((xbrl_dil / vs) - 1.0).abs() <= XBRL_VS_VENDOR_MCAP_TOLERANCE);
    let ratio = xbrl_dil / vendor_implied_shares;
    if (ratio - 1.0).abs() > XBRL_VS_VENDOR_MCAP_TOLERANCE
        && !(prev_close.is_none() && vendor_shares_agree)
    {
        ShareClassAlignment::EconomicShareRatioMismatch {
            quote_price_usd: px,
            xbrl_shares: xbrl_dil,
            vendor_implied_shares,
            ratio: round2(ratio),
        }
    } else {
        ShareClassAlignment::Aligned
    }
}

fn has_xbrl_multi_class_share_ambiguity(row: &SecXbrlQuarterRecord) -> bool {
    let Some(raw) = row.fact_provenance_json.as_deref() else {
        return false;
    };
    let Ok(map) = serde_json::from_str::<HashMap<String, serde_json::Value>>(raw) else {
        return false;
    };
    map.contains_key("basic_shares_multi_class") || map.contains_key("diluted_shares_multi_class")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Explicit Enterprise Value balance-sheet components from SEC XBRL (USD); missing facts remain null rather than coercing to zero."
)]
pub struct EvComponents {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Consolidated equity market capitalization (USD).")]
    pub market_cap_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest SEC XBRL total debt (USD).")]
    pub total_debt_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest SEC XBRL unrestricted cash & short-term investments (USD).")]
    pub cash_st_inv_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest SEC XBRL preferred stock carrying value (USD).")]
    pub preferred_stock_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest SEC XBRL minority / non-controlling interest (USD).")]
    pub minority_interest_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Latest SEC XBRL ASC 842 operating lease liability (USD); disclosed separately from EV/IC."
    )]
    pub operating_lease_liability_usd: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Explicit record of a metric suppressed by issuer archetype or accounting guardrails."
)]
pub struct SuppressedMetric {
    #[schemars(description = "Machine-readable metric key that was suppressed.")]
    pub metric: String,
    #[schemars(
        description = "Factual reason why the metric was suppressed or marked not applicable."
    )]
    pub reason: String,
}

impl SuppressedMetric {
    /// Returns `true` when this entry reflects a vendor data-quality quarantine or
    /// missing-input data limitation (e.g., >3x share-class price divergence, consensus
    /// mismatch, or unavailable XBRL inputs) rather than a structural/domain `NotApplicable`
    /// exclusion.
    #[must_use]
    pub fn is_data_quality_quarantine(&self) -> bool {
        let r = self.reason.to_ascii_lowercase();
        matches!(self.metric.as_str(), "forward_pe" | "week_52_range")
            || r.contains("quarantined")
            || r.contains("share-class")
            || r.contains("share class")
            || r.contains("contradicts live quarterly eps consensus")
            || r.contains("unavailable")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Explicit reason why trailing P/E was suppressed rather than missing from upstream feeds."
)]
pub enum PeSuppressionReason {
    OutlierGt200,
    NonPositiveEarnings,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Valuation multiples, 5-year historical medians/percentiles, and capital-return metrics grounded in SEC EDGAR XBRL and Finnhub free endpoints."
)]
pub struct ValuationStats {
    #[schemars(
        description = "Hygiene status: ok, thin (partial coverage), missing (no quote/XBRL/Finnhub metrics), or suspect (currency/share-class anomaly)."
    )]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Human-readable explanation when status is not ok or specific multiples are excluded."
    )]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Latest ISO date (YYYY-MM-DD) of underlying market or XBRL valuation inputs."
    )]
    pub as_of: Option<String>,
    #[schemars(
        description = "Upstream sources contributing to valuation figures (e.g. 'sec_xbrl', 'finnhub')."
    )]
    pub sources: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Categorical hygiene flag ('high', 'share_class_or_adr_mismatch', 'currency_mismatch', 'negative_book_equity', 'xbrl_implied_mcap_fallback')."
    )]
    pub confidence_flag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Consolidated equity market capitalization (USD).")]
    pub market_cap_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Enterprise value: Market Cap + Total Debt + Preferred Stock + Minority Interest - Unrestricted Cash & ST Investments (USD)."
    )]
    pub enterprise_value_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Trailing 12-month Price / Earnings multiple (null when TTM earnings <= 0 or missing)."
    )]
    pub pe_ttm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "5-year historical median P/E from Finnhub series (null when < 4 historical points)."
    )]
    pub pe_ttm_5y_median: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Guarded 5-year empirical percentile (0..100) of current P/E vs historical series."
    )]
    pub pe_ttm_5y_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Forward P/E consensus multiple when populated by Finnhub free metrics; null otherwise."
    )]
    pub forward_pe: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Price / Book multiple (null when stockholders' equity <= 0).")]
    pub pb: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "5-year historical median P/B from Finnhub series.")]
    pub pb_5y_median: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Guarded 5-year empirical percentile (0..100) of Finnhub current P/B vs Finnhub historical series (may differ from XBRL-derived pb)."
    )]
    pub pb_5y_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Enterprise Value / TTM GAAP EBITDA (null for financial/REIT sectors or non-positive EBITDA)."
    )]
    pub ev_ebitda: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "5-year historical median EV/EBITDA when available.")]
    pub ev_ebitda_5y_median: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Guarded 5-year empirical percentile (0..100) of Finnhub current EV/EBITDA vs Finnhub historical series (may differ from XBRL-derived ev_ebitda)."
    )]
    pub ev_ebitda_5y_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Trailing 12-month Free Cash Flow Yield: (TTM OCF - |TTM CapEx|) / Market Cap (%)."
    )]
    pub fcf_yield_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Trailing 12-month GAAP operating margin (%).")]
    pub operating_margin_ttm_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Net cash (Cash & ST Investments minus Total Debt) as % of Market Cap (negative = net debt)."
    )]
    pub net_cash_pct_mcap: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Trailing 12-month gross share repurchases as % of Market Cap (%).")]
    pub gross_buyback_yield_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Year-over-year percentage change in SEC XBRL diluted share count (negative = net share shrinkage)."
    )]
    pub net_diluted_share_chg_yoy_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "52-week price high (USD) from Finnhub basic financials.")]
    pub week_52_high_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "52-week price low (USD) from Finnhub basic financials.")]
    pub week_52_low_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Explicit EV balance-sheet inputs (market cap, debt, cash, preferred, minority interest, operating leases) from SEC XBRL."
    )]
    pub ev_components: Option<EvComponents>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Computation basis for fcf_yield_pct: 'sec_xbrl' ((OCF - |CapEx|)/Market Cap) or 'finnhub_equity_p_fcf' (100 / equity_p_fcf_ttm)."
    )]
    pub fcf_yield_basis: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(
        description = "Multiples explicitly suppressed by issuer archetype (bank/insurer/REIT), negative book equity, or non-positive earnings/EBITDA."
    )]
    pub suppressed_multiples: Vec<SuppressedMetric>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Historical 5-year P/E percentile band.")]
    pub pe_5y_band: Option<PercentileBand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Historical 5-year P/B percentile band.")]
    pub pb_5y_band: Option<PercentileBand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Historical 5-year EV/EBITDA percentile band.")]
    pub ev_ebitda_5y_band: Option<PercentileBand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Pre-classified semantic tone for FCF yield display.")]
    pub fcf_yield_tone: Option<SignalTone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Pre-classified semantic tone for gross buyback yield display.")]
    pub buyback_yield_tone: Option<SignalTone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Explicit reason when trailing P/E was suppressed (>200x outlier cap or non-positive earnings) rather than absent upstream."
    )]
    pub pe_suppression_reason: Option<PeSuppressionReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Trailing 12-month earnings yield E/P = (TTM Net Income / Market Cap) * 100 (%)."
    )]
    pub earnings_yield_ttm_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Human-readable P/E label when numeric pe_ttm exceeds 200x outlier cap (e.g. '>200x')."
    )]
    pub pe_ttm_display: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Forward NTM earnings yield E/P = (NTM Consensus EPS / Price) * 100 (%)."
    )]
    pub forward_earnings_yield_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Human-readable Forward P/E label when numeric forward_pe exceeds 200x outlier cap (e.g. '>200x')."
    )]
    pub forward_pe_display: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Data provenance backing 5y valuation percentiles: 'pit_sec_xbrl' (local PIT price * XBRL) or 'finnhub'."
    )]
    pub valuation_history_basis: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Explicit null reason when 5y PIT valuation history failed minimum calendar-span/density guards."
    )]
    pub pit_history_null_reason: Option<super::MetricNullReason>,
}

/// Result of point-in-time 5-year valuation multiple history reconstructed from
/// daily split-adjusted closes and SEC XBRL fundamentals filtered by `filed_date <= trade_date`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PitValuationHistory {
    pub pe_5y_median: Option<f64>,
    pub pe_5y_pctl: Option<f64>,
    pub pb_5y_median: Option<f64>,
    pub pb_5y_pctl: Option<f64>,
    pub ev_ebitda_5y_median: Option<f64>,
    pub ev_ebitda_5y_pctl: Option<f64>,
    pub sample_points: usize,
}

fn round_earnings_yield_pct(ep_pct: f64) -> Option<f64> {
    if !ep_pct.is_finite() {
        return None;
    }
    if ep_pct.abs() < 0.1 && ep_pct.abs() > 0.0 {
        Some((ep_pct * 1000.0).round() / 1000.0)
    } else {
        Some(round2(ep_pct))
    }
}

#[derive(Deserialize)]
struct FactMetaFiled {
    #[serde(default)]
    filed: String,
}

fn pit_filed_date(r: &SecXbrlQuarterRecord) -> Option<NaiveDate> {
    let eff = r.effective_filed_date.trim();
    if !eff.is_empty() {
        return NaiveDate::parse_from_str(eff, "%Y-%m-%d").ok();
    }
    r.first_filed_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            r.filed_date
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
}

fn share_fact_filed_date(r: &SecXbrlQuarterRecord, field: &str) -> Option<NaiveDate> {
    if let Some(raw) = r.fact_provenance_json.as_deref()
        && let Ok(map) = serde_json::from_str::<BTreeMap<String, FactMetaFiled>>(raw)
        && let Some(meta) = map.get(field)
        && let Ok(dt) = NaiveDate::parse_from_str(meta.filed.trim(), "%Y-%m-%d")
    {
        return Some(dt);
    }
    r.filed_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let eff = r.effective_filed_date.trim();
            (!eff.is_empty()).then_some(eff)
        })
        .or(r.first_filed_date.as_deref())
        .and_then(|d| NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d").ok())
}

fn split_factor_for_date(prices: &BTreeMap<NaiveDate, (f64, f64)>, dt: NaiveDate) -> f64 {
    prices
        .range(..=dt)
        .next_back()
        .or_else(|| prices.iter().next())
        .map_or(1.0, |(_, (_, sf))| *sf)
}

fn insufficient_pit_history_reason() -> Option<super::MetricNullReason> {
    Some(super::MetricNullReason::InsufficientHistory {
        detail: "5y PIT valuation history requires >= 1260 calendar days and >= 12 quarterly anchors (or >= 750 trading sessions)".to_string(),
    })
}

fn compute_pit_5y_valuation_percentiles_diagnosed(
    prices: &[EquityDailyPriceRecord],
    xbrl_rows: &[SecXbrlQuarterRecord],
    issuer_class: super::IssuerClass,
    cur_earnings_yield: Option<f64>,
    cur_book_yield: Option<f64>,
    cur_ebitda_ev_yield: Option<f64>,
) -> Result<PitValuationHistory, Option<super::MetricNullReason>> {
    if prices.len() < 12 || xbrl_rows.is_empty() {
        return Err(insufficient_pit_history_reason());
    }
    let mut parsed_prices: BTreeMap<NaiveDate, (f64, f64)> = BTreeMap::new();
    for p in prices {
        if !p.close_usd.is_finite() || p.close_usd <= 0.0 {
            continue;
        }
        let sf = if p.split_factor.is_finite() && p.split_factor > 0.0 {
            p.split_factor
        } else {
            1.0
        };
        if let Ok(dt) = NaiveDate::parse_from_str(p.trade_date.trim(), "%Y-%m-%d") {
            parsed_prices.insert(dt, (p.close_usd, sf));
        }
    }
    let Some((&earliest_dt, _)) = parsed_prices.iter().next() else {
        return Err(insufficient_pit_history_reason());
    };
    let Some((&latest_dt, _)) = parsed_prices.iter().next_back() else {
        return Err(insufficient_pit_history_reason());
    };
    if (latest_dt - earliest_dt).num_days() < 1_260 {
        return Err(insufficient_pit_history_reason());
    }
    let window_start = latest_dt - chrono::Duration::days(1_826);
    let mut monthly: BTreeMap<(i32, u32), (NaiveDate, f64)> = BTreeMap::new();
    use chrono::Datelike as _;
    for (dt, (px, _)) in parsed_prices.range(window_start..=latest_dt) {
        monthly.insert((dt.year(), dt.month()), (*dt, *px));
    }
    if monthly.len() < 12 {
        return Err(insufficient_pit_history_reason());
    }

    if xbrl_rows.iter().any(has_xbrl_multi_class_share_ambiguity) {
        return Err(None);
    }
    let mut raw_with_filed: Vec<(NaiveDate, &SecXbrlQuarterRecord)> = xbrl_rows
        .iter()
        .filter_map(|r| pit_filed_date(r).map(|fd| (fd, r)))
        .collect();
    if raw_with_filed.is_empty() {
        return Err(None);
    }
    raw_with_filed.sort_by_key(|(fd, _)| *fd);
    let distinct_quarterly_anchors: std::collections::BTreeSet<&str> = raw_with_filed
        .iter()
        .filter(|(_, r)| r.fiscal_period != "FY")
        .map(|(_, r)| r.period_end.as_str())
        .collect();
    if distinct_quarterly_anchors.len() < 12 && parsed_prices.len() < 750 {
        return Err(insufficient_pit_history_reason());
    }

    let exclude_ev_ebitda = matches!(
        issuer_class,
        super::IssuerClass::BankOrInsurer | super::IssuerClass::Reit
    );

    let mut pe_yields: Vec<(NaiveDate, f64)> = Vec::new();
    let mut pe_pos: Vec<f64> = Vec::new();
    let mut pb_yields: Vec<(NaiveDate, f64)> = Vec::new();
    let mut pb_pos: Vec<f64> = Vec::new();
    let mut ev_yields: Vec<(NaiveDate, f64)> = Vec::new();
    let mut ev_pos: Vec<f64> = Vec::new();
    let mut sample_points = 0_usize;

    let mut cursor = 0_usize;
    let mut pit_raw: Vec<SecXbrlQuarterRecord> = Vec::with_capacity(raw_with_filed.len());
    let mut pit_canonical: Vec<SecXbrlQuarterRecord> = Vec::new();

    for (dt, px) in monthly.values().copied() {
        let prev_cursor = cursor;
        while cursor < raw_with_filed.len() && raw_with_filed[cursor].0 <= dt {
            pit_raw.push(raw_with_filed[cursor].1.clone());
            cursor += 1;
        }
        if cursor == 0 {
            continue;
        }
        if cursor != prev_cursor {
            pit_canonical = canonicalize_xbrl_rows(&pit_raw);
        }
        let mut pit_all: Vec<&SecXbrlQuarterRecord> = pit_canonical.iter().collect();
        if pit_all.is_empty() {
            continue;
        }
        pit_all.sort_by(|a, b| {
            b.period_end
                .cmp(&a.period_end)
                .then_with(|| (b.fiscal_period == "FY").cmp(&(a.fiscal_period == "FY")))
        });
        let latest_ccy = pit_all
            .first()
            .and_then(|r| r.currency.as_deref())
            .unwrap_or("USD");
        if !latest_ccy.eq_ignore_ascii_case("USD") {
            continue;
        }
        let mut pit_q: Vec<&SecXbrlQuarterRecord> = pit_all
            .iter()
            .copied()
            .filter(|r| r.fiscal_period != "FY")
            .collect();
        pit_q.sort_by(|a, b| b.period_end.cmp(&a.period_end));
        let mut pit_a: Vec<&SecXbrlQuarterRecord> = pit_all
            .iter()
            .copied()
            .filter(|r| r.fiscal_period == "FY")
            .collect();
        pit_a.sort_by(|a, b| b.period_end.cmp(&a.period_end));

        let annual_newer = match (pit_a.first(), pit_q.first()) {
            (Some(fy), Some(q)) => fy.period_end > q.period_end,
            (Some(_), None) => true,
            _ => false,
        };
        let share_cands = if annual_newer {
            [pit_a.first().copied(), pit_q.first().copied()]
        } else {
            [pit_q.first().copied(), pit_a.first().copied()]
        };
        let Some((shares, share_field, share_row)) =
            share_cands.into_iter().flatten().find_map(|r| {
                normalized_basic_shares(r)
                    .map(|s| (s, "basic_shares", r))
                    .or_else(|| normalized_diluted_shares(r).map(|s| (s, "diluted_shares", r)))
            })
        else {
            continue;
        };
        let sh_filed = share_fact_filed_date(share_row, share_field).unwrap_or(dt);
        let adj_shares = shares * split_factor_for_date(&parsed_prices, sh_filed);
        let pit_mcap = px * adj_shares;
        if !pit_mcap.is_finite() || pit_mcap <= 0.0 {
            continue;
        }
        sample_points += 1;

        if let Some((ni, _)) = ttm_xbrl_sum_sorted(&pit_q, &pit_a, |r| r.net_income_usd)
            && ni.is_finite()
        {
            pe_yields.push((dt, ni / pit_mcap));
            if ni > 0.0 {
                let m = pit_mcap / ni;
                if m.is_finite() && m > 0.0 && m <= 200.0 {
                    pe_pos.push(m);
                }
            }
        }

        let latest_bs = pit_all.iter().copied().find(|r| {
            r.equity_usd.is_some_and(f64::is_finite)
                || r.total_debt_usd.is_some_and(f64::is_finite)
                || r.cash_st_inv_usd.is_some_and(f64::is_finite)
        });
        if let Some(bs) = latest_bs {
            let pref = bs.preferred_stock_usd.filter(|p| p.is_finite() && *p > 0.0);
            if let Some(eq) = bs.equity_usd.filter(|v| v.is_finite()) {
                // zero-fill: absent preferred stock deducts $0 from book equity
                let common_eq = eq - pref.unwrap_or(0.0);
                pb_yields.push((dt, common_eq / pit_mcap));
                if common_eq > 0.0 {
                    let m = pit_mcap / common_eq;
                    if m.is_finite() && m > 0.0 && m <= 200.0 {
                        pb_pos.push(m);
                    }
                }
            }
            if !exclude_ev_ebitda
                && let (Some(debt), Some(cash)) = (
                    bs.total_debt_usd.filter(|v| v.is_finite()),
                    bs.cash_st_inv_usd.filter(|v| v.is_finite()),
                )
            {
                let min_int = bs.minority_interest_usd.filter(|m| m.is_finite());
                let pit_ev = enterprise_value(pit_mcap, debt, pref, min_int, cash);
                if pit_ev.is_finite()
                    && pit_ev > 0.0
                    && let (Some((op, ow)), Some((da, dw))) = (
                        ttm_xbrl_sum_sorted(&pit_q, &pit_a, |r| r.operating_income_usd),
                        ttm_xbrl_sum_sorted(&pit_q, &pit_a, |r| r.da_usd),
                    )
                    && ow == dw
                {
                    let ebitda = op + da;
                    if ebitda.is_finite() {
                        ev_yields.push((dt, ebitda / pit_ev));
                        if ebitda > 0.0 {
                            let m = pit_ev / ebitda;
                            if m.is_finite() && m > 0.0 && m <= 200.0 {
                                ev_pos.push(m);
                            }
                        }
                    }
                }
            }
        }
    }

    let has_sufficient_span = |yield_pts: &[(NaiveDate, f64)]| -> bool {
        let (Some((first_d, _)), Some((last_d, _))) = (yield_pts.first(), yield_pts.last()) else {
            return false;
        };
        yield_pts.len() >= 12 && (*last_d - *first_d).num_days() >= 1_260
    };
    let summarize_metric = |yield_pts: &[(NaiveDate, f64)],
                            pos_mults: &[f64],
                            cur_y: Option<f64>|
     -> (Option<f64>, Option<f64>) {
        if !has_sufficient_span(yield_pts) {
            return (None, None);
        }
        let ys: Vec<f64> = yield_pts.iter().map(|(_, y)| *y).collect();
        let med = if !pos_mults.is_empty() {
            median(pos_mults).map(round2)
        } else {
            None
        };
        let pctl = cur_y.and_then(|cy| valuation_yield_percentile(&ys, cy));
        (med, pctl)
    };

    let any_sufficient_series = has_sufficient_span(&pe_yields)
        || has_sufficient_span(&pb_yields)
        || has_sufficient_span(&ev_yields);
    let (pe_5y_median, pe_5y_pctl) = summarize_metric(&pe_yields, &pe_pos, cur_earnings_yield);
    let (pb_5y_median, pb_5y_pctl) = summarize_metric(&pb_yields, &pb_pos, cur_book_yield);
    let (ev_ebitda_5y_median, ev_ebitda_5y_pctl) =
        summarize_metric(&ev_yields, &ev_pos, cur_ebitda_ev_yield);

    if pe_5y_median.is_none()
        && pb_5y_median.is_none()
        && ev_ebitda_5y_median.is_none()
        && pe_5y_pctl.is_none()
        && pb_5y_pctl.is_none()
        && ev_ebitda_5y_pctl.is_none()
    {
        return Err(if any_sufficient_series {
            None
        } else {
            insufficient_pit_history_reason()
        });
    }

    Ok(PitValuationHistory {
        pe_5y_median,
        pe_5y_pctl,
        pb_5y_median,
        pb_5y_pctl,
        ev_ebitda_5y_median,
        ev_ebitda_5y_pctl,
        sample_points,
    })
}

/// Computes point-in-time 5-year historical P/E, P/B, and EV/EBITDA medians and
/// yield-ordered cheapness percentiles (`1/multiple`) on a single SEC XBRL + split-adjusted
/// daily close basis with strict zero-lookahead filing-date filtering (`first_filed_date <= trade_date`).
#[must_use]
pub fn compute_pit_5y_valuation_percentiles(
    prices: &[EquityDailyPriceRecord],
    xbrl_rows: &[SecXbrlQuarterRecord],
    issuer_class: super::IssuerClass,
    cur_earnings_yield: Option<f64>,
    cur_book_yield: Option<f64>,
    cur_ebitda_ev_yield: Option<f64>,
) -> Option<PitValuationHistory> {
    compute_pit_5y_valuation_percentiles_diagnosed(
        prices,
        xbrl_rows,
        issuer_class,
        cur_earnings_yield,
        cur_book_yield,
        cur_ebitda_ev_yield,
    )
    .ok()
}

fn tone_missing_or_zero_val(value: Option<f64>) -> SignalTone {
    match value {
        None | Some(0.0) => SignalTone::Muted,
        Some(v) if v < 0.0 => SignalTone::Warning,
        Some(_) => SignalTone::Plain,
    }
}

/// Computes valuation multiples, 5-year historical percentiles/medians, and capital-return metrics
/// combining SEC EDGAR XBRL actuals with Finnhub free `/stock/profile2` & `/stock/metric`.
/// Enterprise value with every component explicit so none can be silently
/// omitted: EV = market cap + total debt + preferred + minority interest - cash.
/// Absent preferred/minority contribute 0 (disclosed via the EV note).
fn enterprise_value(
    market_cap: f64,
    total_debt: f64,
    preferred: Option<f64>,
    minority_interest: Option<f64>,
    cash: f64,
) -> f64 {
    // zero-fill: absent preferred/minority contribute 0 to the EV sum,
    // disclosed via the "includes preferred stock and/or minority interest" note
    market_cap + total_debt + preferred.unwrap_or(0.0) + minority_interest.unwrap_or(0.0) - cash
}

/// Point-in-time filter restricting SEC XBRL rows to filings submitted on or before `as_of_date`,
/// preventing lookahead bias around delayed filings (`NT 10-Q`/`NT 10-K`).
#[must_use]
pub fn as_of_filed_xbrl(
    rows: &[SecXbrlQuarterRecord],
    as_of_date: &str,
) -> Vec<SecXbrlQuarterRecord> {
    let Ok(cutoff) = NaiveDate::parse_from_str(as_of_date.trim(), "%Y-%m-%d") else {
        return Vec::new();
    };
    let filtered: Vec<SecXbrlQuarterRecord> = rows
        .iter()
        .filter(|r| pit_filed_date(r).is_some_and(|filed| filed <= cutoff))
        .cloned()
        .collect();
    canonicalize_xbrl_rows(&filtered)
}

/// Maps a valuation yield (`E/P`, `B/P`, `EBITDA/EV`) continuously in negated-yield space (`-y`)
/// to a richness percentile (`0 = cheapest/highest yield`, `100 = most expensive/most negative yield`).
#[must_use]
pub fn valuation_yield_percentile(historical_yields: &[f64], current_yield: f64) -> Option<f64> {
    if !current_yield.is_finite() {
        return None;
    }
    let neg_hist: Vec<f64> = historical_yields
        .iter()
        .copied()
        .filter(|y| y.is_finite())
        .map(|y| -y)
        .collect();
    empirical_percentile(&neg_hist, -current_yield).map(|p| round2(p.clamp(0.0, 100.0)))
}

fn all_quarterly_desc(canonical: &[SecXbrlQuarterRecord]) -> Vec<&SecXbrlQuarterRecord> {
    let mut quarterly: Vec<&SecXbrlQuarterRecord> = canonical
        .iter()
        .filter(|r| r.fiscal_period != "FY")
        .collect();
    quarterly.sort_by(|a, b| b.period_end.cmp(&a.period_end));
    quarterly
}

pub(crate) fn ttm_xbrl_sum(
    xbrl_rows: &[SecXbrlQuarterRecord],
    extract: fn(&SecXbrlQuarterRecord) -> Option<f64>,
) -> Option<(f64, String)> {
    let canonical = canonicalize_xbrl_rows(xbrl_rows);
    let quarterly = all_quarterly_desc(&canonical);
    let mut annual: Vec<&SecXbrlQuarterRecord> = canonical
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .collect();
    annual.sort_by(|a, b| b.period_end.cmp(&a.period_end));
    ttm_xbrl_sum_sorted(&quarterly, &annual, extract)
}

fn ttm_xbrl_sum_sorted(
    quarterly: &[&SecXbrlQuarterRecord],
    annual: &[&SecXbrlQuarterRecord],
    extract: fn(&SecXbrlQuarterRecord) -> Option<f64>,
) -> Option<(f64, String)> {
    let latest_fy = annual.first().copied();
    let latest_quarter = quarterly.first().copied();
    let prefer_fy = match (latest_fy, latest_quarter) {
        (Some(fy), Some(q)) => {
            fy.period_end > q.period_end
                || (fy.period_end == q.period_end && q.fiscal_period != "Q4")
        }
        (Some(_), None) => true,
        _ => false,
    };
    if prefer_fy {
        return latest_fy.and_then(|fy| {
            extract(fy)
                .filter(|v| v.is_finite())
                .map(|v| (v, fy.period_end.clone()))
        });
    }

    let four: Vec<&SecXbrlQuarterRecord> = quarterly.iter().take(4).copied().collect();
    let consecutive = four.len() == 4
        && four.windows(2).all(|pair| {
            match (
                NaiveDate::parse_from_str(&pair[0].period_end, "%Y-%m-%d"),
                NaiveDate::parse_from_str(&pair[1].period_end, "%Y-%m-%d"),
            ) {
                (Ok(newer), Ok(older)) => (60..=125).contains(&(newer - older).num_days()),
                _ => false,
            }
        })
        && match (
            NaiveDate::parse_from_str(&four[0].period_end, "%Y-%m-%d"),
            NaiveDate::parse_from_str(&four[3].period_end, "%Y-%m-%d"),
        ) {
            // Four consecutive quarter-ends span three quarter gaps (~273 days;
            // 240..=305 tolerates 52/53-week fiscal calendars).
            (Ok(newest), Ok(oldest)) => (240..=305).contains(&(newest - oldest).num_days()),
            _ => false,
        };
    if consecutive {
        let vals: Vec<f64> = four
            .iter()
            .filter_map(|r| extract(r).filter(|v| v.is_finite()))
            .collect();
        if vals.len() == 4 {
            let sum: f64 = vals.iter().sum();
            if sum.is_finite() {
                return Some((sum, four[0].period_end.clone()));
            }
        }
    }

    let fy_is_recent = match (latest_fy, latest_quarter) {
        (Some(fy), Some(q)) => match (
            NaiveDate::parse_from_str(&fy.period_end, "%Y-%m-%d"),
            NaiveDate::parse_from_str(&q.period_end, "%Y-%m-%d"),
        ) {
            (Ok(fy_date), Ok(q_date)) => (q_date - fy_date).num_days() <= 400,
            _ => false,
        },
        (Some(_), None) => true,
        _ => false,
    };
    if fy_is_recent {
        latest_fy.and_then(|fy| {
            extract(fy)
                .filter(|v| v.is_finite())
                .map(|v| (v, fy.period_end.clone()))
        })
    } else {
        None
    }
}

pub fn compute_valuation_stats(
    quote: Option<&MarketQuoteRecord>,
    val_cache: Option<&CompanyValuationRecord>,
    xbrl_rows: &[SecXbrlQuarterRecord],
) -> ValuationStats {
    compute_valuation_stats_with_earnings(
        quote,
        val_cache,
        xbrl_rows,
        super::IssuerClass::GeneralCorporate,
        &[],
    )
}

pub fn compute_valuation_stats_for_issuer(
    quote: Option<&MarketQuoteRecord>,
    val_cache: Option<&CompanyValuationRecord>,
    xbrl_rows: &[SecXbrlQuarterRecord],
    issuer_class: super::IssuerClass,
) -> ValuationStats {
    compute_valuation_stats_with_earnings(quote, val_cache, xbrl_rows, issuer_class, &[])
}

pub fn compute_valuation_stats_with_earnings(
    quote: Option<&MarketQuoteRecord>,
    val_cache: Option<&CompanyValuationRecord>,
    xbrl_rows: &[SecXbrlQuarterRecord],
    issuer_class: super::IssuerClass,
    earnings_records: &[EarningsRecord],
) -> ValuationStats {
    compute_valuation_stats_with_history(
        quote,
        val_cache,
        xbrl_rows,
        issuer_class,
        earnings_records,
        &[],
    )
}

pub fn compute_valuation_stats_with_history(
    quote: Option<&MarketQuoteRecord>,
    val_cache: Option<&CompanyValuationRecord>,
    xbrl_rows: &[SecXbrlQuarterRecord],
    issuer_class: super::IssuerClass,
    earnings_records: &[EarningsRecord],
    daily_prices: &[EquityDailyPriceRecord],
) -> ValuationStats {
    if quote.is_none() && val_cache.is_none() && xbrl_rows.is_empty() {
        return ValuationStats {
            status: MetricStatus::Missing,
            reason: Some("no quote, SEC XBRL, or Finnhub valuation metrics cached".to_string()),
            as_of: None,
            sources: Vec::new(),
            confidence_flag: None,
            market_cap_usd: None,
            enterprise_value_usd: None,
            pe_ttm: None,
            pe_ttm_5y_median: None,
            pe_ttm_5y_pctl: None,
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
            fcf_yield_tone: Some(SignalTone::Muted),
            buyback_yield_tone: Some(SignalTone::Muted),
            pe_suppression_reason: None,
            earnings_yield_ttm_pct: None,
            pe_ttm_display: None,
            forward_earnings_yield_pct: None,
            forward_pe_display: None,
            valuation_history_basis: None,
            pit_history_null_reason: None,
        };
    }

    let raw_xbrl_rows = xbrl_rows;
    let canonical_xbrl = canonicalize_xbrl_rows(xbrl_rows);
    let xbrl_rows = canonical_xbrl.as_slice();
    let mut sources: Vec<String> = Vec::new();
    if !xbrl_rows.is_empty() {
        sources.push("sec_xbrl".to_string());
    }
    if val_cache.is_some() {
        sources.push("finnhub".to_string());
    }

    let quarterly = all_quarterly_desc(xbrl_rows);
    let mut annual: Vec<&SecXbrlQuarterRecord> = xbrl_rows
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .collect();
    annual.sort_by(|a, b| b.period_end.cmp(&a.period_end));

    // Order all XBRL periods strictly by most recent `period_end` (preferring quarterly on ties)
    // so a newer 10-K FY balance sheet / share count is never shadowed by an older 10-Q.
    let mut all_by_recency: Vec<&SecXbrlQuarterRecord> = xbrl_rows.iter().collect();
    all_by_recency.sort_by(|a, b| {
        b.period_end
            .cmp(&a.period_end)
            .then_with(|| (a.fiscal_period == "FY").cmp(&(b.fiscal_period == "FY")))
    });

    let latest_q = all_by_recency.first().copied();
    let xbrl_ccy = latest_q
        .and_then(|q| q.currency.as_deref())
        .unwrap_or("USD")
        .to_uppercase();
    let is_currency_mismatch = xbrl_ccy != "USD";

    let ttm_sum = |extract: fn(&SecXbrlQuarterRecord) -> Option<f64>| -> Option<(f64, String)> {
        ttm_xbrl_sum_sorted(&quarterly, &annual, extract)
    };

    let ttm_rev = ttm_sum(|r| r.revenue_usd);
    let ttm_opinc = ttm_sum(|r| r.operating_income_usd);
    let ttm_da = ttm_sum(|r| r.da_usd);
    let ttm_ni = ttm_sum(|r| r.net_income_usd).map(|(v, _)| v);
    let ttm_ocf = ttm_sum(|r| r.ocf_usd);
    let ttm_capex = ttm_sum(|r| r.capex_usd);
    let ttm_buybacks = ttm_sum(|r| r.buybacks_usd.map(f64::abs)).map(|(v, _)| v);
    let ttm_fcf = match (&ttm_ocf, &ttm_capex) {
        (Some((ocf, ow)), Some((capex, cw))) if ow == cw => Some(ocf - capex.abs()),
        _ => None,
    };

    let latest_bs = all_by_recency
        .iter()
        .find(|r| {
            r.cash_st_inv_usd.is_some_and(f64::is_finite)
                || r.total_debt_usd.is_some_and(f64::is_finite)
                || r.equity_usd.is_some_and(f64::is_finite)
        })
        .copied();
    let cash_st = latest_bs.and_then(|b| b.cash_st_inv_usd.filter(|v| v.is_finite()));
    let total_debt = latest_bs.and_then(|b| b.total_debt_usd.filter(|v| v.is_finite()));
    let equity = latest_bs.and_then(|b| b.equity_usd.filter(|v| v.is_finite()));
    let annual_newer_than_quarterly = match (annual.first(), quarterly.first()) {
        (Some(fy), Some(q)) => fy.period_end > q.period_end,
        (Some(_), None) => true,
        _ => false,
    };
    let latest_share_candidates = if annual_newer_than_quarterly {
        [annual.first().copied(), quarterly.first().copied()]
    } else {
        [quarterly.first().copied(), annual.first().copied()]
    };
    let latest_share_row = latest_share_candidates
        .into_iter()
        .flatten()
        .find(|r| normalized_basic_shares(r).is_some() || normalized_diluted_shares(r).is_some());
    let split_map = super::forensics::build_split_factor_map(daily_prices);
    let xbrl_basic_shares = latest_share_row.and_then(|r| {
        normalized_basic_shares(r)
            .map(|sh| super::forensics::split_adjusted_shares(r, "basic_shares", sh, &split_map))
    });
    let xbrl_diluted_shares = latest_share_row.and_then(|r| {
        normalized_diluted_shares(r)
            .map(|sh| super::forensics::split_adjusted_shares(r, "diluted_shares", sh, &split_map))
    });

    let mut confidence_flag: Option<String> = None;
    let mut notes: Vec<String> = Vec::new();
    let mut suppressed_multiples: Vec<SuppressedMetric> = Vec::new();

    // YoY diluted share count reduction/dilution %: prefer whichever latest period (Q vs FY) is newer,
    // aligning as-filed shares using split factors before fallback split-jump guard.
    let mut split_suppressed_yoy = false;
    let calc_yoy = |rows: &[&SecXbrlQuarterRecord]| -> (Option<f64>, bool) {
        let Some(cur) = rows.first().copied() else {
            return (None, false);
        };
        let Some(cur_raw) = normalized_diluted_shares(cur) else {
            return (None, false);
        };
        let Some(prior) = find_prior_year_period(cur, rows.iter().skip(1).copied()) else {
            return (None, false);
        };
        let Some(prev_raw) = normalized_diluted_shares(prior) else {
            return (None, false);
        };
        let cur_sh =
            super::forensics::split_adjusted_shares(cur, "diluted_shares", cur_raw, &split_map);
        let prev_sh =
            super::forensics::split_adjusted_shares(prior, "diluted_shares", prev_raw, &split_map);
        if is_unadjusted_split_jump(cur_sh, prev_sh) {
            return (None, true);
        }
        (Some(round2(((cur_sh - prev_sh) / prev_sh) * 100.0)), false)
    };
    let (net_diluted_share_chg_yoy_pct, yoy_split) = if annual_newer_than_quarterly {
        let (v, s) = calc_yoy(&annual);
        if v.is_some() || s {
            (v, s)
        } else {
            calc_yoy(&quarterly)
        }
    } else {
        let (v, s) = calc_yoy(&quarterly);
        if v.is_some() || s {
            (v, s)
        } else {
            calc_yoy(&annual)
        }
    };
    if yoy_split {
        split_suppressed_yoy = true;
    }
    if split_suppressed_yoy {
        notes.push(
            "unadjusted split jump detected in diluted shares; YoY share change suppressed"
                .to_string(),
        );
    }

    let vendor_currency_usd = val_cache
        .and_then(|v| v.currency.as_deref())
        .is_none_or(|c| c.eq_ignore_ascii_case("USD"));
    let finnhub_mcap = if vendor_currency_usd {
        val_cache
            .and_then(|v| v.market_cap_usd)
            .filter(|v| v.is_finite() && *v > 0.0)
    } else {
        None
    };
    let vendor_shares = if vendor_currency_usd {
        val_cache
            .and_then(|v| v.shares_outstanding)
            .filter(|v| v.is_finite() && *v > 0.0)
    } else {
        None
    };

    let live_px = quote
        .map(|q| q.price)
        .filter(|px| px.is_finite() && *px > 0.0);
    let vendor_ref_px = quote
        .and_then(|q| q.prev_close)
        .filter(|p| p.is_finite() && *p > 0.0)
        .or(live_px);
    let vendor_implied_shares = finnhub_mcap
        .zip(vendor_ref_px)
        .map(|(fm, rp)| fm / rp)
        .filter(|v| v.is_finite() && *v > 0.0);
    let xbrl_shares_for_check = match (
        xbrl_basic_shares,
        xbrl_diluted_shares,
        vendor_implied_shares,
    ) {
        (Some(b), Some(d), Some(vim))
            if ((b / vim) - 1.0).abs() > XBRL_VS_VENDOR_MCAP_TOLERANCE
                && ((d / vim) - 1.0).abs() <= XBRL_VS_VENDOR_MCAP_TOLERANCE =>
        {
            Some(d)
        }
        _ => xbrl_basic_shares.or(xbrl_diluted_shares),
    };
    let per_share_alignment =
        detect_share_class_alignment(quote, val_cache, xbrl_rows, daily_prices);
    let diluted_matches_vendor = match (xbrl_diluted_shares, vendor_implied_shares) {
        (Some(d), Some(vim)) => ((d / vim) - 1.0).abs() <= XBRL_VS_VENDOR_MCAP_TOLERANCE,
        _ => false,
    };
    let xbrl_multi_class = latest_share_candidates
        .into_iter()
        .flatten()
        .any(has_xbrl_multi_class_share_ambiguity)
        && !diluted_matches_vendor;

    let mut share_class_mismatch = per_share_alignment.is_mismatched() || xbrl_multi_class;
    if per_share_alignment.is_mismatched()
        && let Some(reason) = per_share_alignment.reason()
    {
        confidence_flag = Some("share_class_or_adr_mismatch".to_string());
        notes.push(reason);
    }
    if xbrl_multi_class {
        if confidence_flag.is_none() {
            confidence_flag = Some("share_class_or_adr_mismatch".to_string());
        }
        notes.push(
            "SEC XBRL reports multiple share classes in the same filing; refusing cross-class price*XBRL_shares product".to_string(),
        );
    }
    let expected_fm_at_live_px = match (finnhub_mcap, live_px, vendor_ref_px) {
        (Some(fm), Some(px), Some(rp)) if rp > 0.0 => Some(fm * (px / rp)),
        (Some(fm), _, _) => Some(fm),
        _ => None,
    };
    if !per_share_alignment.is_mismatched()
        && let (Some(efm), Some(px), Some(xsh)) =
            (expected_fm_at_live_px, live_px, xbrl_shares_for_check)
    {
        let xbrl_implied = px * xsh;
        if ((xbrl_implied / efm) - 1.0).abs() > XBRL_VS_VENDOR_MCAP_TOLERANCE {
            share_class_mismatch = true;
            if confidence_flag.is_none() {
                confidence_flag = Some("share_class_or_adr_mismatch".to_string());
            }
            notes.push(
                "price*XBRL_shares diverges >15% from consolidated market cap (multi-class or ADR); refusing cross-class multiplication".to_string(),
            );
        }
    }

    if is_currency_mismatch {
        confidence_flag = Some("currency_mismatch".to_string());
        notes.push(format!(
            "SEC XBRL reports in {xbrl_ccy} (non-USD); suppressing raw USD/FX ratio division and deferring to Finnhub normalized multiples"
        ));
    }

    let (market_cap_usd, mcap_drift_scale) = resolve_market_cap(
        live_px,
        vendor_ref_px,
        finnhub_mcap,
        vendor_shares,
        xbrl_shares_for_check,
        xbrl_basic_shares,
        xbrl_diluted_shares,
        per_share_alignment,
        is_currency_mismatch,
        &mut share_class_mismatch,
        &mut confidence_flag,
        &mut notes,
    );

    let is_bank_or_insurer = issuer_class == super::IssuerClass::BankOrInsurer
        || (issuer_class == super::IssuerClass::GeneralCorporate
            && val_cache
                .and_then(|v| v.finnhub_industry.as_deref())
                .is_some_and(|ind| {
                    let l = ind.to_lowercase();
                    // Bare "financial" also matches fintech/financial-data services
                    // (SIC GeneralCorporate); only bank/insurance labels suppress.
                    l.contains("bank") || l.contains("insurance")
                }));
    let is_reit = issuer_class == super::IssuerClass::Reit
        || (issuer_class == super::IssuerClass::GeneralCorporate
            && val_cache
                .and_then(|v| v.finnhub_industry.as_deref())
                .is_some_and(|ind| ind.to_lowercase().contains("reit")));
    let is_financial_sector = is_bank_or_insurer || is_reit;

    let missing_debt_for_ev = !is_bank_or_insurer
        && !is_currency_mismatch
        && market_cap_usd.is_some()
        && cash_st.is_some()
        && total_debt.is_none();
    if missing_debt_for_ev {
        notes.push(
            "total debt unavailable in SEC XBRL; enterprise value and net cash omitted".to_string(),
        );
    }

    let preferred_stock = latest_bs.and_then(|b| b.preferred_stock_usd.filter(|v| v.is_finite()));
    let minority_interest =
        latest_bs.and_then(|b| b.minority_interest_usd.filter(|v| v.is_finite()));
    let operating_lease_liability =
        latest_bs.and_then(|b| b.operating_lease_liability_usd.filter(|v| v.is_finite()));
    let ev_components = if market_cap_usd.is_some()
        || total_debt.is_some()
        || cash_st.is_some()
        || preferred_stock.is_some()
        || minority_interest.is_some()
        || operating_lease_liability.is_some()
    {
        Some(EvComponents {
            market_cap_usd: market_cap_usd.map(round2),
            total_debt_usd: total_debt.map(round2),
            cash_st_inv_usd: cash_st.map(round2),
            preferred_stock_usd: preferred_stock.map(round2),
            minority_interest_usd: minority_interest.map(round2),
            operating_lease_liability_usd: operating_lease_liability.map(round2),
        })
    } else {
        None
    };

    let enterprise_value_usd = if !is_bank_or_insurer && !is_currency_mismatch {
        match (market_cap_usd, total_debt, cash_st) {
            (Some(mc), Some(debt), Some(cash)) => Some(round2(enterprise_value(
                mc,
                debt,
                preferred_stock,
                minority_interest,
                cash,
            ))),
            _ => None,
        }
    } else {
        None
    };
    if enterprise_value_usd.is_some()
        && (preferred_stock.is_some_and(|p| p.abs() > 0.0)
            || minority_interest.is_some_and(|m| m.abs() > 0.0))
    {
        notes
            .push("enterprise value includes preferred stock and/or minority interest".to_string());
    }

    // Multiples: prefer Finnhub normalized when available or non-USD, else compute entity-level from XBRL
    let non_pos_xbrl_ni = !is_currency_mismatch && ttm_ni.is_some_and(|ni| ni <= 0.0);
    let xbrl_pe = if !is_currency_mismatch {
        match (market_cap_usd, ttm_ni) {
            (Some(mc), Some(ni)) if ni.is_finite() && ni > 0.0 => {
                let pe = mc / ni;
                (pe.is_finite() && pe > 0.0).then(|| round2(pe))
            }
            _ => None,
        }
    } else {
        None
    };
    let finnhub_pe_raw = val_cache
        .and_then(|v| v.pe_ttm)
        .filter(|v| v.is_finite() && *v > 0.0);
    // zero-fill: unit scale 1.0 when Finnhub/XBRL market cap is aligned (or missing)
    let finnhub_pe_scaled_unclamped = finnhub_pe_raw
        .map(|v| v * mcap_drift_scale.unwrap_or(1.0))
        .filter(|v| v.is_finite() && *v > 0.0);
    let finnhub_pe_scaled = finnhub_pe_scaled_unclamped.map(round2);
    let mut pe_suppression_reason = None;
    let pe_ttm = if non_pos_xbrl_ni {
        notes.push("non-positive TTM net income in SEC XBRL; P/E nulled".to_string());
        suppressed_multiples.push(SuppressedMetric {
            metric: "pe_ttm".to_string(),
            reason: "non-positive TTM net income in SEC XBRL".to_string(),
        });
        pe_suppression_reason = Some(PeSuppressionReason::NonPositiveEarnings);
        None
    } else {
        xbrl_pe.or(finnhub_pe_scaled)
    };
    let current_earnings_yield = if !is_currency_mismatch {
        match (market_cap_usd, ttm_ni) {
            (Some(mc), Some(ni)) if mc > 0.0 && ni.is_finite() => Some(ni / mc),
            _ => finnhub_pe_scaled_unclamped.map(|p| 1.0 / p),
        }
    } else {
        finnhub_pe_scaled_unclamped.map(|p| 1.0 / p)
    };
    let earnings_yield_ttm_pct =
        current_earnings_yield.and_then(|y| round_earnings_yield_pct(y * 100.0));
    let pe_ttm_display = pe_ttm.filter(|&p| p > 200.0).map(|_| ">200x".to_string());
    if is_reit && pe_ttm.is_some() {
        notes.push(
            "REIT GAAP P/E is distorted by real-estate D&A; evaluate alongside FFO/AFFO"
                .to_string(),
        );
    }

    let (forward_pe, forward_earnings_yield_pct, forward_pe_display) = resolve_forward_pe(
        live_px,
        val_cache.and_then(|v| v.forward_pe),
        mcap_drift_scale,
        earnings_records,
        per_share_alignment,
        share_class_mismatch,
        &mut notes,
        &mut suppressed_multiples,
    );

    let finnhub_pb_raw = val_cache
        .and_then(|v| v.pb_annual)
        .filter(|v| v.is_finite() && *v > 0.0);
    // zero-fill: unit scale 1.0 when Finnhub/XBRL market cap is aligned (or missing)
    let finnhub_pb_scaled = finnhub_pb_raw
        .map(|v| v * mcap_drift_scale.unwrap_or(1.0))
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= 200.0)
        .map(round2);
    let mut pb = None;
    let mut has_negative_book_equity = false;
    let mut xbrl_pb_extreme = false;
    if !is_currency_mismatch && let Some(eq) = equity {
        // zero-fill: absent/non-positive preferred stock contributes $0 deduction from book equity
        let common_equity = eq - preferred_stock.filter(|p| *p > 0.0).unwrap_or(0.0);
        if common_equity <= 0.0 {
            has_negative_book_equity = true;
            if confidence_flag.is_none() {
                confidence_flag = Some("negative_book_equity".to_string());
            }
            notes.push("negative common book equity; P/B nulled".to_string());
            suppressed_multiples.push(SuppressedMetric {
                metric: "pb".to_string(),
                reason: "negative common book equity".to_string(),
            });
        } else if let Some(mc) = market_cap_usd {
            let multiple = mc / common_equity;
            if multiple.is_finite() && multiple > 200.0 {
                xbrl_pb_extreme = true;
            } else if multiple.is_finite() && multiple > 0.0 {
                pb = Some(round2(multiple));
            }
        }
    }
    if pb.is_none() && !has_negative_book_equity && !xbrl_pb_extreme {
        pb = finnhub_pb_scaled;
    }

    let finnhub_ev_ebitda = val_cache
        .and_then(|v| v.ev_to_ebitda_ttm)
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= 200.0)
        .map(round2);
    let xbrl_ebitda = match (&ttm_opinc, &ttm_da) {
        (Some((op, ow)), Some((da, dw))) if ow == dw => Some(op + da),
        _ => None,
    };
    let non_pos_xbrl_ev_ebitda = !is_currency_mismatch
        && (enterprise_value_usd.is_some_and(|ev| ev <= 0.0)
            || xbrl_ebitda.is_some_and(|eb| eb <= 0.0));
    let ev_ebitda = if is_financial_sector {
        notes.push("financial/REIT sector excluded from EV/EBITDA".to_string());
        suppressed_multiples.push(SuppressedMetric {
            metric: "ev_ebitda".to_string(),
            reason: "financial/REIT sector excluded from EV/EBITDA".to_string(),
        });
        None
    } else if non_pos_xbrl_ev_ebitda {
        notes.push("non-positive EV or EBITDA in SEC XBRL; EV/EBITDA nulled".to_string());
        suppressed_multiples.push(SuppressedMetric {
            metric: "ev_ebitda".to_string(),
            reason: "non-positive EV or EBITDA in SEC XBRL".to_string(),
        });
        None
    } else if missing_debt_for_ev {
        suppressed_multiples.push(SuppressedMetric {
            metric: "ev_ebitda".to_string(),
            reason: "enterprise value unavailable (total debt missing in SEC XBRL)".to_string(),
        });
        None
    } else {
        let mut xbrl_ev_extreme = false;
        let xbrl_ev_ebitda = if !is_currency_mismatch {
            match (enterprise_value_usd, xbrl_ebitda) {
                (Some(ev), Some(eb)) if ev > 0.0 && eb > 0.0 => {
                    let multiple = ev / eb;
                    if multiple.is_finite() && multiple > 200.0 {
                        xbrl_ev_extreme = true;
                        None
                    } else if multiple.is_finite() && multiple > 0.0 {
                        Some(round2(multiple))
                    } else {
                        None
                    }
                }
                _ => None,
            }
        } else {
            None
        };
        if xbrl_ev_extreme {
            None
        } else {
            xbrl_ev_ebitda.or(finnhub_ev_ebitda)
        }
    };

    let (fcf_yield_pct, fcf_yield_basis) = if is_financial_sector {
        suppressed_multiples.push(SuppressedMetric {
            metric: "fcf_yield_pct".to_string(),
            reason: "financial/REIT sector excluded from FCF yield".to_string(),
        });
        (None, None)
    } else if !is_currency_mismatch {
        match (ttm_fcf, market_cap_usd) {
            (Some(fcf), Some(mc)) if fcf.is_finite() && mc > 0.0 => (
                Some(round2((fcf / mc) * 100.0)),
                Some("sec_xbrl".to_string()),
            ),
            _ => match val_cache
                .and_then(|v| v.equity_p_fcf_ttm)
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(|mult| round2(100.0 / mult))
            {
                Some(y) => (Some(y), Some("finnhub_equity_p_fcf".to_string())),
                None => (None, None),
            },
        }
    } else {
        match val_cache
            .and_then(|v| v.equity_p_fcf_ttm)
            .filter(|v| v.is_finite() && *v > 0.0)
            .map(|mult| round2(100.0 / mult))
        {
            Some(y) => (Some(y), Some("finnhub_equity_p_fcf".to_string())),
            None => (None, None),
        }
    };

    let operating_margin_ttm_pct = match (&ttm_opinc, &ttm_rev) {
        (Some((op, ow)), Some((rev, rw)))
            if ow == rw && op.is_finite() && rev.is_finite() && *rev > 0.0 =>
        {
            Some(round2((op / rev) * 100.0))
        }
        _ => val_cache
            .and_then(|v| v.operating_margin_ttm_pct.filter(|m| m.is_finite()))
            .map(round2),
    };

    let net_cash_pct_mcap = if !is_bank_or_insurer && !is_currency_mismatch {
        match (cash_st, total_debt, market_cap_usd) {
            (Some(cash), Some(debt), Some(mc)) if mc > 0.0 => {
                Some(round2(((cash - debt) / mc) * 100.0))
            }
            _ => None,
        }
    } else {
        None
    };

    let gross_buyback_yield_pct = if !is_currency_mismatch {
        match (ttm_buybacks, market_cap_usd) {
            (Some(bb), Some(mc)) if bb.is_finite() && mc > 0.0 && bb >= 0.0 => {
                Some(round2((bb / mc) * 100.0))
            }
            _ => None,
        }
    } else {
        None
    };

    // 5-year historical medians & percentiles from Finnhub series (guarded by >= 4 points)
    let series: FinnhubMetricSeries = match val_cache.and_then(|v| v.series_json.as_deref()) {
        Some(s) => match serde_json::from_str::<FinnhubMetricSeries>(s) {
            Ok(parsed) => parsed,
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "failed to deserialize cached valuation series_json"
                );
                notes.push(
                    "cached valuation series_json malformed; 5y percentiles unavailable"
                        .to_string(),
                );
                FinnhubMetricSeries::default()
            }
        },
        None => FinnhubMetricSeries::default(),
    };

    let xbrl_earnings_yield_for_pit = if !is_currency_mismatch && !non_pos_xbrl_ni {
        match (market_cap_usd, ttm_ni) {
            (Some(mc), Some(ni)) if mc > 0.0 && ni.is_finite() && ni > 0.0 => Some(ni / mc),
            _ => None,
        }
    } else {
        None
    };
    let xbrl_book_yield_for_pit = if !is_currency_mismatch && !has_negative_book_equity {
        match (equity, market_cap_usd) {
            (Some(eq), Some(mc)) if mc > 0.0 && eq.is_finite() => {
                // zero-fill: absent preferred stock contributes $0 deduction from book equity
                let ce = eq - preferred_stock.filter(|p| *p > 0.0).unwrap_or(0.0);
                (ce.is_finite() && ce > 0.0).then_some(ce / mc)
            }
            _ => None,
        }
    } else {
        None
    };
    let xbrl_ebitda_ev_yield_for_pit = if is_financial_sector
        || missing_debt_for_ev
        || non_pos_xbrl_ev_ebitda
        || is_currency_mismatch
    {
        None
    } else {
        match (xbrl_ebitda, enterprise_value_usd) {
            (Some(eb), Some(ev)) if ev > 0.0 && eb.is_finite() && eb > 0.0 => Some(eb / ev),
            _ => None,
        }
    };
    let (pit_history, pit_diag_reason) = if !daily_prices.is_empty()
        && !xbrl_rows.is_empty()
        && !share_class_mismatch
        && !is_currency_mismatch
    {
        match compute_pit_5y_valuation_percentiles_diagnosed(
            daily_prices,
            raw_xbrl_rows,
            issuer_class,
            xbrl_earnings_yield_for_pit,
            xbrl_book_yield_for_pit,
            xbrl_ebitda_ev_yield_for_pit,
        ) {
            Ok(h) => (Some(h), None),
            Err(r) => (None, r),
        }
    } else {
        (None, None)
    };

    let pe_for_series = pe_ttm;
    let (pe_ttm_5y_median, pe_ttm_5y_pctl, pe_from_pit) = if let Some((pm, pp)) =
        pit_history.as_ref().and_then(|h| {
            h.pe_5y_pctl
                .or(h.pe_5y_median)
                .map(|_| (h.pe_5y_median, h.pe_5y_pctl))
        }) {
        (pm, pp, true)
    } else {
        let (m, p) = compute_series_5y_stats_single_basis(
            "P/E",
            &series.pe,
            pe_for_series.filter(|_| !non_pos_xbrl_ni),
            finnhub_pe_scaled_unclamped,
            &mut notes,
        );
        (m, p, false)
    };
    let (pb_5y_median, pb_5y_pctl, pb_from_pit) = if let Some((pm, pp)) =
        pit_history.as_ref().and_then(|h| {
            h.pb_5y_pctl
                .or(h.pb_5y_median)
                .map(|_| (h.pb_5y_median, h.pb_5y_pctl))
        }) {
        (pm, pp, true)
    } else {
        let (m, p) = compute_series_5y_stats_single_basis(
            "P/B",
            &series.pb,
            pb.filter(|_| !has_negative_book_equity),
            finnhub_pb_scaled,
            &mut notes,
        );
        (m, p, false)
    };
    let (ev_ebitda_5y_median, ev_ebitda_5y_pctl, ev_from_pit) =
        if is_financial_sector || missing_debt_for_ev {
            (None, None, false)
        } else if let Some((em, ep)) = pit_history.as_ref().and_then(|h| {
            h.ev_ebitda_5y_pctl
                .or(h.ev_ebitda_5y_median)
                .map(|_| (h.ev_ebitda_5y_median, h.ev_ebitda_5y_pctl))
        }) {
            (em, ep, true)
        } else {
            let (m, p) = compute_series_5y_stats_single_basis(
                "EV/EBITDA",
                &series.ev_ebitda,
                ev_ebitda.filter(|_| !non_pos_xbrl_ev_ebitda),
                finnhub_ev_ebitda,
                &mut notes,
            );
            (m, p, false)
        };
    let valuation_history_basis = if pe_from_pit || pb_from_pit || ev_from_pit {
        Some("pit_sec_xbrl".to_string())
    } else if pe_ttm_5y_pctl.is_some()
        || pb_5y_pctl.is_some()
        || ev_ebitda_5y_pctl.is_some()
        || pe_ttm_5y_median.is_some()
        || pb_5y_median.is_some()
        || ev_ebitda_5y_median.is_some()
    {
        Some("finnhub".to_string())
    } else {
        None
    };

    let has_core_multiple = pe_ttm.is_some()
        || pe_ttm_display.is_some()
        || forward_pe.is_some()
        || pb.is_some()
        || ev_ebitda.is_some()
        || fcf_yield_pct.is_some();

    let pit_history_null_reason = if valuation_history_basis.is_none() {
        pit_diag_reason
    } else {
        None
    };

    let vendor_52w_mismatched = per_share_alignment.is_vendor_per_share_mismatched();
    let status = if is_currency_mismatch && val_cache.is_none() {
        MetricStatus::Suspect
    } else if !has_core_multiple
        || per_share_alignment.is_mismatched()
        || xbrl_multi_class
        || pit_history_null_reason.is_some()
    {
        MetricStatus::Thin
    } else {
        MetricStatus::Ok
    };

    let (week_52_high_usd, week_52_low_usd) = if vendor_52w_mismatched {
        suppressed_multiples.push(SuppressedMetric {
            metric: "week_52_range".to_string(),
            reason: "vendor 52w range diverges >3x from quote price (share-class mismatch)"
                .to_string(),
        });
        (None, None)
    } else {
        (
            val_cache
                .and_then(|v| v.week_52_high)
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(round2),
            val_cache
                .and_then(|v| v.week_52_low)
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(round2),
        )
    };

    let as_of = quote
        .and_then(|q| q.quote_ts.or(Some(q.updated_at)))
        .and_then(|ts| DateTime::from_timestamp(ts, 0))
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .or_else(|| latest_q.map(|q| q.period_end.clone()));

    ValuationStats {
        status,
        reason: if notes.is_empty() {
            if status == MetricStatus::Thin {
                Some("partial valuation inputs; configure FINNHUB_API_KEY for full multiples & 5y series".to_string())
            } else {
                None
            }
        } else {
            Some(notes.join("; "))
        },
        as_of,
        sources,
        confidence_flag: confidence_flag.or_else(|| {
            if status == MetricStatus::Ok {
                Some("high".to_string())
            } else {
                None
            }
        }),
        market_cap_usd: market_cap_usd.map(round2),
        enterprise_value_usd,
        pe_ttm,
        pe_ttm_5y_median,
        pe_ttm_5y_pctl,
        forward_pe,
        pb,
        pb_5y_median,
        pb_5y_pctl,
        ev_ebitda,
        ev_ebitda_5y_median,
        ev_ebitda_5y_pctl,
        fcf_yield_pct,
        operating_margin_ttm_pct,
        net_cash_pct_mcap,
        gross_buyback_yield_pct,
        net_diluted_share_chg_yoy_pct,
        week_52_high_usd,
        week_52_low_usd,
        ev_components,
        fcf_yield_basis,
        suppressed_multiples,
        pe_5y_band: classify_percentile_band(pe_ttm_5y_pctl),
        pb_5y_band: classify_percentile_band(pb_5y_pctl),
        ev_ebitda_5y_band: classify_percentile_band(ev_ebitda_5y_pctl),
        fcf_yield_tone: Some(tone_missing_or_zero_val(fcf_yield_pct)),
        buyback_yield_tone: Some(tone_missing_or_zero_val(gross_buyback_yield_pct)),
        pe_suppression_reason,
        earnings_yield_ttm_pct,
        pe_ttm_display,
        forward_earnings_yield_pct,
        forward_pe_display,
        valuation_history_basis,
        pit_history_null_reason,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal helper separating market-cap class-alignment gate from main valuation orchestrator"
)]
fn resolve_market_cap(
    live_px: Option<f64>,
    vendor_ref_px: Option<f64>,
    finnhub_mcap: Option<f64>,
    vendor_shares: Option<f64>,
    xbrl_preferred_shares: Option<f64>,
    xbrl_basic_shares: Option<f64>,
    xbrl_diluted_shares: Option<f64>,
    per_share_alignment: ShareClassAlignment,
    is_currency_mismatch: bool,
    share_class_mismatch: &mut bool,
    confidence_flag: &mut Option<String>,
    notes: &mut Vec<String>,
) -> (Option<f64>, Option<f64>) {
    if is_currency_mismatch {
        return (finnhub_mcap, None);
    }

    if per_share_alignment.is_mismatched() {
        if finnhub_mcap.is_none() {
            notes.push(
                "vendor entity market cap unavailable and quote/share-class mismatch blocks price*shares".to_string(),
            );
        }
        return (finnhub_mcap, None);
    }

    if *share_class_mismatch {
        if finnhub_mcap.is_none() {
            notes.push(
                "vendor entity market cap unavailable and multi-class share ambiguity blocks price*shares".to_string(),
            );
        }
        return (finnhub_mcap, None);
    }

    let chosen_shares = xbrl_preferred_shares
        .or(xbrl_basic_shares)
        .or(vendor_shares)
        .or(xbrl_diluted_shares);
    let live_mcap = live_px
        .zip(chosen_shares)
        .map(|(px, sh)| px * sh)
        .filter(|lm| lm.is_finite() && *lm > 0.0);

    match (live_mcap, finnhub_mcap) {
        (Some(lm), Some(fm)) => {
            let expected_fm = match (live_px, vendor_ref_px) {
                (Some(px), Some(rp)) if rp > 0.0 => fm * (px / rp),
                _ => fm,
            };
            if ((lm / expected_fm) - 1.0).abs() > XBRL_VS_VENDOR_MCAP_TOLERANCE {
                *share_class_mismatch = true;
                if confidence_flag.is_none() {
                    *confidence_flag = Some("share_class_or_adr_mismatch".to_string());
                }
                notes.push(format!(
                    "live price*shares (${:.2}B) diverges >15% from vendor entity market cap (${:.2}B); refusing override and using vendor entity market cap",
                    lm / 1e9,
                    fm / 1e9
                ));
                return (Some(fm), None);
            }
            let drift = (fm - lm) / lm;
            let drift_scale_vs_vendor = if drift.abs() > 0.015 {
                notes.push(format!(
                    "vendor market cap (${:.2}B) drifted {:+.1}% from live price * shares (${:.2}B); using live market cap",
                    fm / 1e9,
                    drift * 100.0,
                    lm / 1e9
                ));
                Some(lm / fm)
            } else {
                None
            };
            (Some(lm), drift_scale_vs_vendor)
        }
        (Some(lm), None) => {
            if xbrl_basic_shares.is_none() {
                if confidence_flag.is_none() {
                    *confidence_flag = Some("xbrl_implied_mcap_fallback".to_string());
                }
                notes.push(
                    "consolidated market cap unavailable; using quote*XBRL_diluted_shares (assumes single share class / 1:1 ADS)".to_string(),
                );
            }
            (Some(lm), None)
        }
        (None, Some(fm)) => (Some(fm), None),
        (None, None) => (None, None),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal helper encapsulating forward P/E consensus and class-alignment gating"
)]
fn resolve_forward_pe(
    live_px: Option<f64>,
    raw_vendor_fwd_pe: Option<f64>,
    mcap_drift_scale: Option<f64>,
    earnings_records: &[EarningsRecord],
    per_share_alignment: ShareClassAlignment,
    share_class_mismatch: bool,
    notes: &mut Vec<String>,
    suppressed_multiples: &mut Vec<SuppressedMetric>,
) -> (Option<f64>, Option<f64>, Option<String>) {
    if per_share_alignment.is_vendor_per_share_mismatched() {
        suppressed_multiples.push(SuppressedMetric {
            metric: "forward_pe".to_string(),
            reason: "vendor per-share metrics quarantined due to >3x share-class price divergence"
                .to_string(),
        });
        return (None, None, None);
    }

    let mut upcoming: Vec<&EarningsRecord> = earnings_records
        .iter()
        .filter(|r| r.record_type == "upcoming" && r.estimate_eps.is_some_and(|e| e.is_finite()))
        .collect();
    upcoming.sort_by(|a, b| a.period.cmp(&b.period));

    if upcoming.len() >= 4
        && let Some(px) = live_px
    {
        let ntm_eps: f64 = upcoming[..4].iter().filter_map(|r| r.estimate_eps).sum();
        if ntm_eps.is_finite() && ntm_eps > 0.0 {
            let pe = px / ntm_eps;
            if share_class_mismatch && pe < 1.0 {
                notes.push(format!(
                    "NTM consensus EPS (${ntm_eps:.2}) vs quote price (${px:.2}) implies <1.0x P/E under share-class mismatch; forward P/E suppressed"
                ));
                suppressed_multiples.push(SuppressedMetric {
                    metric: "forward_pe".to_string(),
                    reason: "NTM consensus EPS reflects another share class".to_string(),
                });
                return (None, None, None);
            }
            if pe.is_finite() && pe > 0.0 {
                let ep_pct = round_earnings_yield_pct((ntm_eps / px) * 100.0);
                let display = (pe > 200.0).then(|| ">200x".to_string());
                return (Some(round2(pe)), ep_pct, display);
            }
        }
    }

    let scaled_unclamped = raw_vendor_fwd_pe
        .filter(|v| v.is_finite() && *v > 0.0)
        // zero-fill: unit scale 1.0 when vendor market cap aligns with live market cap
        .map(|v| v * mcap_drift_scale.unwrap_or(1.0))
        .filter(|v| v.is_finite() && *v > 0.0);
    let scaled_vendor = scaled_unclamped.map(round2);

    if let (Some(px), Some(fpe)) = (live_px, scaled_unclamped)
        && !upcoming.is_empty()
    {
        let k = upcoming.len().min(4);
        let upcoming_sum: f64 = upcoming[..k].iter().filter_map(|r| r.estimate_eps).sum();
        let annualized_run_rate = (upcoming_sum / k as f64) * 4.0;
        let used_yq: std::collections::BTreeSet<(Option<i64>, Option<i64>)> = upcoming[..k]
            .iter()
            .filter(|r| r.year.is_some() && r.quarter.is_some())
            .map(|r| (r.year, r.quarter))
            .collect();
        let mut surprises: Vec<&EarningsRecord> = earnings_records
            .iter()
            .filter(|r| {
                r.record_type == "surprise"
                    && r.actual_eps.is_some_and(|e| e.is_finite())
                    && !(r.year.is_some()
                        && r.quarter.is_some()
                        && used_yq.contains(&(r.year, r.quarter)))
            })
            .collect();
        surprises.sort_by(|a, b| b.period.cmp(&a.period));
        let need_actuals = 4usize.saturating_sub(k);
        if surprises.len() >= need_actuals {
            let actuals_sum: f64 = surprises[..need_actuals]
                .iter()
                .filter_map(|r| r.actual_eps)
                .sum();
            let conservative_floor = (upcoming_sum + actuals_sum).min(annualized_run_rate);
            let vendor_implied_eps = px / fpe;
            if conservative_floor > 0.0 && vendor_implied_eps < 0.85 * conservative_floor {
                notes.push(format!(
                    "vendor forward P/E ({fpe:.1}x, implied EPS ${vendor_implied_eps:.2}) contradicts live quarterly consensus floor (${conservative_floor:.2}); forward P/E suppressed"
                ));
                suppressed_multiples.push(SuppressedMetric {
                    metric: "forward_pe".to_string(),
                    reason: "vendor forward P/E contradicts live quarterly EPS consensus"
                        .to_string(),
                });
                return (None, None, None);
            }
        }
    }

    (
        scaled_vendor,
        scaled_vendor.and_then(|v| round_earnings_yield_pct(100.0 / v)),
        scaled_vendor
            .filter(|&v| v > 200.0)
            .map(|_| ">200x".to_string()),
    )
}

fn compute_series_5y_stats_single_basis(
    label: &str,
    series: &[(String, f64)],
    displayed_current: Option<f64>,
    vendor_current: Option<f64>,
    notes: &mut Vec<String>,
) -> (Option<f64>, Option<f64>) {
    // Keep all finite non-zero multiples (including negative earnings and >200x) in continuous
    // negated-yield space without a (0, 200] truncation cliff; reject series with >=25% corrupt (0/NaN) points.
    let valid_for_yield = |v: f64| v.is_finite() && v.abs() > 1e-9;
    let dropped = series.iter().filter(|(_, v)| !valid_for_yield(*v)).count();
    if dropped * 4 >= series.len() {
        return (None, None);
    }
    let pos_vals: Vec<f64> = series
        .iter()
        .map(|(_, v)| *v)
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= 200.0)
        .collect();
    let yields: Vec<f64> = series
        .iter()
        .map(|(_, v)| *v)
        .filter(|v| valid_for_yield(*v))
        .map(|v| 1.0 / v)
        .collect();
    if yields.len() < VALUATION_MIN_HISTORY_POINTS {
        return (None, None);
    }
    let med = if !pos_vals.is_empty() {
        median(&pos_vals).map(round2)
    } else {
        None
    };

    let pctl = match (displayed_current, vendor_current) {
        (Some(disp), Some(vend)) if disp > 0.0 && vend > 0.0 => {
            if ((disp / vend) - 1.0).abs() > 0.10 {
                notes.push(format!(
                    "{label} ({disp:.2}x) diverges >10% from vendor series basis ({vend:.2}x); suppressing 5y percentile"
                ));
                None
            } else {
                valuation_yield_percentile(&yields, 1.0 / disp)
            }
        }
        (Some(disp), None) if disp > 200.0 => valuation_yield_percentile(&yields, 1.0 / disp),
        _ => None,
    };
    (med, pctl)
}
