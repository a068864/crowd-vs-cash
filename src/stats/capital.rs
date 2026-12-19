//! Capital allocation & balance-sheet survivability (Phase 4).
//!
//! Deterministic, offline arithmetic over persisted SEC XBRL facts:
//! (1) a TTM capital-deployment waterfall, (2) buyback efficiency (average
//! repurchase price vs. the current market price), (3) SBC-adjusted shareholder
//! yield & dilution-trap / payout-coverage checks (`BuybackMirage`, `UncoveredPayout`),
//! and (4) refinancing stress combining leverage/coverage with the prevailing FRED
//! credit spreads (`BAMLH0A0HYM2` HY OAS, `BAMLC0A0CM` IG OAS) passed in by the caller.
//!
//! Missing facts never coerce to `0.0`; sector-sensitive metrics are typed as
//! `MetricValue<T>` and return `NotApplicable` for `BankOrInsurer` / `Reit`.
use chrono::NaiveDate;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::db::repo::{EquityDailyPriceRecord, MarketQuoteRecord, SecXbrlQuarterRecord};

use super::forensics::{
    YoyShareDelta, build_split_factor_map, consecutive_fy_pair, fy, opt, provenance,
    quarterly_rows, split_adjusted_shares, split_adjusted_yoy_share_delta, unavailable_fields,
};
use super::issuers::{IssuerClass, MetricValue, PeriodBasis};
use super::round2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Refinancing stress tier: comfortable | elevated | stressed.")]
pub enum RefinancingTier {
    Comfortable,
    Elevated,
    Stressed,
}

impl RefinancingTier {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Comfortable => "comfortable",
            Self::Elevated => "elevated",
            Self::Stressed => "stressed",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Capital allocation engine output for one issuer; each metric is a typed MetricValue."
)]
pub struct CapitalStats {
    #[schemars(description = "Issuer class derived from SEC SIC codes.")]
    pub issuer_class: IssuerClass,
    #[schemars(description = "TTM (or latest FY) ordered capital-deployment waterfall.")]
    pub waterfall_ttm: MetricValue<Vec<WaterfallStep>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Period basis of waterfall_ttm: 'ttm_4q' or 'latest_fy' when the quarterly window is incomplete."
    )]
    pub waterfall_period_basis: Option<PeriodBasis>,
    #[schemars(description = "Buyback efficiency versus the current market price.")]
    pub buyback_efficiency: MetricValue<BuybackEfficiency>,
    #[schemars(
        description = "SBC-adjusted shareholder yield, dilution trap, and payout coverage profile."
    )]
    pub shareholder_yield: MetricValue<NetShareholderYield>,
    #[schemars(
        description = "Refinancing stress combining leverage, coverage, and credit spreads."
    )]
    pub refinancing: MetricValue<RefinancingStress>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "One ordered capital-deployment line; usd is None when the XBRL tag is absent."
)]
pub struct WaterfallStep {
    #[schemars(
        description = "Ordered line label (operating_cash_flow, capex, free_cash_flow, stock_based_compensation, dividends_paid, buybacks, acquisitions, debt_repayment, debt_issuance, net_cash_change)."
    )]
    pub label: String,
    #[schemars(description = "Line amount (USD); None when the XBRL tag is absent.")]
    pub usd: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Buyback efficiency: average repurchase price over the trailing window vs. the current market price. efficiency_pct > 100 means shares were retired below today's price."
)]
pub struct BuybackEfficiency {
    #[schemars(description = "Total buyback dollars over the window (USD).")]
    pub buybacks_ttm_usd: f64,
    #[schemars(description = "Net shares retired (diluted-share delta) over the window.")]
    pub shares_retired_ttm: f64,
    #[schemars(description = "Average price paid per share retired (USD).")]
    pub avg_repurchase_price_usd: f64,
    #[schemars(description = "Current market price (USD).")]
    pub current_price_usd: f64,
    #[schemars(description = "Current price as a percentage of the average repurchase price.")]
    pub efficiency_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "SBC-adjusted shareholder yield and capital-preservation payout coverage."
)]
pub struct NetShareholderYield {
    #[schemars(description = "Reporting window basis: ttm_4q or latest_fy.")]
    pub period_basis: PeriodBasis,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Year-over-year percentage change in diluted share count.")]
    pub diluted_shares_yoy_delta_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "TTM SBC-adjusted free cash flow: OCF minus CapEx minus SBC (USD).")]
    pub sbc_adjusted_fcf_ttm_usd: Option<f64>,
    #[schemars(description = "TTM gross share repurchases paid (USD).")]
    pub gross_buybacks_ttm_usd: f64,
    #[schemars(description = "TTM common cash dividends paid (USD).")]
    pub cash_dividends_ttm_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "TTM share-based compensation expense (USD).")]
    pub sbc_ttm_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Gross buybacks plus dividends divided by market cap (%).")]
    pub gross_shareholder_yield_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "SBC-net shareholder yield: (gross buybacks + cash dividends - SBC) / market cap (%)."
    )]
    pub net_shareholder_yield_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Actual diluted share shrinkage yield plus dividend yield (%).")]
    pub effective_shareholder_yield_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "TTM SBC expense as a percentage of gross buybacks (%).")]
    pub sbc_to_buybacks_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "FFO proxy (Net Income + D&A) used for REIT dividend coverage (USD)."
    )]
    pub reit_ffo_proxy_usd: Option<f64>,
    #[schemars(description = "Cash coverage basis applied: sbc_adjusted_fcf or reit_ffo_proxy.")]
    pub payout_coverage_basis: String,
    #[schemars(
        description = "True when gross buybacks > 0 fail to reduce diluted shares or SBC >= 75% of buybacks."
    )]
    pub buyback_mirage: bool,
    #[schemars(
        description = "True when cash dividends exceed available cash flow (SBC-adj FCF or REIT FFO)."
    )]
    pub uncovered_payout: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Refinancing stress: debt/EBITDA and interest coverage from XBRL, combined with the latest FRED credit spreads (percent). tier: comfortable | elevated | stressed."
)]
pub struct RefinancingStress {
    #[schemars(description = "Total debt / EBITDA proxy (operating income + D&A).")]
    pub debt_ebitda: Option<f64>,
    #[schemars(description = "EBITDA proxy / interest expense.")]
    pub interest_coverage: Option<f64>,
    #[schemars(description = "Latest US high-yield OAS (pct, FRED BAMLH0A0HYM2).")]
    pub hy_oas_pct: Option<f64>,
    #[schemars(description = "Latest US IG corporate OAS (pct, FRED BAMLC0A0CM).")]
    pub ig_oas_pct: Option<f64>,
    #[schemars(description = "comfortable | elevated | stressed.")]
    pub tier: RefinancingTier,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CapitalInput<'a> {
    pub quote: Option<&'a MarketQuoteRecord>,
    pub rows: &'a [SecXbrlQuarterRecord],
    pub issuer: IssuerClass,
    pub cik: Option<&'a str>,
    pub hy_oas_pct: Option<f64>,
    pub ig_oas_pct: Option<f64>,
    pub market_cap_usd: Option<f64>,
    pub daily_prices: &'a [EquityDailyPriceRecord],
}

