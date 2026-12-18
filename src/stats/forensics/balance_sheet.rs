use chrono::NaiveDate;

use crate::db::repo::{EquityDailyPriceRecord, SecXbrlQuarterRecord};

use super::super::issuers::{IssuerClass, MetricValue};
use super::super::{median, round2};
use super::helpers::{
    build_split_factor_map, consecutive_fy_pair, fiscal_period_label, fy, is_unadjusted_split_jump,
    normalized_diluted_shares, provenance, split_adjusted_shares, unavailable_fields,
};
use super::types::{
    BalanceSheetDeltaProfile, PiotroskiComponents, PiotroskiProfile, RoicProfile,
    WorkingCapitalDivergenceProfile,
};

/// Default statutory tax rate fallback when effective tax rate inputs are absent.
const STATUTORY_TAX_RATE: f64 = 0.21;
const NOPAT_PROXY_NOTE: &str = "nopat = ebit * (1 - effective tax rate clamped to [0%, 35%]; 21% statutory fallback); ASC 842 operating leases excluded from IC to match GAAP EBIT";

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

/// Piotroski F_ΔTURN basis: strips idle net excess cash `(cash - debt - 2% rev).max(0)` from
/// Total Assets consistently on both years when cash and debt are reported and operating assets
/// remain above 10% of Total Assets, preventing net-cash accumulation from penalizing turnover.
fn piotroski_turnover_pair(
    t: &SecXbrlQuarterRecord,
    p: &SecXbrlQuarterRecord,
) -> Option<(f64, f64)> {
    let rev_t = t.revenue_usd.filter(|v| v.is_finite())?;
    let rev_p = p.revenue_usd.filter(|v| v.is_finite())?;
    let ta_t = t.total_assets_usd.filter(|v| v.is_finite() && *v > 1.0)?;
    let ta_p = p.total_assets_usd.filter(|v| v.is_finite() && *v > 1.0)?;
    let op_assets = |r: &SecXbrlQuarterRecord, rev: f64, ta: f64| -> Option<f64> {
        let cash = r.cash_st_inv_usd.filter(|v| v.is_finite() && *v >= 0.0)?;
        let debt = r.total_debt_usd.filter(|v| v.is_finite() && *v >= 0.0)?;
        let operating_cash = 0.02 * rev.max(0.0);
        let net_excess_cash = (cash - debt - operating_cash).max(0.0);
        let op = ta - net_excess_cash;
        (op.is_finite() && op > 1.0 && op > 0.10 * ta).then_some(op)
    };
    let (denom_t, denom_p) = match (op_assets(t, rev_t, ta_t), op_assets(p, rev_p, ta_p)) {
        (Some(ot), Some(op)) => (ot, op),
        _ => (ta_t, ta_p),
    };
    Some((rev_t / denom_t, rev_p / denom_p))
}

