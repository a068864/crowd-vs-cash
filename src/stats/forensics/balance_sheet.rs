use chrono::NaiveDate;

use crate::db::repo::SecXbrlQuarterRecord;

use super::super::issuers::{IssuerClass, MetricValue};
use super::super::{median, round2};
use super::helpers::{
    consecutive_fy_pair, fiscal_period_label, fy, is_unadjusted_split_jump, provenance,
    unavailable_fields,
};
use super::types::{
    BalanceSheetDeltaProfile, PiotroskiComponents, PiotroskiProfile, RoicProfile,
    WorkingCapitalDivergenceProfile,
};

/// NOPAT proxy: operating income * (1 - 21% US statutory tax rate) for positive EBIT.
/// Cash taxes are not reliably tagged in `companyfacts`; documented simplification.
const STATUTORY_TAX_RATE: f64 = 0.21;
const NOPAT_PROXY_NOTE: &str = "nopat proxy = operating income * (1 - 21% statutory tax rate); cash taxes not tagged; ASC 842 operating leases excluded from IC to match GAAP EBIT";

/// Piotroski F_ΔLEVER basis: prefers financial debt (`total_debt_usd / TA`) over
/// total liabilities (`total_liabilities_usd / TA`) so operating-liability growth
/// (AP, deferred revenue) does not masquerade as rising financial leverage.
fn piotroski_leverage_pair(
    t: &SecXbrlQuarterRecord,
    p: &SecXbrlQuarterRecord,
) -> Option<(f64, f64)> {
    let ta = t.total_assets_usd.filter(|v| v.is_finite() && *v > 1.0)?;
    let pa = p.total_assets_usd.filter(|v| v.is_finite() && *v > 1.0)?;
    match (
        t.total_debt_usd.filter(|v| v.is_finite() && *v >= 0.0),
        p.total_debt_usd.filter(|v| v.is_finite() && *v >= 0.0),
    ) {
        (Some(td), Some(pd)) => Some((td / ta, pd / pa)),
        _ => match (
            t.total_liabilities_usd
                .filter(|v| v.is_finite() && *v >= 0.0),
            p.total_liabilities_usd
                .filter(|v| v.is_finite() && *v >= 0.0),
        ) {
            (Some(tl), Some(pl)) => Some((tl / ta, pl / pa)),
            _ => None,
        },
    }
}

