use std::collections::HashMap;

use chrono::NaiveDate;
use serde::Deserialize;

use crate::db::repo::SecXbrlQuarterRecord;

use super::super::issuers::{MetricValue, Provenance};
use super::super::round4;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct FactMetaLite {
    accession_no: String,
    form: String,
    filed: String,
    concept: String,
}

/// Primary XBRL tags per bucket field, used in `Unavailable.missing_inputs`.
const FIELD_TAGS: &[(&str, &str)] = &[
    ("revenue", "us-gaap:Revenues"),
    ("ocf", "us-gaap:NetCashProvidedByUsedInOperatingActivities"),
    (
        "capex",
        "us-gaap:PaymentsToAcquirePropertyPlantAndEquipment",
    ),
    ("sbc", "us-gaap:ShareBasedCompensation"),
    ("net_income", "us-gaap:NetIncomeLoss"),
    ("da", "us-gaap:DepreciationDepletionAndAmortization"),
    ("operating_income", "us-gaap:OperatingIncomeLoss"),
    (
        "diluted_shares",
        "us-gaap:WeightedAverageNumberOfDilutedSharesOutstanding",
    ),
    ("total_assets", "us-gaap:Assets"),
    ("current_assets", "us-gaap:AssetsCurrent"),
    ("current_liabilities", "us-gaap:LiabilitiesCurrent"),
    (
        "accounts_receivable",
        "us-gaap:AccountsReceivableNetCurrent",
    ),
    ("inventory", "us-gaap:InventoryNet"),
    ("ppe_net", "us-gaap:PropertyPlantAndEquipmentNet"),
    ("goodwill_intangibles", "us-gaap:Goodwill"),
    (
        "operating_lease_liability",
        "us-gaap:OperatingLeaseLiability",
    ),
    ("total_liabilities", "us-gaap:Liabilities"),
    ("total_debt", "us-gaap:LongTermDebtNoncurrent"),
    ("short_term_debt", "us-gaap:DebtCurrent"),
    (
        "cash_st_inv",
        "us-gaap:CashCashEquivalentsAndShortTermInvestments",
    ),
    ("cogs", "us-gaap:CostOfGoodsAndServicesSold"),
    ("sga", "us-gaap:SellingGeneralAndAdministrationExpense"),
    ("buybacks", "us-gaap:PaymentsForRepurchaseOfCommonStock"),
    ("equity", "us-gaap:StockholdersEquity"),
    ("interest_expense", "us-gaap:InterestExpense"),
    ("dividends_paid", "us-gaap:PaymentsOfDividendsCommonStock"),
    ("acquisitions", "us-gaap:PaymentsToAcquireBusinessesGross"),
    ("debt_repayment", "us-gaap:RepaymentsOfLongTermDebt"),
    (
        "debt_issuance",
        "us-gaap:ProceedsFromIssuanceOfLongTermDebt",
    ),
    (
        "cash_change",
        "us-gaap:NetIncreaseDecreaseInCashCashEquivalentsAndRestrictedCash",
    ),
];

fn missing_tags(fields: &[&str]) -> Vec<String> {
    fields
        .iter()
        .filter_map(|f| {
            FIELD_TAGS
                .iter()
                .find(|(k, _)| k == f)
                .map(|(_, t)| (*t).to_string())
        })
        .collect()
}

/// `Unavailable` with the canonical XBRL tags for each missing bucket field.
pub(crate) fn unavailable_fields<T>(fields: &[&str]) -> MetricValue<T> {
    MetricValue::Unavailable {
        missing_inputs: missing_tags(fields),
    }
}

fn ttm_fcf_with_source(rows: &[SecXbrlQuarterRecord]) -> Option<(f64, &SecXbrlQuarterRecord)> {
    let fq = quarterly_rows(rows);
    if fq.len() == 4
        && let Some(last_q) = fq.last().copied()
    {
        let ocf = fq
            .iter()
            .map(|r| r.ocf_usd.filter(|v| v.is_finite()))
            .sum::<Option<f64>>();
        let capex = fq
            .iter()
            .map(|r| r.capex_usd.filter(|v| v.is_finite()).map(f64::abs))
            .sum::<Option<f64>>();
        if let Some(fcf) = ocf.zip(capex).map(|(o, c)| o - c).filter(|v| v.is_finite()) {
            return Some((fcf, last_q));
        }
    }
    let mut fy_rows: Vec<&SecXbrlQuarterRecord> =
        rows.iter().filter(|r| r.fiscal_period == "FY").collect();
    fy_rows.sort_by(|a, b| a.period_end.cmp(&b.period_end));
    let f = fy(&fy_rows, 0)?;
    let fcf = f.ocf_usd.filter(|v| v.is_finite())? - f.capex_usd.filter(|v| v.is_finite())?.abs();
    fcf.is_finite().then_some((fcf, f))
}