pub(crate) fn compute_piotroski(
    fy_rows: &[&SecXbrlQuarterRecord],
    issuer: IssuerClass,
    daily_prices: &[EquityDailyPriceRecord],
    cik: Option<&str>,
) -> MetricValue<PiotroskiProfile> {
    if issuer != IssuerClass::GeneralCorporate {
        return MetricValue::not_applicable(issuer, "Piotroski F-Score");
    }
    let Some((t, p)) = consecutive_fy_pair(fy_rows) else {
        return unavailable_fields(&["net_income", "ocf", "total_assets"]);
    };
    let split_map = build_split_factor_map(daily_prices);
    let p2 = NaiveDate::parse_from_str(&p.period_end, "%Y-%m-%d")
        .ok()
        .and_then(|pd| {
            fy_rows.iter().rev().copied().find(|r| {
                NaiveDate::parse_from_str(&r.period_end, "%Y-%m-%d")
                    .ok()
                    .is_some_and(|d| (330..=400).contains(&(pd - d).num_days()))
            })
        });
    let roa = |curr: &SecXbrlQuarterRecord, prev: Option<&SecXbrlQuarterRecord>| -> Option<f64> {
        let ni = curr.net_income_usd.filter(|v| v.is_finite())?;
        let ta = curr
            .total_assets_usd
            .filter(|v| v.is_finite() && *v > 1.0)?;
        let denom =
            match prev.and_then(|pr| pr.total_assets_usd.filter(|v| v.is_finite() && *v > 1.0)) {
                Some(pa) => (ta + pa) / 2.0,
                None => ta,
            };
        Some(ni / denom)
    };
    let p2_has_assets = p2
        .and_then(|r| r.total_assets_usd.filter(|v| v.is_finite() && *v > 1.0))
        .is_some();
    let roa_t_avg = roa(t, Some(p));
    let (roa_cmp_t, roa_cmp_p) = if p2_has_assets {
        (roa_t_avg, roa(p, p2))
    } else {
        (roa(t, None), roa(p, None))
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
    let cmp_up = |a: Option<f64>, b: Option<f64>| {
        a.zip(b)
            .filter(|(a, b)| a.is_finite() && b.is_finite())
            .map(|(a, b)| a > b)
    };
    let no_dilution = match (normalized_diluted_shares(t), normalized_diluted_shares(p)) {
        (Some(raw_a), Some(raw_b)) => {
            let a = split_adjusted_shares(t, "diluted_shares", raw_a, &split_map);
            let b = split_adjusted_shares(p, "diluted_shares", raw_b, &split_map);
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
        roa_positive: roa_t_avg.map(|v| v > 0.0),
        cfo_positive: t.ocf_usd.filter(|v| v.is_finite()).map(|v| v > 0.0),
        roa_improving: cmp_up(roa_cmp_t, roa_cmp_p),
        accruals_quality: match (t.ocf_usd, t.net_income_usd) {
            (Some(o), Some(n)) if o.is_finite() && n.is_finite() => Some(o > n),
            _ => None,
        },
        leverage_decreasing: piotroski_leverage_pair(t, p)
            .map(|(lt, lp)| lt < lp || (lt == 0.0 && lp == 0.0)),
        liquidity_improving: cmp_up(current_ratio(t), current_ratio(p)),
        margin_improving: cmp_up(gross_margin(t), gross_margin(p)),
        turnover_improving: piotroski_turnover_pair(t, p)
            .filter(|(a, b)| a.is_finite() && b.is_finite())
            .map(|(a, b)| a > b),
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
        if !fin(t.ocf_usd) {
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
        if !(normalized_diluted_shares(t).is_some() && normalized_diluted_shares(p).is_some()) {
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
    let stretch_pct = |item_t: Option<f64>,
                       item_p: Option<f64>,
                       base_t: Option<f64>,
                       base_p: Option<f64>|
     -> Option<f64> {
        let it = item_t.filter(|v| v.is_finite() && *v >= 0.0)?;
        let ip = item_p.filter(|v| v.is_finite() && *v > 0.0)?;
        let bt = base_t.filter(|v| v.is_finite() && *v > 0.0)?;
        let bp = base_p.filter(|v| v.is_finite() && *v > 0.0)?;
        let v = ((it / bt) / (ip / bp) - 1.0) * 100.0;
        v.is_finite().then(|| round2(v))
    };
    let delta_days = |item_t: Option<f64>,
                      item_p: Option<f64>,
                      base_t: Option<f64>,
                      base_p: Option<f64>,
                      period_days: f64|
     -> Option<f64> {
        let it = item_t.filter(|v| v.is_finite() && *v >= 0.0)?;
        let ip = item_p.filter(|v| v.is_finite() && *v > 0.0)?;
        let bt = base_t.filter(|v| v.is_finite() && *v > 0.0)?;
        let bp = base_p.filter(|v| v.is_finite() && *v > 0.0)?;
        let d = ((it / bt) - (ip / bp)) * period_days;
        d.is_finite().then(|| round2(d))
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
    } else if let Some((t, p)) = consecutive_fy_pair(fy_rows) {
        (t, p)
    } else {
        return unavailable_fields(&["accounts_receivable", "revenue"]);
    };

    let Some(ar_stretch) = stretch_pct(
        t.accounts_receivable_usd,
        p.accounts_receivable_usd,
        t.revenue_usd,
        p.revenue_usd,
    ) else {
        return unavailable_fields(&["accounts_receivable", "revenue"]);
    };
    let inv_stretch_rev = stretch_pct(
        t.inventory_usd,
        p.inventory_usd,
        t.revenue_usd,
        p.revenue_usd,
    );
    let inv_stretch_cogs = stretch_pct(t.inventory_usd, p.inventory_usd, t.cogs_usd, p.cogs_usd);
    let period_days = if t.fiscal_period == "FY" {
        365.0
    } else {
        91.25
    };
    let delta_dso_days = delta_days(
        t.accounts_receivable_usd,
        p.accounts_receivable_usd,
        t.revenue_usd,
        p.revenue_usd,
        period_days,
    );
    let delta_dio_days = delta_days(
        t.inventory_usd,
        p.inventory_usd,
        t.cogs_usd,
        p.cogs_usd,
        period_days,
    );
    let is_divergent = is_ar_wc_divergent_vals(
        ar_stretch,
        delta_dso_days,
        WC_DIVERGENCE_MIN_STRETCH_PCT,
        WC_DIVERGENCE_MIN_DAYS,
    ) || is_inv_wc_divergent_vals(
        inv_stretch_rev,
        delta_dio_days,
        WC_DIVERGENCE_MIN_STRETCH_PCT,
        WC_DIVERGENCE_MIN_DAYS,
    );
    MetricValue::Computed {
        value: WorkingCapitalDivergenceProfile {
            ar_stretch_pct: ar_stretch,
            inventory_stretch_vs_revenue_pct: inv_stretch_rev,
            inventory_stretch_vs_cogs_pct: inv_stretch_cogs,
            delta_dso_days,
            delta_dio_days,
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

/// Joint working-capital divergence cutoffs: require both multiplicative stretch >= 15.0%
/// and DSO/DIO expansion >= 5.0 days to filter out low-base calendar noise.
pub(crate) const WC_DIVERGENCE_MIN_STRETCH_PCT: f64 = 15.0;
pub(crate) const WC_DIVERGENCE_MIN_DAYS: f64 = 5.0;

pub(crate) fn is_ar_wc_divergent_vals(
    ar_stretch_pct: f64,
    delta_dso_days: Option<f64>,
    min_stretch_pct: f64,
    min_days: f64,
) -> bool {
    ar_stretch_pct.is_finite()
        && ar_stretch_pct >= min_stretch_pct
        && delta_dso_days.is_some_and(|d| d.is_finite() && d >= min_days)
}

pub(crate) fn is_inv_wc_divergent_vals(
    inv_stretch_pct: Option<f64>,
    delta_dio_days: Option<f64>,
    min_stretch_pct: f64,
    min_days: f64,
) -> bool {
    inv_stretch_pct.is_some_and(|g| g.is_finite() && g >= min_stretch_pct)
        && delta_dio_days.is_some_and(|d| d.is_finite() && d >= min_days)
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
    enum IcStatus {
        Valid(f64),
        NonPositiveOrTiny,
        MissingInputs,
    }
    let invested_status = |r: &SecXbrlQuarterRecord| -> IcStatus {
        let Some(td) = r.total_debt_usd.filter(|v| v.is_finite() && *v >= 0.0) else {
            return IcStatus::MissingInputs;
        };
        let Some(eq) = r.equity_usd.filter(|v| v.is_finite()) else {
            return IcStatus::MissingInputs;
        };
        let Some(cash) = r.cash_st_inv_usd.filter(|v| v.is_finite() && *v >= 0.0) else {
            return IcStatus::MissingInputs;
        };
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
        let meets_ta_floor = r
            .total_assets_usd
            .filter(|ta| ta.is_finite() && *ta > 1.0)
            .is_none_or(|ta| ic >= 0.02 * ta);
        if ic.is_finite() && ic > 0.0 && meets_ta_floor {
            IcStatus::Valid(ic)
        } else {
            IcStatus::NonPositiveOrTiny
        }
    };
    let invested = |r: &SecXbrlQuarterRecord| -> Option<f64> {
        match invested_status(r) {
            IcStatus::Valid(ic) => Some(ic),
            _ => None,
        }
    };
    let nopat_of = |r: &SecXbrlQuarterRecord| -> Option<f64> {
        let ebit = r.operating_income_usd.filter(|v| v.is_finite())?;
        let tax_rate = match (
            r.tax_expense_usd.filter(|v| v.is_finite()),
            r.pretax_income_usd.filter(|v| v.is_finite() && *v > 1.0),
        ) {
            (Some(tax), Some(pretax)) => (tax / pretax).clamp(0.0, 0.35),
            _ => STATUTORY_TAX_RATE,
        };
        Some(if ebit > 0.0 {
            ebit * (1.0 - tax_rate)
        } else {
            ebit
        })
    };
    let mut annual: Vec<(String, f64)> = Vec::new();
    let mut prev_fy_ic: Option<(NaiveDate, f64)> = None;
    let mut nonpos_or_tiny_ic_count = 0usize;
    for r in fy_rows {
        let status = invested_status(r);
        let ic_end = match status {
            IcStatus::Valid(ic) => Some(ic),
            IcStatus::NonPositiveOrTiny => {
                if r.operating_income_usd.is_some_and(f64::is_finite) {
                    nonpos_or_tiny_ic_count += 1;
                }
                None
            }
            IcStatus::MissingInputs => None,
        };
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
        if nonpos_or_tiny_ic_count >= 2 {
            return MetricValue::NotApplicable {
                reason: "invested capital is non-positive or near-zero (<2% of total assets)"
                    .to_string(),
            };
        }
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
                &["operating_income", "equity", "total_debt", "cash_st_inv"],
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
            .then_with(|| (b.fiscal_period == "FY").cmp(&(a.fiscal_period == "FY")))
            .then_with(|| a.fiscal_period.cmp(&b.fiscal_period))
    });
    let Some(&curr) = candidates.first() else {
        return unavailable_fields(&["total_debt", "operating_lease_liability"]);
    };

    let curr_date = NaiveDate::parse_from_str(&curr.period_end, "%Y-%m-%d").ok();
    let mut fy_candidates: Vec<&SecXbrlQuarterRecord> = candidates
        .iter()
        .copied()
        .filter(|r| {
            r.fiscal_period == "FY"
                && r.period_end < curr.period_end
                && curr_date.is_none_or(|cd| {
                    NaiveDate::parse_from_str(&r.period_end, "%Y-%m-%d")
                        .is_ok_and(|d| (cd - d).num_days() <= 400)
                })
        })
        .collect();
    fy_candidates.sort_by(|a, b| b.period_end.cmp(&a.period_end));

    let baseline = if matches!(curr.fiscal_period.as_str(), "FY" | "Q4") {
        fy_candidates.first().copied()
    } else {
        fy_candidates.first().copied().or_else(|| {
            let cd = curr_date?;
            candidates.iter().copied().find(|r| {
                r.period_end < curr.period_end
                    && r.fiscal_period == curr.fiscal_period
                    && NaiveDate::parse_from_str(&r.period_end, "%Y-%m-%d")
                        .is_ok_and(|d| (330..=400).contains(&(cd - d).num_days()))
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
                    let pct = (pv > 1.0).then(|| round2(((cv - pv) / pv) * 100.0));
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
