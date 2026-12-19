//! Near-term debt rollover & `RefinancingCliff` stress test.
//!
//! Computes trailing effective interest cost from XBRL Interest Expense / Total Debt,
//! derives a benchmark refinancing rate from cached Treasury yields (`treasury.rs` /
//! FRED `DGS5` or `DGS10` / `DFII10 + T5YIFR`) plus corporate credit spreads (`fred.rs`),
//! and reprices near-term debt (`short_term_debt_usd`) to test pro-forma EBIT coverage
//! and incremental interest burden vs. FCF.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::db::repo::SecXbrlQuarterRecord;

use super::super::issuers::{IssuerClass, MetricValue, PeriodBasis, is_retailer_leases};
use super::super::round2;
use super::accruals::ttm_fcf_from_quarters;
use super::helpers::{
    canonicalize_xbrl_rows, fy, provenance, quarterly_rows, sum_4q_field, unavailable_fields,
};
use super::types::ForensicsInput;

pub(super) const FALLBACK_TREASURY_5Y_PCT: f64 = 4.25;
pub(super) const FALLBACK_IG_SPREAD_PCT: f64 = 1.15;
pub(super) const FALLBACK_HY_SPREAD_PCT: f64 = 3.75;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Source basis used for the benchmark refinancing rate.")]
pub enum RefinancingRateBasis {
    LiveTreasuryAndCreditSpread,
    LiveTreasuryFallbackSpread,
    FallbackTreasuryLiveSpread,
    ConservativeFallbackConstants,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "flat JSON schema output struct preserving refinancing cliff flags"
)]
#[schemars(
    description = "Debt rollover stress test: reprices near-term maturities to benchmark Treasury + corporate OAS and evaluates pro-forma EBIT interest coverage."
)]
pub struct RefinancingCliffProfile {
    #[schemars(description = "Reporting window basis: ttm_4q or latest_fy.")]
    pub period_basis: PeriodBasis,
    #[schemars(description = "Total financial debt from latest balance sheet (USD).")]
    pub total_debt_usd: f64,
    #[schemars(description = "Near-term debt maturing within 12 months (USD).")]
    pub near_term_debt_usd: f64,
    #[schemars(description = "Near-term debt as a percentage of total debt (%).")]
    pub near_term_debt_share_pct: f64,
    #[schemars(
        description = "Trailing implied effective interest rate: Interest Expense / Total Debt (%)."
    )]
    pub effective_interest_rate_pct: f64,
    #[schemars(description = "Benchmark nominal Treasury yield used for repricing (%).")]
    pub benchmark_treasury_yield_pct: f64,
    #[schemars(description = "Corporate credit OAS spread added to Treasury yield (%).")]
    pub benchmark_credit_spread_pct: f64,
    #[schemars(description = "All-in benchmark refinancing rate: Treasury + credit OAS (%).")]
    pub benchmark_refi_rate_pct: f64,
    #[schemars(
        description = "Provenance basis indicating live vs fallback Treasury/spread inputs."
    )]
    pub benchmark_rate_basis: RefinancingRateBasis,
    #[schemars(
        description = "True when a conservative fallback rate or spread was substituted for missing FRED data."
    )]
    pub used_fallback_rate: bool,
    #[schemars(description = "Trailing TTM interest expense (USD).")]
    pub trailing_interest_expense_usd: f64,
    #[schemars(
        description = "Incremental annual interest expense after repricing near-term debt (USD)."
    )]
    pub incremental_interest_usd: f64,
    #[schemars(description = "Pro-forma annual interest expense after rollover (USD).")]
    pub pro_forma_interest_usd: f64,
    #[schemars(description = "Trailing TTM EBIT interest coverage (x).")]
    pub trailing_interest_coverage_x: f64,
    #[schemars(description = "Pro-forma EBIT interest coverage after near-term rollover (x).")]
    pub pro_forma_interest_coverage_x: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Incremental interest burden as a percentage of TTM FCF (%).")]
    pub incremental_interest_pct_fcf: Option<f64>,
    #[schemars(description = "True when cash & ST investments cover total financial debt.")]
    pub net_cash_balance_sheet: bool,
    #[schemars(
        description = "True when issuer exhibits material ASC 842 operating lease obligations excluded from financial debt."
    )]
    pub retailer_leases_adjusted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Operating lease liabilities excluded from financial debt (USD).")]
    pub operating_leases_excluded_usd: Option<f64>,
    #[schemars(
        description = "True when healthy trailing coverage (>=2.5x) degrades below 1.75x or consumes >25% of FCF upon near-term rollover."
    )]
    pub refinancing_cliff: bool,
}

