//! Accounting forensics & value-trap defense (Phase 1).
//!
//! All arithmetic is deterministic and offline: inputs are persisted SEC XBRL facts
//! (`SecXbrlQuarterRecord`). Sector-sensitive metrics are typed as
//! `MetricValue<T>` and structurally return `NotApplicable` for
//! `IssuerClass::BankOrInsurer` / `Reit` where the accounting makes them meaningless.
//! Missing facts never coerce to `0.0`.
mod accruals;
mod balance_sheet;
mod helpers;
mod refinancing;
mod types;

#[cfg(test)]
mod tests_core;
#[cfg(test)]
mod tests_scores;

use chrono::{Duration, NaiveDate, Utc};

use crate::stats::{IssuerClass, MetricValue};

pub(crate) use accruals::{
    BENEISH_CLEAN_AQI_MAX, BENEISH_CLEAN_DEPI_MAX, BENEISH_CLEAN_DSRI_MAX, BENEISH_CLEAN_GMI_MAX,
    BENEISH_HYPERGROWTH_OCF_TO_NI_MIN, BENEISH_HYPERGROWTH_SGI_BASELINE,
    BENEISH_HYPERGROWTH_SGI_MIN, BENEISH_HYPERGROWTH_TATA_CAP,
};
use accruals::{compute_beneish, compute_dilution, compute_sbc_fcf, compute_sloan_with_quarters};
pub(crate) use balance_sheet::{
    WC_DIVERGENCE_MIN_DAYS, WC_DIVERGENCE_MIN_STRETCH_PCT, is_ar_wc_divergent_vals,
    is_inv_wc_divergent_vals,
};
use balance_sheet::{
    compute_balance_sheet_delta, compute_piotroski, compute_roic, compute_wc_divergence,
};

pub use helpers::{
    FcfCagrOutcome, canonicalize_xbrl_rows, fcf_cagr_5y, fcf_cagr_5y_detailed, fcf_provenance,
    fiscal_period_label, sbc_adjusted_fcf_cagr_5y, sbc_adjusted_fcf_cagr_5y_detailed,
    sbc_adjusted_fcf_provenance, ttm_fcf_usd, ttm_sbc_adjusted_fcf_usd,
};
pub(crate) use helpers::{
    build_split_factor_map, consecutive_fy_pair, fy, is_unadjusted_split_jump,
    normalized_basic_shares, normalized_diluted_shares, opt, provenance, quarterly_rows,
    split_adjusted_shares, split_factor_for_date, unavailable_fields,
};
pub use refinancing::{RefinancingCliffProfile, RefinancingRateBasis, compute_refinancing_cliff};
pub use types::{
    AcuteSecEventSummary, BalanceSheetDeltaProfile, BeneishComponents, BeneishProfile,
    DilutionProfile, ForensicsInput, ForensicsStats, PeriodicFilingRef, PiotroskiComponents,
    PiotroskiProfile, RoicProfile, SbcFcfProfile, SloanProfile, WorkingCapitalDivergenceProfile,
};

