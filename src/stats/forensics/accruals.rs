use chrono::NaiveDate;

use crate::db::repo::{EquityDailyPriceRecord, SecXbrlQuarterRecord};

use super::super::classifications::{AccrualBand, BeneishZone, DilutionBand};
use super::super::issuers::{IssuerClass, MetricNullReason, MetricValue, PeriodBasis, Provenance};
use super::super::{round2, round4};
use super::helpers::{
    build_split_factor_map, consecutive_fy_pair, fiscal_period_label, fy, is_unadjusted_split_jump,
    normalized_diluted_shares, provenance, short_period_label, split_adjusted_shares, sum_4q_field,
    unavailable_fields,
};
use super::types::{
    BeneishComponents, BeneishProfile, DilutionProfile, SbcFcfProfile, SloanProfile,
};

pub(crate) const BENEISH_HYPERGROWTH_SGI_MIN: f64 = 1.50;
pub(crate) const BENEISH_HYPERGROWTH_SGI_BASELINE: f64 = 1.25;
pub(crate) const BENEISH_HYPERGROWTH_OCF_TO_NI_MIN: f64 = 0.70;
pub(crate) const BENEISH_HYPERGROWTH_TATA_CAP: f64 = 0.02;
pub(crate) const BENEISH_CLEAN_DSRI_MAX: f64 = 1.46;
pub(crate) const BENEISH_CLEAN_GMI_MAX: f64 = 1.19;
pub(crate) const BENEISH_CLEAN_AQI_MAX: f64 = 1.25;
pub(crate) const BENEISH_CLEAN_DEPI_MAX: f64 = 1.07;

pub(crate) fn compute_sbc_fcf(
    fy_rows: &[&SecXbrlQuarterRecord],
    fq: &[&SecXbrlQuarterRecord],
    issuer: IssuerClass,
    cik: Option<&str>,
) -> MetricValue<SbcFcfProfile> {
    if matches!(issuer, IssuerClass::BankOrInsurer | IssuerClass::Reit) {
        return MetricValue::not_applicable(issuer, "FCF");
    }
    let ttm_vals = (
        sum_4q_field(fq, |r| r.ocf_usd),
        sum_4q_field(fq, |r| r.capex_usd),
        sum_4q_field(fq, |r| r.sbc_usd),
        sum_4q_field(fq, |r| r.revenue_usd),
    );
    let (Some(ocf), Some(capex), Some(sbc), Some(rev)) = ttm_vals else {
        // Fall back to the latest FY figures when the quarterly window is incomplete.
        let Some(latest) = fy(fy_rows, 0) else {
            return unavailable_fields(&["ocf", "capex", "sbc", "revenue"]);
        };
        let (Some(ocf), Some(capex), Some(sbc), Some(rev)) = (
            latest.ocf_usd.filter(|v| v.is_finite()),
            latest.capex_usd.filter(|v| v.is_finite()),
            latest.sbc_usd.filter(|v| v.is_finite()),
            latest.revenue_usd.filter(|v| v.is_finite()),
        ) else {
            return unavailable_fields(&["ocf", "capex", "sbc", "revenue"]);
        };
        return finish_sbc_fcf(
            ocf,
            capex,
            sbc,
            rev,
            PeriodBasis::LatestFy,
            provenance(latest, &["ocf", "capex", "sbc", "revenue"], cik),
        );
    };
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
    let fcf_ttm_usd = round2(fcf);
    MetricValue::Computed {
        value: SbcFcfProfile {
            ocf_ttm_usd: round2(ocf),
            capex_ttm_usd: round2(capex),
            sbc_ttm_usd: round2(sbc),
            revenue_ttm_usd: round2(revenue),
            fcf_ttm_usd,
            sbc_adjusted_fcf_ttm_usd: round2(fcf - sbc),
            sbc_pct_ocf,
            sbc_pct_revenue: round2(sbc_pct_revenue),
            confidence_flags,
            period_basis: basis,
            fcf_negative: fcf_ttm_usd.is_finite() && fcf_ttm_usd < 0.0,
        },
        provenance,
    }
}

