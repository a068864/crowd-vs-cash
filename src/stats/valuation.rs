use chrono::{DateTime, NaiveDate};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::db::repo::{CompanyValuationRecord, MarketQuoteRecord, SecXbrlQuarterRecord};
use crate::sources::finnhub::FinnhubMetricSeries;

use super::{
    MetricStatus, PercentileBand, SignalTone, VALUATION_MIN_HISTORY_POINTS,
    classify_percentile_band, empirical_percentile, find_prior_year_period, median, round2,
};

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
        description = "Trailing 12-month Price / Earnings multiple (null when TTM earnings <= 0 or > 200x)."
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

pub(crate) fn ttm_xbrl_sum(
    xbrl_rows: &[SecXbrlQuarterRecord],
    extract: fn(&SecXbrlQuarterRecord) -> Option<f64>,
) -> Option<(f64, String)> {
    let mut quarterly: Vec<&SecXbrlQuarterRecord> = xbrl_rows
        .iter()
        .filter(|r| r.fiscal_period != "FY")
        .collect();
    quarterly.sort_by(|a, b| b.period_end.cmp(&a.period_end));
    let mut annual: Vec<&SecXbrlQuarterRecord> = xbrl_rows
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
    compute_valuation_stats_for_issuer(
        quote,
        val_cache,
        xbrl_rows,
        super::IssuerClass::GeneralCorporate,
    )
}