#[must_use]
pub fn compute_capital(input: CapitalInput<'_>) -> CapitalStats {
    let canon_rows = super::forensics::canonicalize_xbrl_rows(input.rows);
    let mut fy_rows = canon_rows
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .collect::<Vec<_>>();
    fy_rows.sort_by(|a, b| a.period_end.cmp(&b.period_end));
    let fq = quarterly_rows(&canon_rows);

    let (waterfall_ttm, waterfall_period_basis) =
        compute_waterfall(&fq, &fy_rows, input.issuer, input.cik);

    CapitalStats {
        issuer_class: input.issuer,
        waterfall_ttm,
        waterfall_period_basis,
        buyback_efficiency: compute_buyback_efficiency(
            input.quote,
            &fq,
            &fy_rows,
            input.issuer,
            input.cik,
            input.daily_prices,
        ),
        shareholder_yield: compute_shareholder_yield(
            &canon_rows,
            &fq,
            &fy_rows,
            input.issuer,
            input.cik,
            input.market_cap_usd,
            input.daily_prices,
        ),
        refinancing: compute_refinancing(&fy_rows, &fq, input.issuer, input),
    }
}

/// TTM (or latest-FY fallback) ordered waterfall. OCF + `CapEx` are required;
/// every other line is shown when its tag is present.
fn compute_waterfall(
    fq: &[&SecXbrlQuarterRecord],
    fy_rows: &[&SecXbrlQuarterRecord],
    issuer: IssuerClass,
    cik: Option<&str>,
) -> (MetricValue<Vec<WaterfallStep>>, Option<PeriodBasis>) {
    if matches!(issuer, IssuerClass::BankOrInsurer | IssuerClass::Reit) {
        return (
            MetricValue::not_applicable(issuer, "capital deployment waterfall"),
            None,
        );
    }
    // (field key, waterfall label)
    const STEPS: &[(&str, &str)] = &[
        ("ocf", "operating_cash_flow"),
        ("capex", "capex"),
        ("fcf", "free_cash_flow"),
        ("sbc", "stock_based_compensation"),
        ("dividends_paid", "dividends_paid"),
        ("buybacks", "buybacks"),
        ("acquisitions", "acquisitions"),
        ("debt_repayment", "debt_repayment"),
        ("debt_issuance", "debt_issuance"),
        ("cash_change", "net_cash_change"),
    ];

    fn waterfall_field(r: &SecXbrlQuarterRecord, key: &str) -> Option<f64> {
        match key {
            "ocf" => r.ocf_usd,
            "capex" => r.capex_usd,
            "sbc" => r.sbc_usd,
            "dividends_paid" => r.dividends_paid_usd,
            "buybacks" => r.buybacks_usd,
            "acquisitions" => r.acquisitions_usd,
            "debt_repayment" => r.debt_repayment_usd,
            "debt_issuance" => r.debt_issuance_usd,
            "cash_change" => r.cash_change_usd,
            _ => None,
        }
        .filter(|v| v.is_finite())
    }
    let field = |r: &SecXbrlQuarterRecord, key: &str| waterfall_field(r, key);

    // Period to sum over: the TTM quarterly window (only when all 4 quarters report
    // OCF and CapEx, so missing quarters never coerce to 0), else the latest FY row.
    let quarterly_complete = fq.len() == 4 && fq.iter().all(|r| opt(r.ocf_usd) && opt(r.capex_usd));
    let (recs, basis) = if quarterly_complete {
        (fq.to_vec(), PeriodBasis::Ttm4Q)
    } else {
        let latest = match fy(fy_rows, 0) {
            Some(l) if opt(l.ocf_usd) && opt(l.capex_usd) => l,
            _ => return (unavailable_fields(&["ocf", "capex"]), None),
        };
        (vec![latest], PeriodBasis::LatestFy)
    };

    // Sum every waterfall field over the chosen records.
    let mut steps = Vec::with_capacity(STEPS.len());
    for (key, label) in STEPS {
        if *key == "fcf" {
            let ocf = recs.iter().filter_map(|r| field(r, "ocf")).sum::<f64>();
            let capex = recs
                .iter()
                .filter_map(|r| field(r, "capex").map(f64::abs))
                .sum::<f64>();
            steps.push(WaterfallStep {
                label: (*label).to_string(),
                usd: Some(round2(ocf - capex)),
            });
            continue;
        }
        if matches!(
            *key,
            "capex" | "sbc" | "dividends_paid" | "buybacks" | "acquisitions" | "debt_repayment"
        ) {
            let requires_all = matches!(*key, "capex" | "sbc");
            let complete = if requires_all {
                recs.iter().all(|r| field(r, key).is_some())
            } else {
                recs.iter().any(|r| field(r, key).is_some())
            };
            let sum = recs
                .iter()
                .filter_map(|r| field(r, key).map(f64::abs))
                .sum::<f64>();
            steps.push(WaterfallStep {
                label: (*label).to_string(),
                usd: if complete { Some(round2(sum)) } else { None },
            });
            continue;
        }
        let requires_all = matches!(*key, "ocf" | "cash_change");
        let complete = if requires_all {
            recs.iter().all(|r| field(r, key).is_some())
        } else {
            recs.iter().any(|r| field(r, key).is_some())
        };
        let sum = recs.iter().filter_map(|r| field(r, key)).sum::<f64>();
        steps.push(WaterfallStep {
            label: (*label).to_string(),
            usd: if complete { Some(round2(sum)) } else { None },
        });
    }
    let dominant = recs
        .last()
        .copied()
        .and_then(|r| provenance(r, &["ocf", "capex"], cik));
    (
        MetricValue::Computed {
            value: steps,
            provenance: dominant,
        },
        Some(basis),
    )
}