/// TTM free cash flow (OCF minus |capex|) from the best available window:
/// summed TTM quarterly rows (when complete and not shadowed by a newer FY), else the latest FY row.
pub fn ttm_fcf_usd(rows: &[SecXbrlQuarterRecord]) -> Option<f64> {
    ttm_fcf_with_source(rows).map(|(fcf, _)| fcf)
}

/// Realized free-cash-flow CAGR (fraction) from annual rows spanning 3..=5 trailing
/// fiscal years (up to 6 annual rows), rounded to 4 decimals; `None` when either endpoint
/// is missing or not strictly positive (CAGR is undefined for negative bases).
pub fn fcf_cagr_5y(rows: &[SecXbrlQuarterRecord]) -> Option<f64> {
    let mut fy_rows: Vec<&SecXbrlQuarterRecord> =
        rows.iter().filter(|r| r.fiscal_period == "FY").collect();
    fy_rows.sort_by(|a, b| a.period_end.cmp(&b.period_end));
    if fy_rows.len() > 6 {
        fy_rows.drain(..fy_rows.len() - 6);
    }
    let fcf = |r: &SecXbrlQuarterRecord| {
        let v = r.ocf_usd.filter(|v| v.is_finite())? - r.capex_usd.filter(|v| v.is_finite())?.abs();
        v.is_finite().then_some(v).filter(|v| *v > 0.0)
    };
    let latest = fcf(fy_rows.last()?)?;
    let earliest = fcf(fy_rows.first()?)?;
    let years = (NaiveDate::parse_from_str(&fy_rows.last()?.period_end, "%Y-%m-%d").ok()?
        - NaiveDate::parse_from_str(&fy_rows.first()?.period_end, "%Y-%m-%d").ok()?)
    .num_days() as f64
        / 365.25;
    if years < 3.0 {
        return None;
    }
    Some(round4((latest / earliest).powf(1.0 / years) - 1.0))
}

/// Audit-trail provenance for the FCF base: OCF + capex provenance of the active window row.
pub fn fcf_provenance(rows: &[SecXbrlQuarterRecord], cik: Option<&str>) -> Option<Provenance> {
    let (_, rec) = ttm_fcf_with_source(rows)?;
    provenance(rec, &["ocf", "capex"], cik)
}

fn ttm_sbc_adjusted_fcf_with_source(
    rows: &[SecXbrlQuarterRecord],
) -> Option<(f64, &SecXbrlQuarterRecord, bool)> {
    let fq = quarterly_rows(rows);
    if fq.len() == 4
        && let Some(last_q) = fq.last().copied()
    {
        let ocf = fq
            .iter()
            .map(|r| r.ocf_usd.filter(|v| v.is_finite()))
            .sum::<Option<f64>>();
        let capex = fq
            .iter()
            .map(|r| r.capex_usd.filter(|v| v.is_finite()).map(f64::abs))
            .sum::<Option<f64>>();
        if let Some(headline) = ocf.zip(capex).map(|(o, c)| o - c).filter(|v| v.is_finite()) {
            let sbc = fq
                .iter()
                .map(|r| r.sbc_usd.filter(|v| v.is_finite()))
                .sum::<Option<f64>>();
            return Some(match sbc {
                Some(s) if (headline - s).is_finite() => (headline - s, last_q, true),
                _ => (headline, last_q, false),
            });
        }
    }
    let mut fy_rows: Vec<&SecXbrlQuarterRecord> =
        rows.iter().filter(|r| r.fiscal_period == "FY").collect();
    fy_rows.sort_by(|a, b| a.period_end.cmp(&b.period_end));
    let f = fy(&fy_rows, 0)?;
    let headline =
        f.ocf_usd.filter(|v| v.is_finite())? - f.capex_usd.filter(|v| v.is_finite())?.abs();
    if !headline.is_finite() {
        return None;
    }
    match f.sbc_usd.filter(|v| v.is_finite()) {
        Some(sbc) if (headline - sbc).is_finite() => Some((headline - sbc, f, true)),
        _ => Some((headline, f, false)),
    }
}

/// TTM SBC-adjusted free cash flow (`OCF - |CapEx| - SBC`) when SBC is reported,
/// falling back to headline FCF (`OCF - |CapEx|`) when SBC is absent.
pub fn ttm_sbc_adjusted_fcf_usd(rows: &[SecXbrlQuarterRecord]) -> Option<f64> {
    ttm_sbc_adjusted_fcf_with_source(rows).map(|(fcf, _, _)| fcf)
}