pub(crate) fn compute_piotroski(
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
            // Unadjusted split-like ratio jump makes YoY share comparison invalid.
            if is_unadjusted_split_jump(a, b) {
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
    let score: i64 = [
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
    let available_i64 = available as i64;
    let is_weak = score <= 3 && (available_i64 == 9 || score + (9 - available_i64) <= 3);
    MetricValue::Computed {
        value: PiotroskiProfile {
            components,
            score,
            available_components: available_i64,
            latest_period_end: t.period_end.clone(),
            prior_period_end: p.period_end.clone(),
            is_weak,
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

pub(crate) fn compute_wc_divergence(
    all_rows: &[SecXbrlQuarterRecord],
    fy_rows: &[&SecXbrlQuarterRecord],
    issuer: IssuerClass,
    cik: Option<&str>,
) -> MetricValue<WorkingCapitalDivergenceProfile> {
    if issuer != IssuerClass::GeneralCorporate {
        return MetricValue::not_applicable(issuer, "working-capital divergence");
    }
    let growth = |now: Option<f64>, prior: Option<f64>| match (now, prior) {
        (Some(n), Some(pr)) if pr.is_finite() && pr > 0.0 && n.is_finite() => {
            Some((n - pr) / pr * 100.0)
        }
        _ => None,
    };

    let latest_fy_end = fy(fy_rows, 0).map(|f| f.period_end.as_str());
    let mut q_candidates: Vec<&SecXbrlQuarterRecord> = all_rows
        .iter()
        .filter(|r| {
            r.fiscal_period != "FY"
                && latest_fy_end.is_none_or(|fy_end| r.period_end.as_str() > fy_end)
                && r.accounts_receivable_usd.is_some_and(f64::is_finite)
                && r.revenue_usd.is_some_and(|v| v.is_finite() && v > 0.0)
        })
        .collect();
    q_candidates.sort_by(|a, b| b.period_end.cmp(&a.period_end));

    let quarterly_pair = q_candidates.into_iter().find_map(|curr_q| {
        let curr_date = NaiveDate::parse_from_str(&curr_q.period_end, "%Y-%m-%d").ok()?;
        let prev_q = all_rows
            .iter()
            .filter(|r| {
                r.fiscal_period == curr_q.fiscal_period
                    && r.accounts_receivable_usd
                        .is_some_and(|v| v.is_finite() && v > 0.0)
                    && r.revenue_usd.is_some_and(|v| v.is_finite() && v > 0.0)
                    && NaiveDate::parse_from_str(&r.period_end, "%Y-%m-%d")
                        .is_ok_and(|pd| (330..=400).contains(&(curr_date - pd).num_days()))
            })
            .max_by(|a, b| a.period_end.cmp(&b.period_end))?;
        Some((curr_q, prev_q))
    });

    let (t, p) = if let Some(pair) = quarterly_pair {
        pair
    } else if let (Some(t), Some(p)) = (fy(fy_rows, 0), fy(fy_rows, 1)) {
        (t, p)
    } else {
        return unavailable_fields(&["accounts_receivable", "revenue"]);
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
    let ar_spread = round2(ar_g - rev_g);
    let inv_rev_spread = inv_g.map(|g| round2(g - rev_g));
    let inv_cogs_spread = inv_g.zip(cogs_g).map(|(g, cg)| round2(g - cg));
    let is_divergent = ar_spread >= 10.0 || inv_rev_spread.is_some_and(|g| g >= 10.0);
    MetricValue::Computed {
        value: WorkingCapitalDivergenceProfile {
            ar_growth_minus_revenue_pp: ar_spread,
            inventory_growth_minus_revenue_pp: inv_rev_spread,
            inventory_growth_minus_cogs_pp: inv_cogs_spread,
            is_divergent,
            period_basis: Some(format!(
                "{} YoY",
                fiscal_period_label(&t.period_end, &t.fiscal_period, all_rows)
            )),
        },
        provenance: provenance(
            t,
            &["accounts_receivable", "inventory", "revenue", "cogs"],
            cik,
        ),
    }
}

pub(crate) fn compute_roic(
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
            (Some((pd, pic)), Some(cd), Some(cic))
                if (330..=400).contains(&(cd - pd).num_days()) =>
            {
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
    let is_compounding_moat = roic_5y_median.is_some_and(|r| r >= 15.0);
    MetricValue::Computed {
        value: RoicProfile {
            annual,
            roic_5y_median_pct: roic_5y_median,
            roiic_3y_pct: roiic(3),
            roiic_5y_pct: roiic(5),
            note: NOPAT_PROXY_NOTE.to_string(),
            is_compounding_moat,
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

pub(crate) fn compute_balance_sheet_delta(
    rows: &[SecXbrlQuarterRecord],
    issuer: IssuerClass,
    cik: Option<&str>,
) -> MetricValue<BalanceSheetDeltaProfile> {
    if issuer == IssuerClass::BankOrInsurer {
        return MetricValue::not_applicable(issuer, "balance sheet debt/lease delta");
    }
    let has_bs_item = |r: &SecXbrlQuarterRecord| {
        r.total_debt_usd.is_some_and(f64::is_finite)
            || r.operating_lease_liability_usd.is_some_and(f64::is_finite)
    };
    let mut candidates: Vec<&SecXbrlQuarterRecord> =
        rows.iter().filter(|r| has_bs_item(r)).collect();
    candidates.sort_by(|a, b| {
        b.period_end
            .cmp(&a.period_end)
            .then_with(|| (a.fiscal_period == "FY").cmp(&(b.fiscal_period == "FY")))
            .then_with(|| a.fiscal_period.cmp(&b.fiscal_period))
    });
    let Some(&curr) = candidates.first() else {
        return unavailable_fields(&["total_debt", "operating_lease_liability"]);
    };

    let mut fy_candidates: Vec<&SecXbrlQuarterRecord> = candidates
        .iter()
        .copied()
        .filter(|r| r.fiscal_period == "FY" && r.period_end < curr.period_end)
        .collect();
    fy_candidates.sort_by(|a, b| b.period_end.cmp(&a.period_end));

    let baseline = if matches!(curr.fiscal_period.as_str(), "FY" | "Q4") {
        fy_candidates.first().copied()
    } else {
        fy_candidates.first().copied().or_else(|| {
            let curr_date = NaiveDate::parse_from_str(&curr.period_end, "%Y-%m-%d").ok()?;
            candidates.iter().copied().find(|r| {
                r.period_end < curr.period_end
                    && r.fiscal_period == curr.fiscal_period
                    && NaiveDate::parse_from_str(&r.period_end, "%Y-%m-%d")
                        .is_ok_and(|d| (330..=400).contains(&(curr_date - d).num_days()))
            })
        })
    };
    let Some(prev) = baseline else {
        return unavailable_fields(&["total_debt", "operating_lease_liability"]);
    };

    let calc_pair =
        |c: Option<f64>, p: Option<f64>| -> (Option<f64>, Option<f64>, Option<f64>, Option<f64>) {
            match (c.filter(|v| v.is_finite()), p.filter(|v| v.is_finite())) {
                (Some(cv), Some(pv)) => {
                    let delta = round2(cv - pv);
                    let pct = (pv.abs() > 1.0).then(|| round2(((cv - pv) / pv) * 100.0));
                    (Some(round2(cv)), Some(round2(pv)), Some(delta), pct)
                }
                _ => (None, None, None, None),
            }
        };

    let (gross_debt_curr_usd, gross_debt_prev_usd, gross_debt_delta_usd, gross_debt_delta_pct) =
        calc_pair(curr.total_debt_usd, prev.total_debt_usd);
    let (
        operating_lease_curr_usd,
        operating_lease_prev_usd,
        operating_lease_delta_usd,
        operating_lease_delta_pct,
    ) = calc_pair(
        curr.operating_lease_liability_usd,
        prev.operating_lease_liability_usd,
    );

    if gross_debt_delta_usd.is_none() && operating_lease_delta_usd.is_none() {
        return unavailable_fields(&["total_debt", "operating_lease_liability"]);
    }

    let current_period_label = fiscal_period_label(&curr.period_end, &curr.fiscal_period, rows);
    let baseline_period_label = fiscal_period_label(&prev.period_end, &prev.fiscal_period, rows);
    let comparison_label = format!("{current_period_label} vs {baseline_period_label}");

    MetricValue::Computed {
        value: BalanceSheetDeltaProfile {
            current_period_end: curr.period_end.clone(),
            current_period_label,
            baseline_period_end: prev.period_end.clone(),
            baseline_period_label,
            comparison_label,
            gross_debt_curr_usd,
            gross_debt_prev_usd,
            gross_debt_delta_usd,
            gross_debt_delta_pct,
            operating_lease_curr_usd,
            operating_lease_prev_usd,
            operating_lease_delta_usd,
            operating_lease_delta_pct,
        },
        provenance: provenance(curr, &["total_debt", "operating_lease_liability"], cik),
    }
}