fn compute_buyback_efficiency(
    quote: Option<&MarketQuoteRecord>,
    fq: &[&SecXbrlQuarterRecord],
    fy_rows: &[&SecXbrlQuarterRecord],
    issuer: IssuerClass,
    cik: Option<&str>,
    daily_prices: &[EquityDailyPriceRecord],
) -> MetricValue<BuybackEfficiency> {
    if matches!(issuer, IssuerClass::BankOrInsurer | IssuerClass::Reit) {
        return MetricValue::not_applicable(issuer, "buyback efficiency");
    }
    let Some(quote) = quote else {
        return MetricValue::unavailable(&["market_quote"]);
    };
    if !(quote.price.is_finite() && quote.price > 0.0) {
        return MetricValue::unavailable(&["market_quote"]);
    }

    let split_map = build_split_factor_map(daily_prices);
    let sum_repurchased = |recs: &[&SecXbrlQuarterRecord]| -> Option<f64> {
        recs.iter()
            .map(|r| {
                r.repurchased_shares
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .map(|sh| split_adjusted_shares(r, "repurchased_shares", sh, &split_map))
            })
            .sum::<Option<f64>>()
            .filter(|v| v.is_finite())
    };
    let sum_buybacks = |recs: &[&SecXbrlQuarterRecord]| -> Option<f64> {
        recs.iter()
            .map(|r| r.buybacks_usd.filter(|v| v.is_finite()).map(f64::abs))
            .sum::<Option<f64>>()
            .filter(|v| v.is_finite())
    };

    // Prefer 4Q TTM explicit gross repurchased shares; fall back to latest FY when all 4Q facts aren't tagged
    // (preserving partial 4Q buybacks spend if FY also lacks repurchased_shares so missing_inputs stays exact).
    // Never infer retired shares from net diluted-share delta (confounded by SBC issuance).
    let (buybacks, shares_retired, recs): (Option<f64>, Option<f64>, Vec<&SecXbrlQuarterRecord>) =
        if fq.len() == 4 {
            match (sum_buybacks(fq), sum_repurchased(fq)) {
                (Some(b), Some(rep)) => (Some(b), Some(rep), fq.to_vec()),
                (b_q, rep_q) => {
                    if let Some(curr) = fy(fy_rows, 0)
                        && let Some(rep_fy) = curr
                            .repurchased_shares
                            .filter(|v| v.is_finite() && *v >= 0.0)
                            .map(|sh| {
                                split_adjusted_shares(curr, "repurchased_shares", sh, &split_map)
                            })
                    {
                        (
                            curr.buybacks_usd.filter(|v| v.is_finite()).map(f64::abs),
                            Some(rep_fy),
                            vec![curr],
                        )
                    } else {
                        (b_q, rep_q, fq.to_vec())
                    }
                }
            }
        } else if let Some(curr) = fy(fy_rows, 0) {
            (
                curr.buybacks_usd.filter(|v| v.is_finite()).map(f64::abs),
                curr.repurchased_shares
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .map(|sh| split_adjusted_shares(curr, "repurchased_shares", sh, &split_map)),
                vec![curr],
            )
        } else {
            (None, None, Vec::new())
        };

    let (Some(buybacks), Some(retired)) = (buybacks, shares_retired) else {
        let mut missing = Vec::new();
        if buybacks.is_none() {
            missing.push("us-gaap:PaymentsForRepurchaseOfCommonStock".to_string());
        }
        if shares_retired.is_none() {
            missing.push("us-gaap:StockRepurchasedDuringPeriodShares".to_string());
        }
        return MetricValue::Unavailable {
            missing_inputs: missing,
        };
    };
    if buybacks <= 0.0 {
        return unavailable_fields(&["buybacks"]);
    }
    if retired <= 0.0 {
        return unavailable_fields(&["repurchased_shares"]);
    }
    let avg_price = buybacks / retired;
    let prov = recs
        .last()
        .and_then(|r| provenance(r, &["buybacks", "repurchased_shares"], cik));
    MetricValue::Computed {
        value: BuybackEfficiency {
            buybacks_ttm_usd: round2(buybacks),
            shares_retired_ttm: round2(retired),
            avg_repurchase_price_usd: round2(avg_price),
            current_price_usd: round2(quote.price),
            efficiency_pct: round2(quote.price / avg_price * 100.0),
        },
        provenance: prov,
    }
}

fn split_free_yoy_share_delta_pct(
    all_rows: &[SecXbrlQuarterRecord],
    fq: &[&SecXbrlQuarterRecord],
    fy_rows: &[&SecXbrlQuarterRecord],
    daily_prices: &[EquityDailyPriceRecord],
) -> Option<f64> {
    let split_map = build_split_factor_map(daily_prices);
    let pct_delta = |curr_row: &SecXbrlQuarterRecord,
                     curr_raw: f64,
                     prev_row: &SecXbrlQuarterRecord,
                     prev_raw: f64|
     -> Option<f64> {
        match split_adjusted_yoy_share_delta(curr_row, curr_raw, prev_row, prev_raw, &split_map) {
            YoyShareDelta::Computed(d) => Some(d),
            YoyShareDelta::SplitJumpSuppressed | YoyShareDelta::Unavailable => None,
        }
    };

    if let Some(latest_q) = fq.last().copied()
        && let Ok(latest_dt) = NaiveDate::parse_from_str(&latest_q.period_end, "%Y-%m-%d")
        && let Some(curr_sh) = latest_q.diluted_shares
    {
        let mut q_all: Vec<&SecXbrlQuarterRecord> = all_rows
            .iter()
            .filter(|r| r.fiscal_period != "FY")
            .collect();
        q_all.sort_by(|a, b| a.period_end.cmp(&b.period_end));
        if let Some(prior_q) = q_all.iter().rev().find(|r| {
            NaiveDate::parse_from_str(&r.period_end, "%Y-%m-%d")
                .ok()
                .is_some_and(|dt| (330..=400).contains(&(latest_dt - dt).num_days()))
        }) && let Some(prev_sh) = prior_q.diluted_shares
            && let Some(delta) = pct_delta(latest_q, curr_sh, prior_q, prev_sh)
        {
            return Some(delta);
        }
    }

    if let Some((curr_fy, prev_fy)) = consecutive_fy_pair(fy_rows)
        && let (Some(c), Some(p)) = (curr_fy.diluted_shares, prev_fy.diluted_shares)
        && let Some(delta) = pct_delta(curr_fy, c, prev_fy, p)
    {
        return Some(delta);
    }

    None
}