/// Realized SBC-adjusted free-cash-flow CAGR (fraction) over 3..=5 trailing fiscal years.
/// Uses `OCF - |CapEx| - SBC` when both endpoints report SBC, headline FCF when `latest`
/// omits SBC, and `None` when endpoint bases differ or either endpoint is non-positive.
pub fn sbc_adjusted_fcf_cagr_5y(rows: &[SecXbrlQuarterRecord]) -> Option<f64> {
    let mut fy_rows: Vec<&SecXbrlQuarterRecord> =
        rows.iter().filter(|r| r.fiscal_period == "FY").collect();
    fy_rows.sort_by(|a, b| a.period_end.cmp(&b.period_end));
    if fy_rows.len() > 6 {
        fy_rows.drain(..fy_rows.len() - 6);
    }
    let latest_row = fy_rows.last()?;
    let earliest_row = fy_rows.first()?;
    let use_sbc = match (
        latest_row.sbc_usd.filter(|v| v.is_finite()),
        earliest_row.sbc_usd.filter(|v| v.is_finite()),
    ) {
        (Some(_), Some(_)) => true,
        (Some(_), None) => return None,
        (None, _) => false,
    };
    let adj_fcf = |r: &SecXbrlQuarterRecord| {
        let base =
            r.ocf_usd.filter(|v| v.is_finite())? - r.capex_usd.filter(|v| v.is_finite())?.abs();
        let v = if use_sbc {
            base - r.sbc_usd.filter(|v| v.is_finite())?
        } else {
            base
        };
        v.is_finite().then_some(v).filter(|v| *v > 0.0)
    };
    let latest = adj_fcf(latest_row)?;
    let earliest = adj_fcf(earliest_row)?;
    let years = (NaiveDate::parse_from_str(&latest_row.period_end, "%Y-%m-%d").ok()?
        - NaiveDate::parse_from_str(&earliest_row.period_end, "%Y-%m-%d").ok()?)
    .num_days() as f64
        / 365.25;
    if years < 3.0 {
        return None;
    }
    Some(round4((latest / earliest).powf(1.0 / years) - 1.0))
}

/// Audit-trail provenance for the SBC-adjusted FCF base (`ocf`, `capex`, and `sbc` when used).
pub fn sbc_adjusted_fcf_provenance(
    rows: &[SecXbrlQuarterRecord],
    cik: Option<&str>,
) -> Option<Provenance> {
    let (_, rec, used_sbc) = ttm_sbc_adjusted_fcf_with_source(rows)?;
    if used_sbc {
        provenance(rec, &["ocf", "capex", "sbc"], cik)
    } else {
        provenance(rec, &["ocf", "capex"], cik)
    }
}

/// Quarterly rows sorted ascending, filtered to the most recent complete 4-quarter
/// trailing window: adjacent quarter-ends must be 60..=125 days apart, total span
/// 240..=305 days, and not shadowed by a strictly newer annual FY row.
pub(crate) fn quarterly_rows(rows: &[SecXbrlQuarterRecord]) -> Vec<&SecXbrlQuarterRecord> {
    let mut fq: Vec<&SecXbrlQuarterRecord> =
        rows.iter().filter(|r| r.fiscal_period != "FY").collect();
    fq.sort_by(|a, b| a.period_end.cmp(&b.period_end));
    let latest_fy_end = rows
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .map(|r| r.period_end.as_str())
        .max();
    let n = fq.len();
    if n < 4 {
        return Vec::new();
    }
    let tail = &fq[n - 4..];
    if latest_fy_end.is_some_and(|fy_end| fy_end > tail[3].period_end.as_str()) {
        return Vec::new();
    }
    let dates: Option<Vec<NaiveDate>> = tail
        .iter()
        .map(|r| NaiveDate::parse_from_str(&r.period_end, "%Y-%m-%d").ok())
        .collect();
    let Some(dates) = dates else {
        return Vec::new();
    };
    let pairwise_ok = dates
        .windows(2)
        .all(|w| (60..=125).contains(&(w[1] - w[0]).num_days()));
    let span_ok = (240..=305).contains(&(dates[3] - dates[0]).num_days());
    if !(pairwise_ok && span_ok) {
        return Vec::new();
    }
    tail.to_vec()
}

pub(crate) fn consecutive_fy_pair<'a>(
    fy_rows: &[&'a SecXbrlQuarterRecord],
) -> Option<(&'a SecXbrlQuarterRecord, &'a SecXbrlQuarterRecord)> {
    let t = fy(fy_rows, 0)?;
    let p = fy(fy_rows, 1)?;
    let dt = NaiveDate::parse_from_str(&t.period_end, "%Y-%m-%d").ok()?;
    let dp = NaiveDate::parse_from_str(&p.period_end, "%Y-%m-%d").ok()?;
    (330..=400)
        .contains(&(dt - dp).num_days())
        .then_some((t, p))
}

pub(crate) fn fy<'a>(
    fy_rows: &[&'a SecXbrlQuarterRecord],
    back: usize,
) -> Option<&'a SecXbrlQuarterRecord> {
    let n = fy_rows.len();
    if n > back {
        Some(fy_rows[n - 1 - back])
    } else {
        None
    }
}

