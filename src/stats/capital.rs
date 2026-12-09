//! Capital allocation & balance-sheet survivability (Phase 4).
//!
//! Deterministic, offline arithmetic over persisted SEC XBRL facts:
//! (1) a TTM capital-deployment waterfall, (2) buyback efficiency (average
//! repurchase price vs. the current market price), and (3) refinancing stress
//! combining leverage/coverage with the prevailing FRED credit spreads
//! (`BAMLH0A0HYM2` HY OAS, `BAMLC0A0CM` IG OAS) passed in by the caller.
//!
//! Missing facts never coerce to `0.0`; sector-sensitive metrics are typed as
//! `MetricValue<T>` and return `NotApplicable` for `BankOrInsurer` / `Reit`.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::db::repo::{MarketQuoteRecord, SecXbrlQuarterRecord};

use super::forensics::{fy, opt, provenance, quarterly_rows, unavailable_fields};
use super::issuers::{IssuerClass, MetricValue, PeriodBasis};
use super::round2;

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
    pub tier: String,
}

#[derive(Debug, Clone, Copy)]
pub struct CapitalInput<'a> {
    pub quote: Option<&'a MarketQuoteRecord>,
    pub rows: &'a [SecXbrlQuarterRecord],
    pub issuer: IssuerClass,
    pub cik: Option<&'a str>,
    pub hy_oas_pct: Option<f64>,
    pub ig_oas_pct: Option<f64>,
}

