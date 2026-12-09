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
pub mod refinancing;
mod types;

#[cfg(test)]
mod tests_core;
#[cfg(test)]
mod tests_scores;

use accruals::{compute_beneish, compute_dilution, compute_sbc_fcf, compute_sloan};
use balance_sheet::{compute_piotroski, compute_roic, compute_wc_divergence};

pub(crate) use helpers::{
    consecutive_fy_pair, fy, opt, provenance, quarterly_rows, unavailable_fields,
};
pub use helpers::{fcf_cagr_5y, fcf_provenance, ttm_fcf_usd};
pub use refinancing::{RefinancingCliffProfile, RefinancingRateBasis, compute_refinancing_cliff};
pub use types::{
    BeneishComponents, BeneishProfile, DilutionProfile, ForensicsInput, ForensicsStats,
    PiotroskiComponents, PiotroskiProfile, RoicProfile, SbcFcfProfile, SloanProfile,
    WorkingCapitalDivergenceProfile,
};

#[must_use]
pub fn compute_forensics(input: ForensicsInput) -> ForensicsStats {
    let mut fy_rows = input
        .rows
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .collect::<Vec<_>>();
    fy_rows.sort_by(|a, b| a.period_end.cmp(&b.period_end));
    let fq = quarterly_rows(input.rows);

    ForensicsStats {
        issuer_class: input.issuer,
        sbc_fcf: compute_sbc_fcf(&fy_rows, &fq, input.issuer, input.cik),
        dilution: compute_dilution(&fy_rows, input.cik),
        sloan_accruals: compute_sloan(&fy_rows, input.issuer, input.cik),
        piotroski: compute_piotroski(&fy_rows, input.issuer, input.cik),
        beneish: compute_beneish(&fy_rows, input.issuer, input.cik),
        working_capital_divergence: compute_wc_divergence(&fy_rows, input.issuer, input.cik),
        roic: compute_roic(&fy_rows, input.issuer, input.cik),
        refinancing_cliff: compute_refinancing_cliff(input),
    }
}