fn compute_shareholder_yield(
    all_rows: &[SecXbrlQuarterRecord],
    fq: &[&SecXbrlQuarterRecord],
    fy_rows: &[&SecXbrlQuarterRecord],
    issuer: IssuerClass,
    cik: Option<&str>,
    market_cap_usd: Option<f64>,
    daily_prices: &[EquityDailyPriceRecord],
) -> MetricValue<NetShareholderYield> {
    if issuer == IssuerClass::BankOrInsurer {
        return MetricValue::not_applicable(issuer, "shareholder_yield");
    }

    let (recs, basis) = if issuer == IssuerClass::Reit {
        let q_reit_ok = fq.len() == 4 && fq.iter().all(|r| opt(r.net_income_usd) && opt(r.da_usd));
        if q_reit_ok {
            (fq.to_vec(), PeriodBasis::Ttm4Q)
        } else {
            let Some(latest) = fy(fy_rows, 0) else {
                return unavailable_fields(&["net_income", "da"]);
            };
            if !(opt(latest.net_income_usd) && opt(latest.da_usd)) {
                return unavailable_fields(&["net_income", "da"]);
            }
            (vec![latest], PeriodBasis::LatestFy)
        }
    } else {
        let q_ok = fq.len() == 4 && fq.iter().all(|r| opt(r.ocf_usd) && opt(r.capex_usd));
        if q_ok {
            (fq.to_vec(), PeriodBasis::Ttm4Q)
        } else {
            let Some(latest) = fy(fy_rows, 0) else {
                return unavailable_fields(&["ocf", "capex"]);
            };
            if !(opt(latest.ocf_usd) && opt(latest.capex_usd)) {
                return unavailable_fields(&["ocf", "capex"]);
            }
            (vec![latest], PeriodBasis::LatestFy)
        }
    };

    let sum_opt_abs = |get: fn(&SecXbrlQuarterRecord) -> Option<f64>| -> Option<f64> {
        let has_any = recs.iter().any(|r| get(r).is_some_and(f64::is_finite));
        has_any.then(|| {
            recs.iter()
                .filter_map(|r| get(r).filter(|v| v.is_finite()).map(f64::abs))
                .sum::<f64>()
        })
    };
    let sum_opt = |get: fn(&SecXbrlQuarterRecord) -> Option<f64>| -> Option<f64> {
        recs.iter()
            .map(|r| get(r).filter(|v| v.is_finite()))
            .sum::<Option<f64>>()
            .filter(|v| v.is_finite())
    };

    let buybacks_opt = sum_opt_abs(|r| r.buybacks_usd).map(round2);
    let dividends_opt = sum_opt_abs(|r| r.dividends_paid_usd).map(round2);
    let has_payout_tag = buybacks_opt.is_some() || dividends_opt.is_some();
    // zero-fill: absent payout tag sums as $0 only for arithmetic below;
    // return-basis / uncovered checks remain gated by `has_payout_tag` and `> 0.0`
    let gross_buybacks = buybacks_opt.unwrap_or(0.0);
    // zero-fill: see above (dividend sum defaults to 0 when only buyback tag is present)
    let cash_dividends = dividends_opt.unwrap_or(0.0);
    let sbc_ttm = sum_opt(|r| r.sbc_usd).map(|v| round2(v.abs()));
    let diluted_shares_yoy_delta_pct =
        split_free_yoy_share_delta_pct(all_rows, fq, fy_rows, daily_prices);

    let (sbc_adjusted_fcf_ttm_usd, reit_ffo_proxy_usd, payout_coverage_basis, uncovered_payout) =
        if issuer == IssuerClass::Reit {
            let re_gain_on_sale: f64 = recs
                .iter()
                .filter_map(|r| r.real_estate_gain_on_sale_usd.filter(|v| v.is_finite()))
                .sum();
            let da_abs = recs
                .iter()
                .map(|r| r.da_usd.filter(|v| v.is_finite()).map(f64::abs))
                .sum::<Option<f64>>()
                .filter(|v| v.is_finite());
            let ffo = sum_opt(|r| r.net_income_usd)
                .zip(da_abs)
                .map(|(ni, da)| round2(ni + da - re_gain_on_sale));
            let uncovered =
                cash_dividends > 0.0 && ffo.is_some_and(|v| v <= 0.0 || cash_dividends > v);
            (None, ffo, "reit_ffo_proxy".to_string(), uncovered)
        } else {
            let ocf = sum_opt(|r| r.ocf_usd);
            let capex = recs
                .iter()
                .map(|r| r.capex_usd.filter(|v| v.is_finite()).map(f64::abs))
                .sum::<Option<f64>>()
                .filter(|v| v.is_finite());
            let adj_fcf = ocf
                .zip(capex)
                .zip(sbc_ttm)
                .map(|((o, c), sbc)| round2(o - c - sbc));
            let uncovered =
                cash_dividends > 0.0 && adj_fcf.is_some_and(|v| v <= 0.0 || cash_dividends > v);
            (adj_fcf, None, "sbc_adjusted_fcf".to_string(), uncovered)
        };

    let buyback_mirage = gross_buybacks > 0.0
        && (diluted_shares_yoy_delta_pct.is_some_and(|d| d >= 0.0)
            || sbc_ttm.is_some_and(|sbc| sbc >= 0.75 * gross_buybacks));

    let sbc_to_buybacks_pct = if gross_buybacks > 0.0 {
        sbc_ttm.map(|sbc| round2((sbc / gross_buybacks) * 100.0))
    } else {
        None
    };

    let mcap = market_cap_usd.filter(|v| v.is_finite() && *v > 0.0);
    let gross_shareholder_yield_pct = mcap
        .filter(|_| has_payout_tag)
        .map(|m| round2(((gross_buybacks + cash_dividends) / m) * 100.0));
    let net_shareholder_yield_pct = mcap
        .filter(|_| has_payout_tag)
        .zip(sbc_ttm)
        .map(|(m, sbc)| round2(((gross_buybacks + cash_dividends - sbc) / m) * 100.0));
    let effective_shareholder_yield_pct = mcap
        .zip(diluted_shares_yoy_delta_pct)
        .map(|(m, delta_pct)| round2(-delta_pct + (cash_dividends / m) * 100.0));

    let prov = recs.last().copied().and_then(|r| {
        if issuer == IssuerClass::Reit {
            provenance(
                r,
                &[
                    "net_income",
                    "da",
                    "real_estate_gain_on_sale",
                    "buybacks",
                    "dividends_paid",
                    "diluted_shares",
                ],
                cik,
            )
        } else {
            provenance(
                r,
                &[
                    "ocf",
                    "capex",
                    "sbc",
                    "buybacks",
                    "dividends_paid",
                    "diluted_shares",
                ],
                cik,
            )
        }
    });

    MetricValue::Computed {
        value: NetShareholderYield {
            period_basis: basis,
            diluted_shares_yoy_delta_pct,
            sbc_adjusted_fcf_ttm_usd,
            gross_buybacks_ttm_usd: gross_buybacks,
            cash_dividends_ttm_usd: cash_dividends,
            sbc_ttm_usd: sbc_ttm,
            gross_shareholder_yield_pct,
            net_shareholder_yield_pct,
            effective_shareholder_yield_pct,
            sbc_to_buybacks_pct,
            reit_ffo_proxy_usd,
            payout_coverage_basis,
            buyback_mirage,
            uncovered_payout,
        },
        provenance: prov,
    }
}