#[must_use]
pub fn compute_capital(input: CapitalInput) -> CapitalStats {
    let mut fy_rows = input
        .rows
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .collect::<Vec<_>>();
    fy_rows.sort_by(|a, b| a.period_end.cmp(&b.period_end));
    let fq = quarterly_rows(input.rows);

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
            let ocf = recs
                .iter()
                .filter_map(|r| field(r, "ocf"))
                .sum::<f64>();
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
        let sum = recs.iter().filter_map(|r| field(r, key)).sum::<f64>();
        let any = recs.iter().any(|r| field(r, key).is_some());
        steps.push(WaterfallStep {
            label: (*label).to_string(),
            usd: if any { Some(round2(sum)) } else { None },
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

    // Match buyback spend to the exact share-count delta window, and reject splits.
    let has_split = |shares: &[f64]| -> bool {
        shares.windows(2).any(|w| {
            let r = w[1] / w[0];
            !(0.5..=2.0).contains(&r)
        })
    };
    let q_attempt = if fq.len() == 4 {
        let b: Option<f64> = fq[1..]
            .iter()
            .map(|r| r.buybacks_usd.filter(|v| v.is_finite()).map(f64::abs))
            .sum::<Option<f64>>()
            .filter(|v| v.is_finite());
        let sh: Option<Vec<f64>> = fq
            .iter()
            .map(|r| r.diluted_shares.filter(|v| v.is_finite() && *v > 0.0))
            .collect();
        if let Some(ref s) = sh
            && has_split(s)
        {
            return MetricValue::unavailable(&["split_consistent_shares"]);
        }
        let retired = sh.map(|s| s[0] - s[s.len() - 1]);
        match (b, retired) {
            (Some(b), Some(r)) => Some((b, r, fq.to_vec())),
            _ => None,
        }
    } else {
        None
    };

    let (buybacks, shares_retired, recs): (Option<f64>, Option<f64>, Vec<&SecXbrlQuarterRecord>) =
        if let Some((b, r, recs)) = q_attempt {
            (Some(b), Some(r), recs)
        } else if let Some((curr, prev)) = super::forensics::consecutive_fy_pair(fy_rows) {
            // Latest consecutive 1-year FY pair: 1 year of buyback spend over 1 year of share delta.
            let sh = match (prev.diluted_shares, curr.diluted_shares) {
                (Some(s0), Some(s1))
                    if s0.is_finite() && s1.is_finite() && s0 > 0.0 && s1 > 0.0 =>
                {
                    if has_split(&[s0, s1]) {
                        return MetricValue::unavailable(&["split_consistent_shares"]);
                    }
                    Some(s0 - s1)
                }
                _ => None,
            };
            (
                curr.buybacks_usd.filter(|v| v.is_finite()).map(f64::abs),
                sh,
                vec![prev, curr],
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
            missing.push("us-gaap:WeightedAverageNumberOfDilutedSharesOutstanding".to_string());
        }
        return MetricValue::Unavailable {
            missing_inputs: missing,
        };
    };
    if buybacks <= 0.0 || retired <= 0.0 {
        // Net dilution or no net repurchase: efficiency is not meaningful.
        return MetricValue::unavailable(&["net_share_reduction"]);
    }
    let avg_price = buybacks / retired;
    let prov = recs
        .last()
        .and_then(|r| provenance(r, &["buybacks", "diluted_shares"], cik));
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

fn compute_refinancing(
    fy_rows: &[&SecXbrlQuarterRecord],
    fq: &[&SecXbrlQuarterRecord],
    issuer: IssuerClass,
    input: CapitalInput,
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
        let da: Option<f64> = fq.iter().map(|r| r.da_usd).sum::<Option<f64>>();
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
            (Some(o), Some(d)) if o.is_finite() && d.is_finite() => Some(o + d),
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
        "stressed"
    } else if elevated_debt || spreads_wide {
        "elevated"
    } else {
        "comfortable"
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
            hy_oas_pct: input.hy_oas_pct.map(round2),
            ig_oas_pct: input.ig_oas_pct.map(round2),
            tier: tier.to_string(),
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
            quote: None,
            rows: std::slice::from_ref(&r1),
            issuer: IssuerClass::BankOrInsurer,
            cik: None,
            hy_oas_pct: None,
            ig_oas_pct: None,
        });
        let stats = compute_capital(CapitalInput {
            quote: None,
            rows: &[r1, r2, r3, r4],
            issuer: IssuerClass::GeneralCorporate,
            cik: Some("0000000000"),
            hy_oas_pct: None,
            ig_oas_pct: None,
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
        // Absent tags stay None (never coerced to 0).
        assert_eq!(
            wf.iter()
                .find(|s| s.label == "acquisitions")
                .and_then(|s| s.usd),
            None
        );
        // Bank issuer is NotApplicable for the whole waterfall.
        assert!(matches!(
            bank.waterfall_ttm,
            MetricValue::NotApplicable { .. }
        ));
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
        let shares = [1200.0, 1150.0, 1100.0, 1000.0];
        for (i, s) in shares.iter().enumerate() {
            let period = ["2025-03-31", "2025-06-30", "2025-09-30", "2025-12-31"][i];
            let fp = ["Q1", "Q2", "Q3", "Q4"][i];
            let mut r = row(period, fp);
            set(&mut r, 100.0, -10.0);
            r.buybacks_usd = Some(11_000.0); // $44,000 total across window
            r.diluted_shares = Some(*s);
            rows.push(r);
        }
        let stats = compute_capital(CapitalInput {
            quote: Some(&quote),
            rows: &rows,
            issuer: IssuerClass::GeneralCorporate,
            cik: None,
            hy_oas_pct: None,
            ig_oas_pct: None,
        });
        let eff = match &stats.buyback_efficiency {
            MetricValue::Computed { value, .. } => value,
            other => panic!("expected computed efficiency, got {other:?}"),
        };
        assert_eq!(eff.buybacks_ttm_usd, 33_000.0);
        assert_eq!(eff.shares_retired_ttm, 200.0);
        assert_eq!(eff.avg_repurchase_price_usd, 165.0);
        assert_eq!(eff.current_price_usd, 110.0);
        assert_eq!(eff.efficiency_pct, 66.67);

        // Net dilution -> Unavailable, no fabricated efficiency.
        let mut diluting = rows.clone();
        diluting[3].diluted_shares = Some(1500.0);
        let d = compute_capital(CapitalInput {
            quote: Some(&quote),
            rows: &diluting,
            issuer: IssuerClass::GeneralCorporate,
            cik: None,
            hy_oas_pct: None,
            ig_oas_pct: None,
        });
        match d.buyback_efficiency {
            MetricValue::Unavailable { ref missing_inputs } => {
                assert_eq!(missing_inputs, &["net_share_reduction".to_string()]);
            }
            other => panic!("expected unavailable, got {other:?}"),
        }

        // Missing quote -> Unavailable before any computation.
        let nq = compute_capital(CapitalInput {
            quote: None,
            rows: &rows,
            issuer: IssuerClass::GeneralCorporate,
            cik: None,
            hy_oas_pct: None,
            ig_oas_pct: None,
        });
        assert!(matches!(
            nq.buyback_efficiency,
            MetricValue::Unavailable { .. }
        ));

        // Bank issuer -> NotApplicable.
        let b = compute_capital(CapitalInput {
            quote: Some(&quote),
            rows: &rows,
            issuer: IssuerClass::BankOrInsurer,
            cik: None,
            hy_oas_pct: None,
            ig_oas_pct: None,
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
        r.da_usd = Some(30.0); // EBITDA 150
        r.interest_expense_usd = Some(-50.0); // coverage 3.0
        r.total_debt_usd = Some(600.0); // debt/EBITDA 4.0
        fn mk(r: &SecXbrlQuarterRecord, hy: Option<f64>) -> CapitalStats {
            compute_capital(CapitalInput {
                quote: None,
                rows: std::slice::from_ref(r),
                issuer: IssuerClass::GeneralCorporate,
                cik: None,
                hy_oas_pct: hy,
                ig_oas_pct: None,
            })
        }
        let tier = |r: &SecXbrlQuarterRecord, hy| match mk(r, hy).refinancing {
            MetricValue::Computed { value, .. } => value.tier,
            other => panic!("expected computed refinancing, got {other:?}"),
        };
        // 4.0x leverage alone -> elevated.
        assert_eq!(tier(&r, None), "elevated");
        // Wide HY spreads (>5%) + elevated leverage -> stressed.
        assert_eq!(tier(&r, Some(5.5)), "stressed");
        // Tight spreads keep it elevated.
        assert_eq!(tier(&r, Some(3.2)), "elevated");

        // Comfortable: low leverage, strong coverage.
        r.total_debt_usd = Some(150.0); // 1.0x
        r.interest_expense_usd = Some(-20.0); // coverage 7.5
        assert_eq!(tier(&r, Some(3.2)), "comfortable");
        // But wide spreads alone still elevate it.
        assert_eq!(tier(&r, Some(6.0)), "elevated");

        // Negative EBITDA -> Unavailable, never fabricated.
        r.operating_income_usd = Some(-120.0);
        match mk(&r, None).refinancing {
            MetricValue::Unavailable { missing_inputs } => {
                assert_eq!(missing_inputs, vec!["positive_ebitda"]);
            }
            other => panic!("expected unavailable, got {other:?}"),
        }

        // REIT -> NotApplicable.
        let reit = compute_capital(CapitalInput {
            quote: None,
            rows: std::slice::from_ref(&r),
            issuer: IssuerClass::Reit,
            cik: None,
            hy_oas_pct: None,
            ig_oas_pct: None,
        });
        assert!(matches!(
            reit.refinancing,
            MetricValue::NotApplicable { .. }
        ));
    }

    #[test]
    fn waterfall_period_basis_distinguishes_ttm_from_fy_fallback() {
        // Incomplete quarterly window (Q1-Q3 lack OCF/CapEx) + complete FY row:
        // the waterfall falls back to FY and must say so.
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
            quote: None,
            rows: &rows,
            issuer: IssuerClass::GeneralCorporate,
            cik: None,
            hy_oas_pct: None,
            ig_oas_pct: None,
        });
        assert!(with_fy.waterfall_ttm.is_computed());
        assert_eq!(with_fy.waterfall_period_basis, Some(PeriodBasis::LatestFy));

        // Four complete quarters: true TTM basis.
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
            quote: None,
            rows: &complete,
            issuer: IssuerClass::GeneralCorporate,
            cik: None,
            hy_oas_pct: None,
            ig_oas_pct: None,
        });
        assert!(ttm.waterfall_ttm.is_computed());
        assert_eq!(ttm.waterfall_period_basis, Some(PeriodBasis::Ttm4Q));
    }

    #[test]
    fn waterfall_rejects_missing_quarters_and_refinancing_falls_back_to_fy() {
        // 4 quarterly rows where Q1-Q3 lack OCF/CapEx and all quarters lack D&A,
        // alongside a complete FY 10-K row -> waterfall and refinancing both fall back to FY.
        let mut rows = vec![
            row("2025-03-31", "Q1"),
            row("2025-06-30", "Q2"),
            row("2025-09-30", "Q3"),
            row("2025-12-31", "Q4"),
        ];
        set(&mut rows[3], 100.0, 20.0);
        let no_fy = compute_capital(CapitalInput {
            quote: None,
            rows: &rows,
            issuer: IssuerClass::GeneralCorporate,
            cik: None,
            hy_oas_pct: None,
            ig_oas_pct: None,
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
            quote: None,
            rows: &rows,
            issuer: IssuerClass::GeneralCorporate,
            cik: None,
            hy_oas_pct: None,
            ig_oas_pct: None,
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
}