pub fn compute_valuation_stats_for_issuer(
    quote: Option<&MarketQuoteRecord>,
    val_cache: Option<&CompanyValuationRecord>,
    xbrl_rows: &[SecXbrlQuarterRecord],
    issuer_class: super::IssuerClass,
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
        };
    }

    let mut sources: Vec<String> = Vec::new();
    if !xbrl_rows.is_empty() {
        sources.push("sec_xbrl".to_string());
    }
    if val_cache.is_some() {
        sources.push("finnhub".to_string());
    }

    let mut quarterly: Vec<&SecXbrlQuarterRecord> = xbrl_rows
        .iter()
        .filter(|r| r.fiscal_period != "FY")
        .collect();
    quarterly.sort_by(|a, b| b.period_end.cmp(&a.period_end));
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
    let latest_shares = latest_share_candidates
        .into_iter()
        .flatten()
        .find_map(|r| r.diluted_shares.filter(|v| v.is_finite() && *v > 0.0));

    // YoY diluted share count reduction/dilution %: prefer whichever latest period (Q vs FY) is newer.
    let calc_yoy = |rows: &[&SecXbrlQuarterRecord]| {
        let cur = rows.first()?;
        let cur_sh = cur.diluted_shares.filter(|v| v.is_finite() && *v > 0.0)?;
        let prior = find_prior_year_period(cur, rows.iter().skip(1).copied())?;
        let prev_sh = prior.diluted_shares.filter(|v| v.is_finite() && *v > 0.0)?;
        Some(round2(((cur_sh - prev_sh) / prev_sh) * 100.0))
    };
    let net_diluted_share_chg_yoy_pct = if annual_newer_than_quarterly {
        calc_yoy(&annual).or_else(|| calc_yoy(&quarterly))
    } else {
        calc_yoy(&quarterly).or_else(|| calc_yoy(&annual))
    };

    let finnhub_mcap = val_cache
        .and_then(|v| v.market_cap_usd)
        .filter(|v| v.is_finite() && *v > 0.0);
    let implied_xbrl_mcap = match (quote.map(|q| q.price), latest_shares) {
        (Some(px), Some(sh)) if px.is_finite() && px > 0.0 && sh > 0.0 => Some(px * sh),
        _ => None,
    };

    let mut confidence_flag: Option<String> = None;
    let mut notes: Vec<String> = Vec::new();
    let mut suppressed_multiples: Vec<SuppressedMetric> = Vec::new();

    if let (Some(fm), Some(im)) = (finnhub_mcap, implied_xbrl_mcap)
        && ((im / fm) - 1.0).abs() > 0.15
    {
        confidence_flag = Some("share_class_or_adr_mismatch".to_string());
        notes.push("price*XBRL_shares diverges >15% from consolidated market cap (multi-class or ADR); using consolidated market cap".to_string());
    }
    if is_currency_mismatch {
        confidence_flag = Some("currency_mismatch".to_string());
        notes.push(format!(
            "SEC XBRL reports in {xbrl_ccy} (non-USD); suppressing raw USD/FX ratio division and deferring to Finnhub normalized multiples"
        ));
    }

    if finnhub_mcap.is_none() && implied_xbrl_mcap.is_some() {
        if confidence_flag.is_none() {
            confidence_flag = Some("xbrl_implied_mcap_fallback".to_string());
        }
        notes.push("consolidated market cap unavailable; using quote*XBRL_diluted_shares (assumes single share class / 1:1 ADS)".to_string());
    }

    let market_cap_usd = finnhub_mcap.or(implied_xbrl_mcap);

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
    if !is_bank_or_insurer && preferred_stock.or(minority_interest).is_some() {
        notes
            .push("enterprise value includes preferred stock and/or minority interest".to_string());
    }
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

    // Multiples: prefer Finnhub normalized when available or non-USD, else compute entity-level from XBRL
    let non_pos_xbrl_ni = !is_currency_mismatch && ttm_ni.is_some_and(|ni| ni <= 0.0);
    let mut xbrl_pe_outlier_gt_200 = false;
    let xbrl_pe = if !is_currency_mismatch {
        match (market_cap_usd, ttm_ni) {
            (Some(mc), Some(ni)) if ni.is_finite() && ni > 0.0 => {
                let pe = mc / ni;
                if pe.is_finite() && pe > 0.0 && pe <= 200.0 {
                    Some(round2(pe))
                } else {
                    if pe.is_finite() && pe > 200.0 {
                        xbrl_pe_outlier_gt_200 = true;
                    }
                    None
                }
            }
            _ => None,
        }
    } else {
        None
    };
    let finnhub_pe_outlier_gt_200 = val_cache
        .and_then(|v| v.pe_ttm)
        .is_some_and(|v| v.is_finite() && v > 200.0);
    let finnhub_pe = val_cache
        .and_then(|v| v.pe_ttm)
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= 200.0)
        .map(round2);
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
        let pe = finnhub_pe.or(xbrl_pe);
        if pe.is_none() && (xbrl_pe_outlier_gt_200 || finnhub_pe_outlier_gt_200) {
            notes.push("trailing P/E exceeds 200x outlier cap; P/E nulled".to_string());
            suppressed_multiples.push(SuppressedMetric {
                metric: "pe_ttm".to_string(),
                reason: "TTM P/E exceeds 200x outlier cap".to_string(),
            });
            pe_suppression_reason = Some(PeSuppressionReason::OutlierGt200);
        }
        pe
    };
    if is_reit && pe_ttm.is_some() {
        notes.push(
            "REIT GAAP P/E is distorted by real-estate D&A; evaluate alongside FFO/AFFO"
                .to_string(),
        );
    }

    let forward_pe = val_cache
        .and_then(|v| v.forward_pe)
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= 200.0)
        .map(round2);

    let finnhub_pb = val_cache
        .and_then(|v| v.pb_annual)
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= 200.0)
        .map(round2);
    let mut pb = None;
    let mut has_negative_book_equity = false;
    let mut xbrl_pb_extreme = false;
    if !is_currency_mismatch && let Some(eq) = equity {
        if eq <= 0.0 {
            has_negative_book_equity = true;
            if confidence_flag.is_none() {
                confidence_flag = Some("negative_book_equity".to_string());
            }
            notes.push("negative book equity; P/B nulled".to_string());
            suppressed_multiples.push(SuppressedMetric {
                metric: "pb".to_string(),
                reason: "negative book equity".to_string(),
            });
        } else if let Some(mc) = market_cap_usd {
            let multiple = mc / eq;
            if multiple.is_finite() && multiple > 200.0 {
                xbrl_pb_extreme = true;
            } else if multiple.is_finite() && multiple > 0.0 {
                pb = Some(round2(multiple));
            }
        }
    }
    if pb.is_none() && !has_negative_book_equity && !xbrl_pb_extreme {
        pb = finnhub_pb;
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

    let (pe_ttm_5y_median, pe_ttm_5y_pctl) =
        compute_series_5y_stats(&series.pe, finnhub_pe.filter(|_| !non_pos_xbrl_ni));
    let (pb_5y_median, pb_5y_pctl) =
        compute_series_5y_stats(&series.pb, finnhub_pb.filter(|_| !has_negative_book_equity));
    let (ev_ebitda_5y_median, ev_ebitda_5y_pctl) = if is_financial_sector {
        (None, None)
    } else {
        compute_series_5y_stats(
            &series.ev_ebitda,
            finnhub_ev_ebitda.filter(|_| !non_pos_xbrl_ev_ebitda),
        )
    };

    let has_core_multiple = pe_ttm.is_some()
        || forward_pe.is_some()
        || pb.is_some()
        || ev_ebitda.is_some()
        || fcf_yield_pct.is_some();

    let status = if is_currency_mismatch && val_cache.is_none() {
        MetricStatus::Suspect
    } else if !has_core_multiple {
        MetricStatus::Thin
    } else {
        MetricStatus::Ok
    };

    let week_52_high_usd = val_cache
        .and_then(|v| v.week_52_high)
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(round2);
    let week_52_low_usd = val_cache
        .and_then(|v| v.week_52_low)
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(round2);
    if let (Some(px), Some(lo), Some(hi)) = (
        quote.map(|q| q.price).filter(|v| v.is_finite() && *v > 0.0),
        week_52_low_usd.filter(|v| *v > 0.0),
        week_52_high_usd.filter(|v| *v > 0.0),
    ) && (px * 3.0 < lo || px > hi * 3.0)
    {
        if confidence_flag.is_none() {
            confidence_flag = Some("share_class_or_adr_mismatch".to_string());
        }
        notes.push(format!(
            "Finnhub 52w range (${lo}..${hi}) diverges >3x from quote price (${px:.2}); Finnhub per-share metrics (52w range/EPS) may reflect another share class"
        ));
    }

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
    }
}

fn compute_series_5y_stats(
    series: &[(String, f64)],
    current: Option<f64>,
) -> (Option<f64>, Option<f64>) {
    let dropped = series
        .iter()
        .filter(|(_, v)| !v.is_finite() || *v <= 0.0 || *v > 200.0)
        .count();
    if dropped * 4 >= series.len() {
        return (None, None);
    }
    let vals: Vec<f64> = series
        .iter()
        .map(|(_, v)| *v)
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= 200.0)
        .collect();
    if vals.len() < VALUATION_MIN_HISTORY_POINTS {
        return (None, None);
    }
    let med = median(&vals).map(round2);
    let pctl = current
        .filter(|c| c.is_finite() && *c > 0.0 && *c <= 200.0)
        .and_then(|c| empirical_percentile(&vals, c));
    (med, pctl)
}
