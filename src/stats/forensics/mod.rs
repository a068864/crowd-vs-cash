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

use accruals::{compute_beneish, compute_dilution, compute_sbc_fcf, compute_sloan};
use balance_sheet::{
    compute_balance_sheet_delta, compute_piotroski, compute_roic, compute_wc_divergence,
};

pub(crate) use helpers::{
    consecutive_fy_pair, fy, is_unadjusted_split_jump, opt, provenance, quarterly_rows,
    unavailable_fields,
};
pub use helpers::{
    fcf_cagr_5y, fcf_provenance, sbc_adjusted_fcf_cagr_5y, sbc_adjusted_fcf_provenance,
    ttm_fcf_usd, ttm_sbc_adjusted_fcf_usd,
};
pub use refinancing::{RefinancingCliffProfile, RefinancingRateBasis, compute_refinancing_cliff};
pub use types::{
    AcuteSecEventSummary, BalanceSheetDeltaProfile, BeneishComponents, BeneishProfile,
    DilutionProfile, ForensicsInput, ForensicsStats, PiotroskiComponents, PiotroskiProfile,
    RoicProfile, SbcFcfProfile, SloanProfile, WorkingCapitalDivergenceProfile,
};

#[must_use]
pub fn compute_forensics(input: ForensicsInput<'_>) -> ForensicsStats {
    let mut fy_rows = input
        .rows
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .collect::<Vec<_>>();
    fy_rows.sort_by(|a, b| a.period_end.cmp(&b.period_end));
    let fq = quarterly_rows(input.rows);

    let as_of = input
        .as_of_date
        .and_then(|d| NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d").ok())
        .or_else(|| {
            input
                .acute_events
                .iter()
                .filter_map(|e| NaiveDate::parse_from_str(e.filing_date.trim(), "%Y-%m-%d").ok())
                .max()
        })
        .unwrap_or_else(|| Utc::now().date_naive());
    let window_start = as_of - Duration::days(90);
    let window_end = as_of + Duration::days(super::flags::MAX_FUTURE_SKEW_DAYS);

    let mut acute_sec_events_90d: Vec<AcuteSecEventSummary> = input
        .acute_events
        .iter()
        .filter(|e| {
            NaiveDate::parse_from_str(e.filing_date.trim(), "%Y-%m-%d")
                .is_ok_and(|d| d >= window_start && d <= window_end)
        })
        .map(|e| AcuteSecEventSummary {
            event_kind: e.event_kind,
            form: e.form.clone(),
            item_code: e.item_code.clone(),
            filing_date: e.filing_date.clone(),
            accession_no: e.accession_no.clone(),
            edgar_url: crate::db::repo::edgar_filing_index_url(input.cik, &e.accession_no),
            is_distress_shock: e.event_kind.is_distress_shock(),
            label: e.event_kind.human_label().to_string(),
        })
        .collect();
    acute_sec_events_90d.sort_by(|a, b| {
        b.filing_date
            .cmp(&a.filing_date)
            .then_with(|| b.is_distress_shock.cmp(&a.is_distress_shock))
            .then_with(|| a.accession_no.cmp(&b.accession_no))
    });
    let acute_sec_shocks_90d: Vec<AcuteSecEventSummary> = acute_sec_events_90d
        .iter()
        .filter(|e| e.is_distress_shock)
        .cloned()
        .collect();

    let has_interim = input.rows.iter().any(|r| r.fiscal_period != "FY");
    let beneish = if input.issuer == IssuerClass::GeneralCorporate
        && consecutive_fy_pair(&fy_rows).is_none()
        && has_interim
    {
        MetricValue::NotApplicable {
            reason: "Beneish M-Score requires 2 consecutive annual filings (interim-only)"
                .to_string(),
        }
    } else {
        compute_beneish(&fy_rows, input.issuer, input.cik)
    };

    ForensicsStats {
        issuer_class: input.issuer,
        sbc_fcf: compute_sbc_fcf(&fy_rows, &fq, input.issuer, input.cik),
        dilution: compute_dilution(&fy_rows, input.cik),
        sloan_accruals: compute_sloan(&fy_rows, input.issuer, input.cik),
        piotroski: compute_piotroski(&fy_rows, input.issuer, input.cik),
        beneish,
        working_capital_divergence: compute_wc_divergence(&fy_rows, input.issuer, input.cik),
        roic: compute_roic(&fy_rows, input.issuer, input.cik),
        refinancing_cliff: compute_refinancing_cliff(input),
        balance_sheet_delta: compute_balance_sheet_delta(input.rows, input.issuer, input.cik),
        acute_sec_shocks_90d,
        acute_sec_events_90d,
    }
}