pub(crate) fn compute_dilution(
    fy_rows: &[&SecXbrlQuarterRecord],
    daily_prices: &[EquityDailyPriceRecord],
    cik: Option<&str>,
) -> MetricValue<DilutionProfile> {
    let split_map = build_split_factor_map(daily_prices);
    // Take the trailing contiguous suffix of annual rows with finite positive diluted shares
    // so one missing oldest FY does not discard a valid recent 3y/5y profile.
    let mut suffix_start = fy_rows.len();
    for (idx, r) in fy_rows.iter().enumerate().rev() {
        if normalized_diluted_shares(r).is_some() {
            suffix_start = idx;
        } else {
            break;
        }
    }
    let valid_fy = &fy_rows[suffix_start..];
    let mut split_adjusted = false;
    let mut truncated_by_unadjusted_split = false;
    let counts: Vec<f64> = valid_fy
        .iter()
        .filter_map(|r| {
            let raw = normalized_diluted_shares(r)?;
            let adj = split_adjusted_shares(r, "diluted_shares", raw, &split_map);
            if (adj - raw).abs() > 1e-6 {
                split_adjusted = true;
            }
            Some(adj)
        })
        .collect();
    if counts.len() < 3 {
        return unavailable_fields(&["diluted_shares"]);
    }
    // Split handling: a split-like ratio jump between consecutive annual counts means an
    // unadjusted split boundary; restrict CAGR windows to the consistent post-jump tail.
    let mut base = 0usize;
    for i in 1..counts.len() {
        if is_unadjusted_split_jump(counts[i], counts[i - 1]) {
            base = i;
            split_adjusted = true;
            truncated_by_unadjusted_split = true;
        }
    }
    let tail_rows = &valid_fy[base..];
    let tail = &counts[base..];
    let Some(&latest) = tail.last() else {
        return unavailable_fields(&["diluted_shares"]);
    };
    let latest_row = tail_rows[tail_rows.len() - 1];
    let cagr = |back: usize| -> Option<f64> {
        if back + 1 > tail.len() || latest <= 0.0 {
            return None;
        }
        let prior_row = tail_rows[tail_rows.len() - 1 - back];
        let prior = tail[tail.len() - 1 - back];
        if prior <= 0.0 {
            return None;
        }
        let ld = NaiveDate::parse_from_str(&latest_row.period_end, "%Y-%m-%d").ok()?;
        let pd = NaiveDate::parse_from_str(&prior_row.period_end, "%Y-%m-%d").ok()?;
        let days = (ld - pd).num_days();
        let min_days = (back as i64) * 330;
        let max_days = (back as i64) * 400;
        if !(min_days..=max_days).contains(&days) {
            return None;
        }
        let years = days as f64 / 365.25;
        Some(((latest / prior).powf(1.0 / years) - 1.0) * 100.0)
    };
    let cagr_3y = cagr(3).map(round2);
    let cagr_5y = cagr(5).map(round2);
    // 5-year net share change and buybacks require 6 split-free annual points spanning ~5y
    // (year 0 through year 5) so the 5 annual buyback flows match the 5-year share delta.
    let (net_change, gross_buybacks, cost_per_share) = if tail.len() >= 6 && cagr_5y.is_some() {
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
    let headline_cagr_pct = cagr_5y.or(cagr_3y);
    if truncated_by_unadjusted_split && headline_cagr_pct.is_none() {
        return MetricValue::unavailable(&["split_consistent_shares"]);
    }
    let headline_horizon_years = if cagr_5y.is_some() {
        Some(5)
    } else if cagr_3y.is_some() {
        Some(3)
    } else {
        None
    };
    let dilution_band = match headline_cagr_pct {
        Some(c) if c >= 5.0 => DilutionBand::ChronicDilution,
        Some(c) if c <= -1.0 => DilutionBand::Shrinking,
        _ => DilutionBand::Neutral,
    };
    MetricValue::Computed {
        value: DilutionProfile {
            diluted_share_cagr_3y_pct: cagr_3y,
            diluted_share_cagr_5y_pct: cagr_5y,
            net_share_change_5y_pct: net_change,
            gross_buybacks_5y_usd: gross_buybacks,
            net_cost_per_share_retired_usd: cost_per_share,
            split_adjusted,
            headline_cagr_pct,
            dilution_band,
            headline_horizon_years,
        },
        provenance: fy_rows
            .last()
            .and_then(|r| provenance(r, &["diluted_shares", "buybacks"], cik)),
    }
}

pub(crate) fn compute_sloan_with_quarters(
    all_rows: &[SecXbrlQuarterRecord],
    fy_rows: &[&SecXbrlQuarterRecord],
    fq: &[&SecXbrlQuarterRecord],
    issuer: IssuerClass,
    cik: Option<&str>,
) -> MetricValue<SloanProfile> {
    if issuer != IssuerClass::GeneralCorporate {
        return MetricValue::not_applicable(issuer, "Sloan accruals");
    }
    let latest_fy_end = fy(fy_rows, 0).map(|f| f.period_end.as_str());
    if fq.len() == 4
        && let Some(curr_q) = fq.last().copied()
        && latest_fy_end.is_none_or(|fy_end| curr_q.period_end.as_str() > fy_end)
        && let (Some(ni_ttm), Some(ocf_ttm), Some(ta_curr)) = (
            sum_4q_field(fq, |r| r.net_income_usd),
            sum_4q_field(fq, |r| r.ocf_usd),
            curr_q.total_assets_usd.filter(|v| v.is_finite()),
        )
    {
        let curr_date = NaiveDate::parse_from_str(&curr_q.period_end, "%Y-%m-%d").ok();
        let ta_prev = curr_date.and_then(|cd| {
            all_rows
                .iter()
                .filter(|r| {
                    r.total_assets_usd.is_some_and(f64::is_finite)
                        && NaiveDate::parse_from_str(&r.period_end, "%Y-%m-%d")
                            .is_ok_and(|pd| (330..=400).contains(&(cd - pd).num_days()))
                })
                .max_by_key(|r| {
                    (
                        r.fiscal_period == curr_q.fiscal_period,
                        r.fiscal_period != "FY",
                        r.period_end.as_str(),
                    )
                })
                .and_then(|r| r.total_assets_usd)
        });
        if let Some(prev_ta) = ta_prev {
            let avg_ta = 0.5 * (ta_curr + prev_ta);
            if ta_curr <= 0.0 || prev_ta <= 0.0 || avg_ta <= 0.0 {
                return MetricValue::NotApplicable {
                    reason: "average total assets is not positive".to_string(),
                };
            }
            let ratio = round4((ni_ttm - ocf_ttm) / avg_ta);
            let band = if ratio >= 0.10 {
                AccrualBand::High
            } else if ratio >= 0.05 {
                AccrualBand::Elevated
            } else {
                AccrualBand::Normal
            };
            return MetricValue::Computed {
                value: SloanProfile {
                    ratio,
                    net_income_usd: round2(ni_ttm),
                    ocf_usd: round2(ocf_ttm),
                    avg_total_assets_usd: round2(avg_ta),
                    ratio_pct: round2(ratio * 100.0),
                    band,
                    period_label: Some("TTM".to_string()),
                },
                provenance: provenance(curr_q, &["net_income", "ocf", "total_assets"], cik),
            };
        }
    }

    let mut fy_res = compute_sloan(fy_rows, issuer, cik);
    if let MetricValue::Computed {
        value: ref mut v, ..
    } = fy_res
        && let Some(latest) = fy(fy_rows, 0)
    {
        v.period_label = Some(fiscal_period_label(
            &latest.period_end,
            &latest.fiscal_period,
            all_rows,
        ));
    }
    fy_res
}

pub(crate) fn compute_sloan(
    fy_rows: &[&SecXbrlQuarterRecord],
    issuer: IssuerClass,
    cik: Option<&str>,
) -> MetricValue<SloanProfile> {
    if issuer != IssuerClass::GeneralCorporate {
        return MetricValue::not_applicable(issuer, "Sloan accruals");
    }
    let Some((latest, prev)) = consecutive_fy_pair(fy_rows) else {
        return unavailable_fields(&["total_assets"]);
    };
    let (Some(ni), Some(ocf), Some(ta_val), Some(ta_prev_val)) = (
        latest.net_income_usd.filter(|v| v.is_finite()),
        latest.ocf_usd.filter(|v| v.is_finite()),
        latest.total_assets_usd.filter(|v| v.is_finite()),
        prev.total_assets_usd.filter(|v| v.is_finite()),
    ) else {
        let missing: Vec<&str> = [
            latest
                .net_income_usd
                .is_none_or(|v| !v.is_finite())
                .then_some("net_income"),
            latest
                .ocf_usd
                .is_none_or(|v| !v.is_finite())
                .then_some("ocf"),
            latest
                .total_assets_usd
                .is_none_or(|v| !v.is_finite())
                .then_some("total_assets"),
            prev.total_assets_usd
                .is_none_or(|v| !v.is_finite())
                .then_some("total_assets"),
        ]
        .into_iter()
        .flatten()
        .collect();
        return unavailable_fields(&missing);
    };
    let avg_ta = 0.5 * (ta_val + ta_prev_val);
    if ta_val <= 0.0 || ta_prev_val <= 0.0 || avg_ta <= 0.0 {
        return MetricValue::NotApplicable {
            reason: "average total assets is not positive".to_string(),
        };
    }
    let ratio = round4((ni - ocf) / avg_ta);
    let band = if ratio >= 0.10 {
        AccrualBand::High
    } else if ratio >= 0.05 {
        AccrualBand::Elevated
    } else {
        AccrualBand::Normal
    };
    MetricValue::Computed {
        value: SloanProfile {
            ratio,
            net_income_usd: round2(ni),
            ocf_usd: round2(ocf),
            avg_total_assets_usd: round2(avg_ta),
            ratio_pct: round2(ratio * 100.0),
            band,
            period_label: Some(short_period_label(
                &latest.period_end,
                &latest.fiscal_period,
            )),
        },
        provenance: provenance(latest, &["net_income", "ocf", "total_assets"], cik),
    }
}

/// Beneish LVGI basis: `(CL + LTD) / TA` approximated by `TL / TA` when liabilities are
/// reported on one basis for both years, else `Debt / TA` for both.
fn beneish_leverage_pair(t: &SecXbrlQuarterRecord, p: &SecXbrlQuarterRecord) -> Option<(f64, f64)> {
    let ta = t.total_assets_usd.filter(|v| v.is_finite() && *v > 1.0)?;
    let pa = p.total_assets_usd.filter(|v| v.is_finite() && *v > 1.0)?;
    match (
        t.total_liabilities_usd
            .filter(|v| v.is_finite() && *v >= 0.0),
        p.total_liabilities_usd
            .filter(|v| v.is_finite() && *v >= 0.0),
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

#[expect(
    clippy::too_many_lines,
    reason = "legacy Beneish M-score evaluator predating complexity ratchet"
)]
pub(crate) fn compute_beneish(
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
    let ar_rev =
        |r: &SecXbrlQuarterRecord| pos_ratio(r.accounts_receivable_usd, r.revenue_usd, 1.0);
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
        let fin = |v: Option<f64>| v.is_some_and(f64::is_finite);
        let mut raw_missing: Vec<&str> = Vec::new();
        if !(fin(t.accounts_receivable_usd) && fin(p.accounts_receivable_usd)) {
            raw_missing.push("accounts_receivable");
        }
        if !(fin(t.revenue_usd) && fin(p.revenue_usd)) {
            raw_missing.push("revenue");
        }
        if !(fin(t.total_assets_usd) && fin(p.total_assets_usd)) {
            raw_missing.push("total_assets");
        }
        if !(fin(t.cogs_usd) && fin(p.cogs_usd)) {
            raw_missing.push("cogs");
        }
        if !(fin(t.sga_usd) && fin(p.sga_usd)) {
            raw_missing.push("sga");
        }
        if !(fin(t.da_usd) && fin(p.da_usd)) {
            raw_missing.push("da");
        }
        if !(fin(t.ppe_net_usd) && fin(p.ppe_net_usd)) {
            raw_missing.push("ppe_net");
        }
        if !(fin(t.current_assets_usd) && fin(p.current_assets_usd)) {
            raw_missing.push("current_assets");
        }
        if !fin(t.net_income_usd) {
            raw_missing.push("net_income");
        }
        if !fin(t.ocf_usd) {
            raw_missing.push("ocf");
        }
        if raw_missing.is_empty() {
            raw_missing.push("accounts_receivable");
        }
        return unavailable_fields(&raw_missing);
    }
    let (m_score, sgi_coeff) = match (
        components.dsri,
        components.gmi,
        components.aqi,
        components.sgi,
        components.depi,
        components.sgai,
        components.tata,
        components.lvgi,
    ) {
        (
            Some(dsri),
            Some(gmi),
            Some(aqi),
            Some(sgi),
            Some(depi),
            Some(sgai),
            Some(tata),
            Some(lvgi),
        ) => (
            Some(round4(
                -4.84 + 0.920 * dsri + 0.528 * gmi + 0.404 * aqi + 0.892 * sgi + 0.115 * depi
                    - 0.172 * sgai
                    + 4.679 * tata
                    - 0.327 * lvgi,
            )),
            0.892,
        ),
        (Some(dsri), Some(gmi), Some(aqi), Some(sgi), Some(depi), _, _, _) => (
            Some(round4(
                -6.065 + 0.823 * dsri + 0.906 * gmi + 0.593 * aqi + 0.717 * sgi + 0.107 * depi,
            )),
            0.717,
        ),
        _ => (None, 0.892),
    };
    let m_score_ex_hypergrowth = match (m_score, components.sgi) {
        (Some(m), Some(sgi)) if sgi >= BENEISH_HYPERGROWTH_SGI_MIN => {
            let sgi_adj = sgi_coeff * (sgi - BENEISH_HYPERGROWTH_SGI_BASELINE).max(0.0);
            let non_growth_clean = components.dsri.is_none_or(|x| x <= BENEISH_CLEAN_DSRI_MAX)
                && components.gmi.is_none_or(|x| x <= BENEISH_CLEAN_GMI_MAX)
                && components.aqi.is_none_or(|x| x <= BENEISH_CLEAN_AQI_MAX)
                && components.depi.is_none_or(|x| x <= BENEISH_CLEAN_DEPI_MAX);
            let high_cash_conv = match (t.net_income_usd, t.ocf_usd) {
                (Some(ni), Some(ocf))
                    if ni.is_finite() && ocf.is_finite() && ni > 0.0 && ocf > 0.0 =>
                {
                    ocf / ni >= BENEISH_HYPERGROWTH_OCF_TO_NI_MIN
                }
                _ => false,
            };
            let fy_sbc_adj_fcf_pos = match (t.ocf_usd, t.capex_usd, t.sbc_usd) {
                (Some(ocf), Some(capex), Some(sbc))
                    if ocf.is_finite() && capex.is_finite() && sbc.is_finite() =>
                {
                    ocf - capex.abs() - sbc > 0.0
                }
                _ => false,
            };
            let is_eight_var = components.sgai.is_some()
                && components.lvgi.is_some()
                && components.tata.is_some();
            // On asset-light high-SGI compounders, working-capital scaling inflates TATA = (NI - OCF)/TA
            // via tiny lagged TA; ablate only excess TATA above benign 0.02 when cash conversion and
            // post-SBC FCF confirm earnings are cash-backed and non-growth indices remain clean.
            let tata_adj = if is_eight_var
                && non_growth_clean
                && high_cash_conv
                && fy_sbc_adj_fcf_pos
            {
                components.tata.map_or(0.0, |tata| {
                    4.679 * (tata - BENEISH_HYPERGROWTH_TATA_CAP).max(0.0)
                })
            } else {
                0.0
            };
            Some(round4(m - sgi_adj - tata_adj))
        }
        _ => None,
    };
    let zone = match m_score {
        Some(m) if m > -1.49 => BeneishZone::ManipulationWindow,
        Some(m) if m > -1.78 => BeneishZone::GreyZone,
        Some(_) => BeneishZone::Clean,
        None => BeneishZone::Incomplete,
    };
    let null_reason = m_score.is_none().then(|| MetricNullReason::MissingXbrl {
        missing_inputs: missing.clone(),
    });
    MetricValue::Computed {
        value: BeneishProfile {
            components,
            m_score,
            m_score_ex_hypergrowth,
            missing_components: missing,
            // Amendment forms are the restatement vehicle: the newest filing
            // for an input period is an amended return, so the M-Score may
            // reflect restated figures rather than as-originally-reported.
            restated_inputs: t.form.ends_with("/A") || p.form.ends_with("/A"),
            zone,
            null_reason,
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

/// Evaluates whether a `quarterly_rows` slice provides an FCF denominator for TTM.
pub(crate) fn ttm_fcf_from_quarters(fq: &[&SecXbrlQuarterRecord]) -> Option<f64> {
    let ocf = sum_4q_field(fq, |r| r.ocf_usd)?;
    let capex = sum_4q_field(fq, |r| r.capex_usd.map(f64::abs))?;
    let fcf = ocf - capex;
    fcf.is_finite().then_some(fcf)
}