#[must_use]
pub fn compute_forensics(input: ForensicsInput<'_>) -> ForensicsStats {
    let canonical = canonicalize_xbrl_rows(input.rows);
    let canonical_input = ForensicsInput {
        rows: &canonical,
        ..input
    };
    let mut fy_rows = canonical
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .collect::<Vec<_>>();
    fy_rows.sort_by(|a, b| a.period_end.cmp(&b.period_end));
    let fq = quarterly_rows(&canonical);

    let as_of = canonical_input
        .as_of_date
        .and_then(|d| NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d").ok())
        .or_else(|| {
            canonical_input
                .acute_events
                .iter()
                .filter_map(|e| NaiveDate::parse_from_str(e.filing_date.trim(), "%Y-%m-%d").ok())
                .max()
        })
        .unwrap_or_else(|| Utc::now().date_naive());
    let mut periodic_refs: Vec<PeriodicFilingRef> = canonical_input.periodic_filings.to_vec();
    for r in &canonical {
        if let Some(filed) = &r.filed_date {
            let form = if r.fiscal_period == "FY" {
                "10-K"
            } else {
                "10-Q"
            };
            if !periodic_refs
                .iter()
                .any(|p| p.form == form && p.filing_date == *filed)
            {
                periodic_refs.push(PeriodicFilingRef {
                    form: form.to_string(),
                    filing_date: filed.clone(),
                });
            }
        }
    }

    let acute_sec_events_90d = summarize_acute_sec_events_90d(
        input.acute_events,
        as_of,
        input.cik,
        &periodic_refs,
        input.has_restatement_disclosure,
    );
    let acute_sec_shocks_90d: Vec<AcuteSecEventSummary> = acute_sec_events_90d
        .iter()
        .filter(|e| e.is_distress_shock)
        .cloned()
        .collect();

    let has_interim = canonical.iter().any(|r| r.fiscal_period != "FY");
    let beneish = if canonical_input.issuer == IssuerClass::GeneralCorporate
        && consecutive_fy_pair(&fy_rows).is_none()
        && has_interim
    {
        MetricValue::NotApplicable {
            reason: "Beneish M-Score requires 2 consecutive annual filings (interim-only)"
                .to_string(),
        }
    } else {
        compute_beneish(&fy_rows, canonical_input.issuer, canonical_input.cik)
    };

    ForensicsStats {
        issuer_class: canonical_input.issuer,
        sbc_fcf: compute_sbc_fcf(&fy_rows, &fq, canonical_input.issuer, canonical_input.cik),
        dilution: compute_dilution(&fy_rows, canonical_input.daily_prices, canonical_input.cik),
        sloan_accruals: compute_sloan_with_quarters(
            &canonical,
            &fy_rows,
            &fq,
            canonical_input.issuer,
            canonical_input.cik,
        ),
        piotroski: compute_piotroski(
            &fy_rows,
            canonical_input.issuer,
            canonical_input.daily_prices,
            canonical_input.cik,
        ),
        beneish,
        working_capital_divergence: compute_wc_divergence(
            &canonical,
            &fy_rows,
            canonical_input.issuer,
            canonical_input.cik,
        ),
        roic: compute_roic(&fy_rows, canonical_input.issuer, canonical_input.cik),
        refinancing_cliff: compute_refinancing_cliff(canonical_input),
        balance_sheet_delta: compute_balance_sheet_delta(
            &canonical,
            canonical_input.issuer,
            canonical_input.cik,
        ),
        acute_sec_shocks_90d,
        acute_sec_events_90d,
    }
}

pub(crate) fn summarize_acute_sec_events_90d(
    acute_events: &[crate::db::repo::SecAcuteEventRecord],
    as_of: NaiveDate,
    cik: Option<&str>,
    periodic_refs: &[PeriodicFilingRef],
    has_restatement_disclosure: bool,
) -> Vec<AcuteSecEventSummary> {
    let window_start = as_of - Duration::days(90);
    let window_end = as_of + Duration::days(super::flags::MAX_FUTURE_SKEW_DAYS);
    let in_90d_window = |filing_date: &str| {
        NaiveDate::parse_from_str(filing_date.trim(), "%Y-%m-%d")
            .is_ok_and(|d| d >= window_start && d <= window_end)
    };
    let has_restatement_90d = has_restatement_disclosure
        || acute_events.iter().any(|e| {
            in_90d_window(&e.filing_date)
                && e.event_kind == crate::db::repo::SecAcuteEventKind::Item402NonRelianceRestatement
        });

    let mut summaries: Vec<AcuteSecEventSummary> = acute_events
        .iter()
        .filter(|e| in_90d_window(&e.filing_date))
        .map(|e| {
            let (nt_filing_state, is_distress_shock, cure_annotation) = if matches!(
                e.event_kind,
                crate::db::repo::SecAcuteEventKind::LateFilingNt10q
                    | crate::db::repo::SecAcuteEventKind::LateFilingNt10k
            ) {
                let state = super::regime::classify_nt_filing_state(
                    e.event_kind,
                    &e.filing_date,
                    periodic_refs,
                    has_restatement_90d,
                );
                let shock = state.is_delinquent_active();
                let note = state.annotation(&e.form);
                (state, shock, note)
            } else if e.event_kind
                == crate::db::repo::SecAcuteEventKind::Item203DirectFinancialObligation
            {
                (
                    super::regime::NtFilingState::None,
                    e.obligation_distress_indicator == Some(true),
                    None,
                )
            } else {
                (
                    super::regime::NtFilingState::None,
                    e.event_kind.is_distress_shock(),
                    None,
                )
            };
            AcuteSecEventSummary {
                event_kind: e.event_kind,
                form: e.form.clone(),
                item_code: e.item_code.clone(),
                filing_date: e.filing_date.clone(),
                accession_no: e.accession_no.clone(),
                edgar_url: crate::db::repo::edgar_filing_index_url(cik, &e.accession_no),
                is_distress_shock,
                label: e.event_kind.human_label().to_string(),
                nt_filing_state,
                cure_annotation,
                obligation_principal_usd: e.obligation_principal_usd,
                obligation_distress_indicator: e.obligation_distress_indicator,
                seller_name: e.seller_name.clone(),
                seller_relationship: e.seller_relationship.clone(),
                planned_shares: e.planned_shares,
                planned_value_usd: e.planned_value_usd,
                is_10b5_1: e.is_10b5_1,
                approx_sale_date: e.approx_sale_date.clone(),
            }
        })
        .collect();
    summaries.sort_by(|a, b| {
        b.filing_date
            .cmp(&a.filing_date)
            .then_with(|| b.is_distress_shock.cmp(&a.is_distress_shock))
            .then_with(|| a.accession_no.cmp(&b.accession_no))
    });
    summaries
}

pub(crate) fn apply_material_debt_shock_to_acute_events(
    events: &mut [AcuteSecEventSummary],
    inputs: &super::EmpiricalFlagInputs<'_>,
    t: &super::RegimeThresholds,
) -> bool {
    let mut changed = false;
    for ev in events.iter_mut() {
        if !ev.is_distress_shock
            && super::regime::is_item_203_event_material_debt_shock(ev, inputs, t)
        {
            ev.is_distress_shock = true;
            changed = true;
        }
    }
    if changed {
        events.sort_by(|a, b| {
            b.filing_date
                .cmp(&a.filing_date)
                .then_with(|| b.is_distress_shock.cmp(&a.is_distress_shock))
                .then_with(|| a.accession_no.cmp(&b.accession_no))
        });
    }
    changed
}

pub(crate) fn apply_material_debt_shock_to_forensics(
    forensics: &mut ForensicsStats,
    inputs: &super::EmpiricalFlagInputs<'_>,
    t: &super::RegimeThresholds,
) {
    if apply_material_debt_shock_to_acute_events(&mut forensics.acute_sec_events_90d, inputs, t) {
        forensics.acute_sec_shocks_90d = forensics
            .acute_sec_events_90d
            .iter()
            .filter(|e| e.is_distress_shock)
            .cloned()
            .collect();
    }
}