#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "legacy refinancing cliff evaluator predating complexity ratchet"
)]
pub fn compute_refinancing_cliff(
    input: ForensicsInput<'_>,
) -> MetricValue<RefinancingCliffProfile> {
    if input.issuer == IssuerClass::BankOrInsurer {
        return MetricValue::not_applicable(input.issuer, "refinancing_cliff");
    }

    let canonical = canonicalize_xbrl_rows(input.rows);
    let mut fy_rows: Vec<&SecXbrlQuarterRecord> = canonical
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .collect();
    fy_rows.sort_by(|a, b| a.period_end.cmp(&b.period_end));
    let fq = quarterly_rows(&canonical);

    if let Some(latest_q) = fq.last().copied().filter(|_| fq.len() == 4)
        && let Some(q_debt) = latest_q.total_debt_usd.filter(|v| v.is_finite())
        && q_debt <= 0.0
    {
        return MetricValue::NotApplicable {
            reason: "No financial debt on balance sheet (debt-free).".to_string(),
        };
    }

    let is_reit = input.issuer == IssuerClass::Reit;

    let q_attempt = if fq.len() == 4 {
        let ebit = sum_4q_field(&fq, |r| r.operating_income_usd);
        let da = sum_4q_field(&fq, |r| r.da_usd.map(f64::abs));
        let coverage_num = if is_reit {
            ebit.zip(da).map(|(o, d)| o + d)
        } else {
            ebit
        };
        let interest = sum_4q_field(&fq, |r| r.interest_expense_usd.map(f64::abs));
        let latest = fq.last().copied();
        let cash_flow = if is_reit {
            let re_gain_on_sale: f64 = fq
                .iter()
                .filter_map(|r| r.real_estate_gain_on_sale_usd.filter(|v| v.is_finite()))
                .sum();
            sum_4q_field(&fq, |r| r.net_income_usd)
                .zip(da)
                .map(|(ni, d)| ni + d - re_gain_on_sale)
        } else {
            ttm_fcf_from_quarters(&fq)
        };
        match (coverage_num, interest, latest) {
            (Some(c), Some(i), Some(bs))
                if let Some(debt) = bs.total_debt_usd.filter(|v| v.is_finite() && *v > 0.0) =>
            {
                Some((c, i, cash_flow, debt, bs, PeriodBasis::Ttm4Q))
            }
            _ => None,
        }
    } else {
        None
    };

    let (coverage_num_ttm, interest_ttm, cash_flow_ttm, total_debt, latest_bs, period_basis) =
        if let Some(q) = q_attempt {
            q
        } else {
            let Some(latest) = fy(&fy_rows, 0) else {
                let q_missing_only_da = is_reit
                    && fq.len() == 4
                    && sum_4q_field(&fq, |r| r.operating_income_usd).is_some()
                    && sum_4q_field(&fq, |r| r.interest_expense_usd.map(f64::abs)).is_some()
                    && fq
                        .last()
                        .and_then(|bs| bs.total_debt_usd)
                        .is_some_and(|v| v.is_finite() && v > 0.0)
                    && sum_4q_field(&fq, |r| r.da_usd.map(f64::abs)).is_none();
                if q_missing_only_da {
                    return unavailable_fields(&["operating_income", "da"]);
                }
                return if is_reit {
                    unavailable_fields(&[
                        "operating_income",
                        "da",
                        "interest_expense",
                        "total_debt",
                    ])
                } else {
                    unavailable_fields(&["operating_income", "interest_expense", "total_debt"])
                };
            };
            let Some(total_debt) = latest.total_debt_usd.filter(|v| v.is_finite()) else {
                return unavailable_fields(&["total_debt"]);
            };
            if total_debt <= 0.0 {
                return MetricValue::NotApplicable {
                    reason: "No financial debt on balance sheet (debt-free).".to_string(),
                };
            }
            let Some(interest) = latest
                .interest_expense_usd
                .filter(|v| v.is_finite())
                .map(f64::abs)
            else {
                return unavailable_fields(&["interest_expense"]);
            };
            let (coverage_num, cash_flow) = if is_reit {
                let (Some(ebit), Some(da)) = (
                    latest.operating_income_usd.filter(|v| v.is_finite()),
                    latest.da_usd.filter(|v| v.is_finite()).map(f64::abs),
                ) else {
                    return unavailable_fields(&["operating_income", "da"]);
                };
                let re_gain_on_sale = latest
                    .real_estate_gain_on_sale_usd
                    .filter(|v| v.is_finite())
                    .unwrap_or(0.0);
                let ffo_proxy = latest
                    .net_income_usd
                    .filter(|v| v.is_finite())
                    .map(|ni| ni + da - re_gain_on_sale);
                (ebit + da, ffo_proxy)
            } else {
                let Some(ebit) = latest.operating_income_usd.filter(|v| v.is_finite()) else {
                    return unavailable_fields(&["operating_income"]);
                };
                let fcf = latest
                    .ocf_usd
                    .filter(|v| v.is_finite())
                    .zip(latest.capex_usd.filter(|v| v.is_finite()).map(f64::abs))
                    .map(|(o, c)| o - c);
                (ebit, fcf)
            };
            (
                coverage_num,
                interest,
                cash_flow,
                total_debt,
                latest,
                PeriodBasis::LatestFy,
            )
        };
    let Some(raw_st_debt) = latest_bs
        .short_term_debt_usd
        .filter(|v| v.is_finite() && *v >= 0.0)
    else {
        return unavailable_fields(&["short_term_debt"]);
    };
    if !interest_ttm.is_finite() || interest_ttm <= 0.0 {
        return unavailable_fields(&["interest_expense"]);
    }

    let prior_year_debt = chrono::NaiveDate::parse_from_str(&latest_bs.period_end, "%Y-%m-%d")
        .ok()
        .and_then(|cd| {
            canonical
                .iter()
                .filter(|r| {
                    r.total_debt_usd.is_some_and(|v| v.is_finite() && v > 0.0)
                        && chrono::NaiveDate::parse_from_str(&r.period_end, "%Y-%m-%d")
                            .is_ok_and(|pd| (330..=400).contains(&(cd - pd).num_days()))
                })
                .max_by_key(|r| {
                    (
                        r.fiscal_period == latest_bs.fiscal_period,
                        r.period_end.as_str(),
                    )
                })
                .and_then(|r| r.total_debt_usd)
        });
    let avg_debt = prior_year_debt.map_or(total_debt, |pd| (total_debt + pd) / 2.0);
    let cp_usd = latest_bs
        .commercial_paper_usd
        .filter(|v| v.is_finite() && *v > 0.0)
        .or_else(|| {
            latest_bs
                .fact_provenance_json
                .as_deref()
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
                .and_then(|val| {
                    val.get("short_term_debt")
                        .and_then(|m| m.get("concept"))
                        .and_then(|c| c.as_str())
                        .filter(|c| c.eq_ignore_ascii_case("us-gaap:CommercialPaper"))
                        .map(|_| raw_st_debt)
                })
        })
        .unwrap_or(0.0);
    // Exclude already-floating Commercial Paper from fixed-maturity near-term rollover risk.
    let fixed_st_debt = (raw_st_debt - cp_usd).max(0.0);
    let near_term_debt = fixed_st_debt.clamp(0.0, total_debt);
    let near_term_share_pct = round2((near_term_debt / total_debt) * 100.0);
    let effective_rate_pct = (interest_ttm / avg_debt) * 100.0;
    let trailing_cov_raw = coverage_num_ttm / interest_ttm;

    let live_treasury = input.benchmark_5y_treasury_pct.filter(|v| v.is_finite());
    let prefer_hy = trailing_cov_raw < 4.0;
    // Never substitute investment-grade OAS for high-yield credits (prefer fallback HY spread instead).
    let live_spread = if prefer_hy {
        input.hy_oas_pct
    } else {
        input.ig_oas_pct
    }
    .filter(|v| v.is_finite());

    let (treasury_pct, spread_pct, basis, used_fallback) = match (live_treasury, live_spread) {
        (Some(t), Some(s)) => (
            t,
            s,
            RefinancingRateBasis::LiveTreasuryAndCreditSpread,
            false,
        ),
        (Some(t), None) => (
            t,
            if prefer_hy {
                FALLBACK_HY_SPREAD_PCT
            } else {
                FALLBACK_IG_SPREAD_PCT
            },
            RefinancingRateBasis::LiveTreasuryFallbackSpread,
            true,
        ),
        (None, Some(s)) => (
            FALLBACK_TREASURY_5Y_PCT,
            s,
            RefinancingRateBasis::FallbackTreasuryLiveSpread,
            true,
        ),
        (None, None) => (
            FALLBACK_TREASURY_5Y_PCT,
            if prefer_hy {
                FALLBACK_HY_SPREAD_PCT
            } else {
                FALLBACK_IG_SPREAD_PCT
            },
            RefinancingRateBasis::ConservativeFallbackConstants,
            true,
        ),
    };

    let benchmark_refi_rate_pct = (treasury_pct + spread_pct).max(0.0);
    let repriced_rate_pct = effective_rate_pct.max(benchmark_refi_rate_pct);
    let incremental_interest = near_term_debt * ((repriced_rate_pct - effective_rate_pct) / 100.0);
    let pro_forma_interest = interest_ttm + incremental_interest;
    let pro_forma_cov_raw = coverage_num_ttm / pro_forma_interest;
    let incremental_pct_fcf = cash_flow_ttm
        .filter(|f| f.is_finite() && *f > 0.0)
        .map(|f| round2((incremental_interest / f) * 100.0));

    let net_cash_balance_sheet = latest_bs
        .cash_st_inv_usd
        .filter(|v| v.is_finite() && *v >= 0.0)
        .is_some_and(|cash| cash >= total_debt);
    let retailer_leases_adjusted = is_retailer_leases(latest_bs);
    let operating_leases_excluded_usd = latest_bs
        .operating_lease_liability_usd
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(round2);

    let negative_fcf_burden = cash_flow_ttm.is_some_and(|f| f <= 0.0)
        && incremental_interest > 0.0
        && pro_forma_cov_raw < 2.5;
    let refinancing_cliff = !net_cash_balance_sheet
        && near_term_debt > 0.0
        && trailing_cov_raw >= 1.75
        && (pro_forma_cov_raw < 1.75
            || incremental_pct_fcf.is_some_and(|pct| pct > 25.0)
            || negative_fcf_burden);

    let prov = if is_reit {
        provenance(
            latest_bs,
            &[
                "operating_income",
                "da",
                "real_estate_gain_on_sale",
                "interest_expense",
                "total_debt",
                "short_term_debt",
            ],
            input.cik,
        )
    } else {
        provenance(
            latest_bs,
            &[
                "operating_income",
                "interest_expense",
                "total_debt",
                "short_term_debt",
            ],
            input.cik,
        )
    };

    MetricValue::Computed {
        value: RefinancingCliffProfile {
            period_basis,
            total_debt_usd: round2(total_debt),
            near_term_debt_usd: round2(near_term_debt),
            near_term_debt_share_pct: near_term_share_pct,
            effective_interest_rate_pct: round2(effective_rate_pct),
            benchmark_treasury_yield_pct: round2(treasury_pct),
            benchmark_credit_spread_pct: round2(spread_pct),
            benchmark_refi_rate_pct: round2(benchmark_refi_rate_pct),
            benchmark_rate_basis: basis,
            used_fallback_rate: used_fallback,
            trailing_interest_expense_usd: round2(interest_ttm),
            incremental_interest_usd: round2(incremental_interest),
            pro_forma_interest_usd: round2(pro_forma_interest),
            trailing_interest_coverage_x: round2(trailing_cov_raw),
            pro_forma_interest_coverage_x: round2(pro_forma_cov_raw),
            incremental_interest_pct_fcf: incremental_pct_fcf,
            net_cash_balance_sheet,
            retailer_leases_adjusted,
            operating_leases_excluded_usd,
            refinancing_cliff,
        },
        provenance: prov,
    }
}