fn compute_refinancing(
    fy_rows: &[&SecXbrlQuarterRecord],
    fq: &[&SecXbrlQuarterRecord],
    issuer: IssuerClass,
    input: CapitalInput<'_>,
) -> MetricValue<RefinancingStress> {
    if matches!(issuer, IssuerClass::BankOrInsurer | IssuerClass::Reit) {
        return MetricValue::not_applicable(issuer, "debt/EBITDA refinancing stress");
    }
    // EBITDA proxy = operating income + D&A; prefer complete TTM quarterly window,
    // falling back to latest FY when any quarterly EBITDA/debt input is absent.
    let q_res = if fq.len() == 4 {
        let oi: Option<f64> = fq
            .iter()
            .map(|r| r.operating_income_usd)
            .sum::<Option<f64>>();
        let da: Option<f64> = fq
            .iter()
            .map(|r| r.da_usd.map(f64::abs))
            .sum::<Option<f64>>();
        let ix: Option<f64> = fq
            .iter()
            .map(|r| r.interest_expense_usd.filter(|v| v.is_finite()))
            .sum::<Option<f64>>()
            .filter(|v| v.is_finite())
            .map(f64::abs);
        let debt = fq
            .last()
            .and_then(|r| r.total_debt_usd)
            .filter(|v| v.is_finite() && *v >= 0.0);
        let ebitda = oi.zip(da).map(|(o, d)| o + d).filter(|v| v.is_finite());
        match (ebitda, debt) {
            (Some(e), Some(d)) => Some((e, ix, d, fq.last().copied())),
            _ => None,
        }
    } else {
        None
    };

    let (ebitda, interest, total_debt, prov_rec) = if let Some(v) = q_res {
        v
    } else {
        let Some(latest) = fy(fy_rows, 0) else {
            return unavailable_fields(&["operating_income", "da", "total_debt"]);
        };
        let ebitda = match (latest.operating_income_usd, latest.da_usd) {
            (Some(o), Some(d)) if o.is_finite() && d.is_finite() => Some(o + d.abs()),
            _ => None,
        };
        let debt = latest.total_debt_usd.filter(|v| v.is_finite() && *v >= 0.0);
        match (ebitda, debt) {
            (Some(e), Some(d)) => (
                e,
                latest
                    .interest_expense_usd
                    .filter(|v| v.is_finite())
                    .map(f64::abs),
                d,
                Some(latest),
            ),
            _ => return unavailable_fields(&["operating_income", "da", "total_debt"]),
        }
    };
    if !ebitda.is_finite() || ebitda <= 0.0 {
        return MetricValue::unavailable(&["positive_ebitda"]);
    }

    let debt_ebitda = round2(total_debt / ebitda);
    let interest_coverage = interest
        .filter(|i| i.is_finite() && *i > 0.0)
        .map(|i| round2(ebitda / i));

    // Tier: leverage and coverage guardrails, relaxed when credit spreads are wide.
    let stress_debt = debt_ebitda > 5.0 || interest_coverage.is_some_and(|c| c < 2.5);
    let elevated_debt = debt_ebitda > 3.0 || interest_coverage.is_some_and(|c| c < 4.0);
    let spreads_wide = input.hy_oas_pct.is_some_and(|h| h.is_finite() && h > 5.0);
    let tier = if stress_debt || (elevated_debt && spreads_wide) {
        RefinancingTier::Stressed
    } else if elevated_debt || spreads_wide {
        RefinancingTier::Elevated
    } else {
        RefinancingTier::Comfortable
    };

    let prov = prov_rec.and_then(|r| {
        provenance(
            r,
            &["operating_income", "da", "total_debt", "interest_expense"],
            input.cik,
        )
    });
    MetricValue::Computed {
        value: RefinancingStress {
            debt_ebitda: Some(debt_ebitda),
            interest_coverage,
            hy_oas_pct: input.hy_oas_pct.filter(|v| v.is_finite()).map(round2),
            ig_oas_pct: input.ig_oas_pct.filter(|v| v.is_finite()).map(round2),
            tier,
        },
        provenance: prov,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(period_end: &str, fiscal_period: &str) -> SecXbrlQuarterRecord {
        SecXbrlQuarterRecord {
            symbol: "CAPL".into(),
            period_end: period_end.into(),
            fiscal_period: fiscal_period.into(),
            form: if fiscal_period == "FY" {
                "10-K"
            } else {
                "10-Q"
            }
            .into(),
            ..SecXbrlQuarterRecord::default()
        }
    }

    fn set(r: &mut SecXbrlQuarterRecord, ocf: f64, capex: f64) {
        r.ocf_usd = Some(ocf);
        r.capex_usd = Some(capex);
    }

    #[test]
    fn waterfall_ttm_sums_quarterly_lines_and_reports_missing_optional_lines_as_none() {
        let mut r1 = row("2025-03-31", "Q1");
        set(&mut r1, 400.0, 100.0);
        r1.dividends_paid_usd = Some(50.0);
        let mut r2 = row("2025-06-30", "Q2");
        set(&mut r2, 410.0, 110.0);
        let mut r3 = row("2025-09-30", "Q3");
        set(&mut r3, 420.0, 120.0);
        r3.buybacks_usd = Some(200.0);
        let mut r4 = row("2025-12-31", "Q4");
        set(&mut r4, 430.0, 130.0);
        r4.debt_issuance_usd = Some(300.0);
        let bank = compute_capital(CapitalInput {
            rows: std::slice::from_ref(&r1),
            issuer: IssuerClass::BankOrInsurer,
            ..Default::default()
        });
        let stats = compute_capital(CapitalInput {
            rows: &[r1, r2, r3, r4],
            issuer: IssuerClass::GeneralCorporate,
            cik: Some("0000000000"),
            ..Default::default()
        });
        let wf = match &stats.waterfall_ttm {
            MetricValue::Computed { value, .. } => value,
            other => panic!("expected computed waterfall, got {other:?}"),
        };
        let usd = |label: &str| {
            wf.iter()
                .find(|s| s.label == label)
                .and_then(|s| s.usd)
                .unwrap_or_else(|| panic!("missing step {label}"))
        };
        assert_eq!(usd("operating_cash_flow"), 1660.0);
        assert_eq!(usd("capex"), 460.0);
        assert_eq!(usd("free_cash_flow"), 1200.0);
        assert_eq!(usd("dividends_paid"), 50.0);
        assert_eq!(usd("buybacks"), 200.0);
        assert_eq!(usd("debt_issuance"), 300.0);
        assert_eq!(
            wf.iter()
                .find(|s| s.label == "acquisitions")
                .and_then(|s| s.usd),
            None
        );
        assert!(matches!(
            bank.waterfall_ttm,
            MetricValue::NotApplicable { .. }
        ));
        assert!(matches!(
            bank.shareholder_yield,
            MetricValue::NotApplicable { .. }
        ));
    }

    #[test]
    fn waterfall_ttm_requires_all_quarters_for_recurring_items_and_allows_episodic_items() {
        let mut r1 = row("2025-03-31", "Q1");
        set(&mut r1, 400.0, 100.0);
        r1.sbc_usd = Some(20.0);
        r1.cash_change_usd = Some(10.0);
        r1.acquisitions_usd = Some(75.0);

        let mut r2 = row("2025-06-30", "Q2");
        set(&mut r2, 410.0, 110.0);
        r2.sbc_usd = Some(22.0);
        r2.cash_change_usd = Some(15.0);
        r2.debt_repayment_usd = Some(40.0);

        let mut r3 = row("2025-09-30", "Q3");
        set(&mut r3, 420.0, 120.0);
        r3.sbc_usd = Some(24.0);
        r3.cash_change_usd = Some(20.0);

        // Q4 omits sbc_usd and cash_change_usd -> recurring 4Q totals must be None.
        let mut r4 = row("2025-12-31", "Q4");
        set(&mut r4, 430.0, 130.0);
        r4.buybacks_usd = Some(150.0);
        r4.dividends_paid_usd = Some(30.0);
        r4.debt_issuance_usd = Some(90.0);

        let stats = compute_capital(CapitalInput {
            rows: &[r1, r2, r3, r4],
            issuer: IssuerClass::GeneralCorporate,
            cik: Some("0000000000"),
            ..Default::default()
        });
        let wf = match &stats.waterfall_ttm {
            MetricValue::Computed { value, .. } => value,
            other => panic!("expected computed waterfall, got {other:?}"),
        };
        let step_usd = |label: &str| wf.iter().find(|s| s.label == label).and_then(|s| s.usd);
        assert_eq!(
            step_usd("stock_based_compensation"),
            None,
            "partial-quarter sbc must be None"
        );
        assert_eq!(
            step_usd("net_cash_change"),
            None,
            "partial-quarter net_cash_change must be None"
        );
        assert_eq!(
            step_usd("buybacks"),
            Some(150.0),
            "episodic buybacks must still sum"
        );
        assert_eq!(
            step_usd("dividends_paid"),
            Some(30.0),
            "episodic dividends_paid must still sum"
        );
        assert_eq!(
            step_usd("acquisitions"),
            Some(75.0),
            "episodic acquisitions must still sum"
        );
        assert_eq!(
            step_usd("debt_repayment"),
            Some(40.0),
            "episodic debt_repayment must still sum"
        );
        assert_eq!(
            step_usd("debt_issuance"),
            Some(90.0),
            "episodic debt_issuance must still sum"
        );
    }

    #[test]
    fn reit_ffo_proxy_normalizes_negative_da_with_abs() {
        let mut neg_da = row("2025-12-31", "FY");
        neg_da.net_income_usd = Some(100_000_000.0);
        neg_da.da_usd = Some(-80_000_000.0);
        neg_da.real_estate_gain_on_sale_usd = Some(20_000_000.0);

        let mut pos_da = neg_da.clone();
        pos_da.da_usd = Some(80_000_000.0);

        for rec in [neg_da, pos_da] {
            let stats = compute_capital(CapitalInput {
                rows: &[rec],
                issuer: IssuerClass::Reit,
                cik: Some("0000726728"),
                ..Default::default()
            });
            let sy = match &stats.shareholder_yield {
                MetricValue::Computed { value, .. } => value,
                other => panic!("expected computed shareholder_yield, got {other:?}"),
            };
            assert_eq!(sy.reit_ffo_proxy_usd, Some(160_000_000.0));
        }
    }

    #[test]
    fn buyback_efficiency_prefers_quarterly_window_and_reports_net_dilution() {
        let quote = MarketQuoteRecord {
            symbol: "CAPL".into(),
            source: "finnhub".into(),
            price: 110.0,
            change: None,
            change_pct: None,
            high: None,
            low: None,
            open: None,
            prev_close: None,
            quote_ts: None,
            updated_at: 1,
        };
        let mut rows = Vec::new();
        let mut pq = row("2024-12-31", "Q4");
        pq.diluted_shares = Some(1250.0);
        rows.push(pq);
        let shares = [1200.0, 1150.0, 1100.0, 1000.0];
        for (i, s) in shares.iter().enumerate() {
            let period = ["2025-03-31", "2025-06-30", "2025-09-30", "2025-12-31"][i];
            let fp = ["Q1", "Q2", "Q3", "Q4"][i];
            let mut r = row(period, fp);
            set(&mut r, 100.0, -10.0);
            r.buybacks_usd = Some(11_000.0);
            r.diluted_shares = Some(*s);
            r.repurchased_shares = Some(62.5);
            rows.push(r);
        }
        let stats = compute_capital(CapitalInput {
            quote: Some(&quote),
            rows: &rows,
            issuer: IssuerClass::GeneralCorporate,
            ..Default::default()
        });
        let eff = match &stats.buyback_efficiency {
            MetricValue::Computed { value, .. } => value,
            other => panic!("expected computed efficiency, got {other:?}"),
        };
        assert_eq!(eff.buybacks_ttm_usd, 44_000.0);
        assert_eq!(eff.shares_retired_ttm, 250.0);
        assert_eq!(eff.avg_repurchase_price_usd, 176.0);
        assert_eq!(eff.current_price_usd, 110.0);
        assert_eq!(eff.efficiency_pct, 62.5);

        let mut missing_repurchased = rows.clone();
        missing_repurchased[4].repurchased_shares = None;
        missing_repurchased[4].diluted_shares = Some(1625.0);
        let d = compute_capital(CapitalInput {
            quote: Some(&quote),
            rows: &missing_repurchased,
            issuer: IssuerClass::GeneralCorporate,
            ..Default::default()
        });
        match d.buyback_efficiency {
            MetricValue::Unavailable { ref missing_inputs } => {
                assert_eq!(
                    missing_inputs,
                    &["us-gaap:StockRepurchasedDuringPeriodShares".to_string()]
                );
            }
            other => panic!("expected unavailable, got {other:?}"),
        }
        let sy = d.shareholder_yield.as_value().unwrap();
        assert!(sy.buyback_mirage);

        let nq = compute_capital(CapitalInput {
            rows: &rows,
            issuer: IssuerClass::GeneralCorporate,
            ..Default::default()
        });
        assert!(matches!(
            nq.buyback_efficiency,
            MetricValue::Unavailable { .. }
        ));

        let b = compute_capital(CapitalInput {
            quote: Some(&quote),
            rows: &rows,
            issuer: IssuerClass::BankOrInsurer,
            ..Default::default()
        });
        assert!(matches!(
            b.buyback_efficiency,
            MetricValue::NotApplicable { .. }
        ));
    }

    #[test]
    fn refinancing_stress_tiers_combine_leverage_coverage_and_credit_spreads() {
        let mut r = row("2025-12-31", "FY");
        r.operating_income_usd = Some(120.0);
        r.da_usd = Some(30.0);
        r.interest_expense_usd = Some(-50.0);
        r.total_debt_usd = Some(600.0);
        fn mk(r: &SecXbrlQuarterRecord, hy: Option<f64>) -> CapitalStats {
            compute_capital(CapitalInput {
                rows: std::slice::from_ref(r),
                issuer: IssuerClass::GeneralCorporate,
                hy_oas_pct: hy,
                ..Default::default()
            })
        }
        let tier = |r: &SecXbrlQuarterRecord, hy| match mk(r, hy).refinancing {
            MetricValue::Computed { value, .. } => value.tier,
            other => panic!("expected computed refinancing, got {other:?}"),
        };
        assert_eq!(tier(&r, None), RefinancingTier::Elevated);
        assert_eq!(tier(&r, Some(5.5)), RefinancingTier::Stressed);
        assert_eq!(tier(&r, Some(3.2)), RefinancingTier::Elevated);

        r.total_debt_usd = Some(150.0);
        r.interest_expense_usd = Some(-20.0);
        assert_eq!(tier(&r, Some(3.2)), RefinancingTier::Comfortable);
        assert_eq!(tier(&r, Some(6.0)), RefinancingTier::Elevated);

        r.operating_income_usd = Some(-120.0);
        match mk(&r, None).refinancing {
            MetricValue::Unavailable { missing_inputs } => {
                assert_eq!(missing_inputs, vec!["positive_ebitda"]);
            }
            other => panic!("expected unavailable, got {other:?}"),
        }

        let reit = compute_capital(CapitalInput {
            rows: std::slice::from_ref(&r),
            issuer: IssuerClass::Reit,
            ..Default::default()
        });
        assert!(matches!(
            reit.refinancing,
            MetricValue::NotApplicable { .. }
        ));
    }

    #[test]
    fn waterfall_period_basis_distinguishes_ttm_from_fy_fallback() {
        let mut rows = vec![
            row("2025-03-31", "Q1"),
            row("2025-06-30", "Q2"),
            row("2025-09-30", "Q3"),
            row("2025-12-31", "Q4"),
        ];
        set(&mut rows[3], 100.0, 20.0);
        let mut fy_row = row("2025-12-31", "FY");
        set(&mut fy_row, 500.0, 100.0);
        rows.push(fy_row);
        let with_fy = compute_capital(CapitalInput {
            rows: &rows,
            issuer: IssuerClass::GeneralCorporate,
            ..Default::default()
        });
        assert!(with_fy.waterfall_ttm.is_computed());
        assert_eq!(with_fy.waterfall_period_basis, Some(PeriodBasis::LatestFy));

        let mut complete = vec![
            row("2025-03-31", "Q1"),
            row("2025-06-30", "Q2"),
            row("2025-09-30", "Q3"),
            row("2025-12-31", "Q4"),
        ];
        for r in &mut complete {
            set(r, 100.0, 20.0);
        }
        let ttm = compute_capital(CapitalInput {
            rows: &complete,
            issuer: IssuerClass::GeneralCorporate,
            ..Default::default()
        });
        assert!(ttm.waterfall_ttm.is_computed());
        assert_eq!(ttm.waterfall_period_basis, Some(PeriodBasis::Ttm4Q));
    }

    #[test]
    fn waterfall_rejects_missing_quarters_and_refinancing_falls_back_to_fy() {
        let mut rows = vec![
            row("2025-03-31", "Q1"),
            row("2025-06-30", "Q2"),
            row("2025-09-30", "Q3"),
            row("2025-12-31", "Q4"),
        ];
        set(&mut rows[3], 100.0, 20.0);
        let no_fy = compute_capital(CapitalInput {
            rows: &rows,
            issuer: IssuerClass::GeneralCorporate,
            ..Default::default()
        });
        assert!(matches!(
            no_fy.waterfall_ttm,
            MetricValue::Unavailable { .. }
        ));
        assert!(matches!(no_fy.refinancing, MetricValue::Unavailable { .. }));

        let mut fy_row = row("2025-12-31", "FY");
        set(&mut fy_row, 500.0, 100.0);
        fy_row.operating_income_usd = Some(200.0);
        fy_row.da_usd = Some(50.0);
        fy_row.total_debt_usd = Some(250.0);
        rows.push(fy_row);
        let with_fy = compute_capital(CapitalInput {
            rows: &rows,
            issuer: IssuerClass::GeneralCorporate,
            ..Default::default()
        });
        let wf = with_fy
            .waterfall_ttm
            .as_value()
            .expect("FY fallback waterfall");
        assert_eq!(
            wf.iter()
                .find(|s| s.label == "free_cash_flow")
                .and_then(|s| s.usd),
            Some(400.0)
        );
        assert!(with_fy.refinancing.is_computed());
    }

    #[test]
    fn exact_2x_and_halfx_splits_do_not_trigger_buyback_mirage_or_efficiency() {
        let quote = MarketQuoteRecord {
            symbol: "SPLT".into(),
            source: "finnhub".into(),
            price: 50.0,
            change: None,
            change_pct: None,
            high: None,
            low: None,
            open: None,
            prev_close: None,
            quote_ts: Some(1_700_000_000),
            updated_at: 1_700_000_000,
        };
        let mut fy24 = row("2024-12-31", "FY");
        set(&mut fy24, 500.0, 100.0);
        fy24.sbc_usd = Some(10.0);
        fy24.buybacks_usd = Some(-100.0);
        fy24.diluted_shares = Some(100.0);

        let mut fy25_2x = fy24.clone();
        fy25_2x.period_end = "2025-12-31".into();
        fy25_2x.diluted_shares = Some(200.0); // exact 2:1 split

        let cap_2x = compute_capital(CapitalInput {
            quote: Some(&quote),
            rows: &[fy24.clone(), fy25_2x],
            issuer: IssuerClass::GeneralCorporate,
            ..Default::default()
        });
        assert_eq!(
            cap_2x.buyback_efficiency,
            MetricValue::unavailable(&["us-gaap:StockRepurchasedDuringPeriodShares"])
        );
        let sy_2x = cap_2x.shareholder_yield.as_value().unwrap();
        assert_eq!(sy_2x.diluted_shares_yoy_delta_pct, None);
        assert!(!sy_2x.buyback_mirage);

        let mut fy25_half = fy24.clone();
        fy25_half.period_end = "2025-12-31".into();
        fy25_half.diluted_shares = Some(50.0); // exact 1:2 reverse split

        let cap_half = compute_capital(CapitalInput {
            quote: Some(&quote),
            rows: &[fy24, fy25_half],
            issuer: IssuerClass::GeneralCorporate,
            ..Default::default()
        });
        assert_eq!(
            cap_half.buyback_efficiency,
            MetricValue::unavailable(&["us-gaap:StockRepurchasedDuringPeriodShares"])
        );
        let sy_half = cap_half.shareholder_yield.as_value().unwrap();
        assert_eq!(sy_half.diluted_shares_yoy_delta_pct, None);
        assert!(!sy_half.buyback_mirage);
    }

    #[test]
    fn negative_da_and_cash_outflows_normalize_with_abs() {
        let mut r = row("2025-12-31", "FY");
        set(&mut r, 1_000.0, 100.0);
        r.operating_income_usd = Some(500.0);
        r.da_usd = Some(-100.0);
        r.total_debt_usd = Some(1_200.0);
        r.sbc_usd = Some(-50.0);
        r.buybacks_usd = Some(-200.0);
        r.dividends_paid_usd = Some(-75.0);
        r.acquisitions_usd = Some(-300.0);
        r.debt_repayment_usd = Some(-400.0);
        r.cash_change_usd = Some(-25.0);

        let cap = compute_capital(CapitalInput {
            rows: &[r],
            issuer: IssuerClass::GeneralCorporate,
            ..Default::default()
        });
        let steps = cap.waterfall_ttm.as_value().unwrap();
        let find = |label: &str| steps.iter().find(|s| s.label == label).and_then(|s| s.usd);
        assert_eq!(find("stock_based_compensation"), Some(50.0));
        assert_eq!(find("buybacks"), Some(200.0));
        assert_eq!(find("dividends_paid"), Some(75.0));
        assert_eq!(find("acquisitions"), Some(300.0));
        assert_eq!(find("debt_repayment"), Some(400.0));
        assert_eq!(find("net_cash_change"), Some(-25.0));
        let refi = cap.refinancing.as_value().unwrap();
        assert_eq!(refi.debt_ebitda.map(|v| (v * 100.0).round()), Some(200.0));
    }
}