pub(crate) fn opt(v: Option<f64>) -> bool {
    v.is_some_and(|x| x.is_finite())
}

pub(crate) fn short_period_label(period_end: &str, fiscal_period: &str) -> String {
    let yr2 = period_end.get(2..4).unwrap_or("");
    let fp = fiscal_period.trim().to_ascii_uppercase();
    if fp == "FY" {
        if yr2.len() == 2 {
            format!("FY{yr2}")
        } else {
            "FY".to_string()
        }
    } else if !fp.is_empty() && yr2.len() == 2 {
        format!("{fp}'{yr2}")
    } else if !fp.is_empty() {
        fp
    } else {
        period_end.to_string()
    }
}

fn edgar_url(cik: Option<&str>, accn: &str) -> String {
    match cik {
        Some(cik) if !cik.is_empty() && !accn.is_empty() => format!(
            "https://www.sec.gov/Archives/edgar/data/{}/{}/",
            cik.trim_start_matches('0'),
            accn.replace('-', "")
        ),
        _ => String::new(),
    }
}

/// Builds a `Provenance` for a set of bucket-field provenance keys of one record.
pub(crate) fn provenance(
    rec: &SecXbrlQuarterRecord,
    fields: &[&str],
    cik: Option<&str>,
) -> Option<Provenance> {
    let raw_provenance = rec.fact_provenance_json.as_deref()?;
    let map: HashMap<String, FactMetaLite> = match serde_json::from_str(raw_provenance) {
        Ok(parsed) => parsed,
        Err(err) => {
            tracing::warn!(
                accession_no = ?rec.accession_no,
                form = ?rec.form,
                error = %err,
                "failed to deserialize XBRL fact_provenance_json"
            );
            return None;
        }
    };
    let built: Vec<Option<Provenance>> = fields
        .iter()
        .filter_map(|f| map.get(*f))
        .map(|m| {
            Some(Provenance {
                accession_no: m.accession_no.clone(),
                form: m.form.clone(),
                filed_date: m.filed.clone(),
                period_end: rec.period_end.clone(),
                xbrl_tags: vec![m.concept.clone()],
                edgar_url: edgar_url(cik, &m.accession_no),
            })
        })
        .collect();
    let parts: Vec<Option<&Provenance>> = built.iter().map(|o| o.as_ref()).collect();
    Provenance::merge(&parts)
}

/// Canonical sub-2x forward and >0.5x reverse stock-split ratios (numerator, denominator)
/// with denominator <= 4 so organic buybacks/dilution <= 20% never collide.
const CANONICAL_SUB_2X_SPLIT_RATIOS: &[(u32, u32)] =
    &[(3, 2), (4, 3), (5, 4), (5, 3), (7, 4), (2, 3), (3, 4)];

/// True when consecutive share counts jump by a split-like ratio: any >= 2x /
/// <= 0.5x extreme, or a canonical sub-2x split ratio (3:2, 4:3, 5:4, 5:3, 7:4,
/// 2:3, 3:4) within 0.5%, indicating an unadjusted split or reverse-split
/// boundary. Organic buybacks/dilution <= 20% never match; organic dilution
/// landing on a canonical split ratio >= 25% is treated fail-closed as a split.
pub(crate) fn is_unadjusted_split_jump(curr: f64, prev: f64) -> bool {
    if !(curr.is_finite() && prev.is_finite() && prev > 0.0 && curr > 0.0) {
        return false;
    }
    if curr >= prev * 2.0 || curr <= prev / 2.0 {
        return true;
    }
    let ratio = curr / prev;
    CANONICAL_SUB_2X_SPLIT_RATIOS.iter().any(|&(p, q)| {
        let target = f64::from(p) / f64::from(q);
        (ratio - target).abs() <= target * 0.005
    })
}

pub(crate) fn sum_4q_field(
    fq: &[&SecXbrlQuarterRecord],
    get: impl Fn(&SecXbrlQuarterRecord) -> Option<f64>,
) -> Option<f64> {
    if fq.len() < 4 {
        return None;
    }
    fq[..4]
        .iter()
        .map(|r| get(r).filter(|v| v.is_finite()))
        .sum::<Option<f64>>()
        .filter(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
    use super::FactMetaLite;

    #[test]
    fn fact_meta_lite_partial_json_deserializes_with_defaults() {
        let meta: FactMetaLite = serde_json::from_str(r#"{"accession_no":"0001-26-000001"}"#)
            .expect("partial FactMetaLite");
        assert_eq!(meta.accession_no, "0001-26-000001");
        assert_eq!(meta.form, "");
        assert_eq!(meta.filed, "");
        assert_eq!(meta.concept, "");
    }
}
