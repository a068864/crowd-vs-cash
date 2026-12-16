use std::collections::{BTreeMap, HashMap};

use chrono::{Datelike, NaiveDate};
use serde::Deserialize;

use crate::db::repo::{EquityDailyPriceRecord, SecXbrlQuarterRecord};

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
    (
        "repurchased_shares",
        "us-gaap:StockRepurchasedDuringPeriodShares",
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
    let canonical = canonicalize_xbrl_rows(rows);
    ttm_fcf_with_source(&canonical).map(|(fcf, _)| fcf)
}

/// Typed classification of 5-year FCF CAGR evaluation so callers can distinguish
/// insufficient annual history (`n < 6`) from non-positive endpoint cash flows.
#[derive(Debug, Clone, PartialEq)]
pub enum FcfCagrOutcome {
    Computed(f64),
    InsufficientHistory {
        have: usize,
        need: usize,
        detail: String,
    },
    NonPositiveBaseOrTerminal {
        detail: String,
    },
}

impl FcfCagrOutcome {
    #[must_use]
    pub fn value(&self) -> Option<f64> {
        match self {
            Self::Computed(v) => Some(*v),
            _ => None,
        }
    }
}

fn check_latest_fy_recency(
    rows: &[SecXbrlQuarterRecord],
    latest_fy: &SecXbrlQuarterRecord,
) -> Option<String> {
    let fq = quarterly_rows(rows);
    let latest_q = fq.last().copied()?;
    if latest_q.period_end <= latest_fy.period_end {
        return None;
    }
    let qd = NaiveDate::parse_from_str(&latest_q.period_end, "%Y-%m-%d").ok()?;
    let fd = NaiveDate::parse_from_str(&latest_fy.period_end, "%Y-%m-%d").ok()?;
    if (qd - fd).num_days() > 400 {
        Some(format!(
            "latest FY {} lags latest quarter {} by {}d (>400d)",
            latest_fy.period_end,
            latest_q.period_end,
            (qd - fd).num_days()
        ))
    } else {
        None
    }
}

/// Detailed realized free-cash-flow CAGR (fraction) over 5 trailing fiscal years (requiring 6
/// annual FY points spanning `>= 1780` days), separating `InsufficientHistory` from
/// `NonPositiveBaseOrTerminal`.
pub fn fcf_cagr_5y_detailed(rows: &[SecXbrlQuarterRecord]) -> FcfCagrOutcome {
    let canonical = canonicalize_xbrl_rows(rows);
    let mut fy_rows: Vec<&SecXbrlQuarterRecord> = canonical
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .collect();
    fy_rows.sort_by(|a, b| a.period_end.cmp(&b.period_end));
    let Some(latest_fy) = fy_rows.last().copied() else {
        return FcfCagrOutcome::InsufficientHistory {
            have: 0,
            need: 6,
            detail: "insufficient annual FCF history (0/6 FY points)".to_string(),
        };
    };
    if let Some(stale_msg) = check_latest_fy_recency(&canonical, latest_fy) {
        return FcfCagrOutcome::InsufficientHistory {
            have: fy_rows.len(),
            need: 6,
            detail: stale_msg,
        };
    }
    let valid_fys: Vec<(&SecXbrlQuarterRecord, f64)> = fy_rows
        .iter()
        .filter_map(|r| {
            let v =
                r.ocf_usd.filter(|v| v.is_finite())? - r.capex_usd.filter(|v| v.is_finite())?.abs();
            v.is_finite().then_some((*r, v))
        })
        .collect();
    if valid_fys.len() < 6 {
        return FcfCagrOutcome::InsufficientHistory {
            have: valid_fys.len(),
            need: 6,
            detail: format!(
                "insufficient 5y FCF history ({}/6 annual points)",
                valid_fys.len()
            ),
        };
    }
    let (earliest_row, earliest) = valid_fys[valid_fys.len() - 6];
    let (latest_row, latest) = valid_fys[valid_fys.len() - 1];
    if earliest <= 0.0 || latest <= 0.0 {
        return FcfCagrOutcome::NonPositiveBaseOrTerminal {
            detail: "non-positive base or terminal FCF".to_string(),
        };
    }
    let (Some(ld), Some(ed)) = (
        NaiveDate::parse_from_str(&latest_row.period_end, "%Y-%m-%d").ok(),
        NaiveDate::parse_from_str(&earliest_row.period_end, "%Y-%m-%d").ok(),
    ) else {
        return FcfCagrOutcome::InsufficientHistory {
            have: valid_fys.len(),
            need: 6,
            detail: "invalid FY period_end dates".to_string(),
        };
    };
    let days = (ld - ed).num_days();
    if days < 1780 {
        return FcfCagrOutcome::InsufficientHistory {
            have: valid_fys.len(),
            need: 6,
            detail: format!("annual span ({days}d) shorter than 5-year guard (1780d)"),
        };
    }
    let years = days as f64 / 365.25;
    FcfCagrOutcome::Computed(round4((latest / earliest).powf(1.0 / years) - 1.0))
}

/// Realized free-cash-flow CAGR (fraction) from 6 annual rows spanning 5 trailing fiscal years,
/// rounded to 4 decimals; `None` when history `< 6` or either endpoint is non-positive.
pub fn fcf_cagr_5y(rows: &[SecXbrlQuarterRecord]) -> Option<f64> {
    fcf_cagr_5y_detailed(rows).value()
}

/// Audit-trail provenance for the FCF base: OCF + capex provenance of the active window row.
pub fn fcf_provenance(rows: &[SecXbrlQuarterRecord], cik: Option<&str>) -> Option<Provenance> {
    let canonical = canonicalize_xbrl_rows(rows);
    let (_, rec) = ttm_fcf_with_source(&canonical)?;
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
    let canonical = canonicalize_xbrl_rows(rows);
    ttm_sbc_adjusted_fcf_with_source(&canonical).map(|(fcf, _, _)| fcf)
}

/// Detailed realized SBC-adjusted free-cash-flow CAGR (fraction) requiring 6 annual points
/// spanning `>= 1780` days. Distinguishes `InsufficientHistory` from `NonPositiveBaseOrTerminal`.
pub fn sbc_adjusted_fcf_cagr_5y_detailed(rows: &[SecXbrlQuarterRecord]) -> FcfCagrOutcome {
    let canonical = canonicalize_xbrl_rows(rows);
    let mut fy_rows: Vec<&SecXbrlQuarterRecord> = canonical
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .collect();
    fy_rows.sort_by(|a, b| a.period_end.cmp(&b.period_end));
    let Some(latest_fy) = fy_rows.last().copied() else {
        return FcfCagrOutcome::InsufficientHistory {
            have: 0,
            need: 6,
            detail: "insufficient annual FCF history (0/6 FY points)".to_string(),
        };
    };
    if let Some(stale_msg) = check_latest_fy_recency(&canonical, latest_fy) {
        return FcfCagrOutcome::InsufficientHistory {
            have: fy_rows.len(),
            need: 6,
            detail: stale_msg,
        };
    }
    let base_fys: Vec<&SecXbrlQuarterRecord> = fy_rows
        .into_iter()
        .filter(|r| {
            r.ocf_usd.is_some_and(f64::is_finite) && r.capex_usd.is_some_and(f64::is_finite)
        })
        .collect();
    if base_fys.len() < 6 {
        return FcfCagrOutcome::InsufficientHistory {
            have: base_fys.len(),
            need: 6,
            detail: format!(
                "insufficient 5y FCF history ({}/6 annual points)",
                base_fys.len()
            ),
        };
    }
    let latest_row = base_fys[base_fys.len() - 1];
    let earliest_row = base_fys[base_fys.len() - 6];
    let use_sbc = match (
        latest_row.sbc_usd.filter(|v| v.is_finite()),
        earliest_row.sbc_usd.filter(|v| v.is_finite()),
    ) {
        (Some(_), Some(_)) => true,
        (Some(_), None) => {
            return FcfCagrOutcome::InsufficientHistory {
                have: base_fys.len(),
                need: 6,
                detail: "earliest 5y FY point omits SBC for consistent SBC-adjusted CAGR"
                    .to_string(),
            };
        }
        (None, _) => false,
    };
    let adj_fcf = |r: &SecXbrlQuarterRecord| -> Option<f64> {
        let base =
            r.ocf_usd.filter(|v| v.is_finite())? - r.capex_usd.filter(|v| v.is_finite())?.abs();
        let v = if use_sbc {
            base - r.sbc_usd.filter(|v| v.is_finite())?
        } else {
            base
        };
        v.is_finite().then_some(v)
    };
    let (Some(latest), Some(earliest)) = (adj_fcf(latest_row), adj_fcf(earliest_row)) else {
        return FcfCagrOutcome::InsufficientHistory {
            have: base_fys.len(),
            need: 6,
            detail: "missing OCF or CapEx on 5y endpoint".to_string(),
        };
    };
    if earliest <= 0.0 || latest <= 0.0 {
        return FcfCagrOutcome::NonPositiveBaseOrTerminal {
            detail: "non-positive base or terminal FCF".to_string(),
        };
    }
    let (Some(ld), Some(ed)) = (
        NaiveDate::parse_from_str(&latest_row.period_end, "%Y-%m-%d").ok(),
        NaiveDate::parse_from_str(&earliest_row.period_end, "%Y-%m-%d").ok(),
    ) else {
        return FcfCagrOutcome::InsufficientHistory {
            have: base_fys.len(),
            need: 6,
            detail: "invalid FY period_end dates".to_string(),
        };
    };
    let days = (ld - ed).num_days();
    if days < 1780 {
        return FcfCagrOutcome::InsufficientHistory {
            have: base_fys.len(),
            need: 6,
            detail: format!("annual span ({days}d) shorter than 5-year guard (1780d)"),
        };
    }
    let years = days as f64 / 365.25;
    FcfCagrOutcome::Computed(round4((latest / earliest).powf(1.0 / years) - 1.0))
}

/// Realized SBC-adjusted free-cash-flow CAGR (fraction) over 5 trailing fiscal years (6 annual rows).
pub fn sbc_adjusted_fcf_cagr_5y(rows: &[SecXbrlQuarterRecord]) -> Option<f64> {
    sbc_adjusted_fcf_cagr_5y_detailed(rows).value()
}

/// Audit-trail provenance for the SBC-adjusted FCF base (`ocf`, `capex`, and `sbc` when used).
pub fn sbc_adjusted_fcf_provenance(
    rows: &[SecXbrlQuarterRecord],
    cik: Option<&str>,
) -> Option<Provenance> {
    let canonical = canonicalize_xbrl_rows(rows);
    let (_, rec, used_sbc) = ttm_sbc_adjusted_fcf_with_source(&canonical)?;
    if used_sbc {
        provenance(rec, &["ocf", "capex", "sbc"], cik)
    } else {
        provenance(rec, &["ocf", "capex"], cik)
    }
}

/// Normalizes `diluted_shares` on read to repair unscaled XBRL unit omissions (e.g. MCD `708.3` -> `708_300_000`).
#[must_use]
pub(crate) fn normalized_diluted_shares(r: &SecXbrlQuarterRecord) -> Option<f64> {
    r.diluted_shares
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|sh| {
            crate::sources::edgar::normalize_xbrl_share_scale(sh, r.net_income_usd, r.eps_diluted)
        })
}

/// Normalizes `basic_shares` on read to repair unscaled XBRL unit omissions.
#[must_use]
pub(crate) fn normalized_basic_shares(r: &SecXbrlQuarterRecord) -> Option<f64> {
    r.basic_shares
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|sh| {
            crate::sources::edgar::normalize_xbrl_share_scale(sh, r.net_income_usd, r.eps_diluted)
        })
}

/// Builds a date-indexed map of cumulative future split factors from `equity_daily_prices`.
#[must_use]
pub(crate) fn build_split_factor_map(
    prices: &[EquityDailyPriceRecord],
) -> BTreeMap<NaiveDate, f64> {
    let mut map = BTreeMap::new();
    for p in prices {
        if let Ok(dt) = NaiveDate::parse_from_str(p.trade_date.trim(), "%Y-%m-%d")
            && p.split_factor.is_finite()
            && p.split_factor > 0.0
        {
            map.insert(dt, p.split_factor);
        }
    }
    map
}

#[must_use]
pub(crate) fn split_factor_for_date(split_map: &BTreeMap<NaiveDate, f64>, dt: NaiveDate) -> f64 {
    split_map
        .range(..=dt)
        .next_back()
        .or_else(|| split_map.iter().next())
        .map_or(1.0, |(_, sf)| *sf)
}

#[must_use]
pub(crate) fn share_fact_filed_date(r: &SecXbrlQuarterRecord, field: &str) -> Option<NaiveDate> {
    if let Some(raw) = r.fact_provenance_json.as_deref()
        && let Ok(map) = serde_json::from_str::<BTreeMap<String, FactMetaLite>>(raw)
        && let Some(meta) = map.get(field)
        && let Ok(dt) = NaiveDate::parse_from_str(meta.filed.trim(), "%Y-%m-%d")
    {
        return Some(dt);
    }
    r.filed_date
        .as_deref()
        .or(r.first_filed_date.as_deref())
        .or(Some(r.period_end.as_str()))
        .and_then(|d| NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d").ok())
}

/// Aligns an as-filed share count to current post-split basis using cumulative future `split_factor`.
#[must_use]
pub(crate) fn split_adjusted_shares(
    r: &SecXbrlQuarterRecord,
    field: &str,
    raw_shares: f64,
    split_map: &BTreeMap<NaiveDate, f64>,
) -> f64 {
    if !raw_shares.is_finite() || raw_shares <= 0.0 || split_map.is_empty() {
        return raw_shares;
    }
    let Some(dt) = share_fact_filed_date(r, field) else {
        return raw_shares;
    };
    raw_shares * split_factor_for_date(split_map, dt)
}

fn derive_quarter_from_fy_anchors(
    period_end: &str,
    fy_anchors: &[NaiveDate],
) -> Option<&'static str> {
    if fy_anchors.is_empty() {
        return None;
    }
    let q_end = NaiveDate::parse_from_str(period_end, "%Y-%m-%d").ok()?;
    let days_into_fy = fy_anchors
        .iter()
        .rev()
        .find_map(|&anchor| {
            let d = (q_end - anchor).num_days();
            (1..=400).contains(&d).then_some(d)
        })
        .or_else(|| {
            fy_anchors.iter().find_map(|&anchor| {
                let d = (anchor - q_end).num_days();
                (0..=340).contains(&d).then_some(365 - d)
            })
        })?;
    if (60..=125).contains(&days_into_fy) {
        Some("Q1")
    } else if (155..=205).contains(&days_into_fy) {
        Some("Q2")
    } else if (240..=295).contains(&days_into_fy) {
        Some("Q3")
    } else if (330..=400).contains(&days_into_fy) {
        Some("Q4")
    } else {
        None
    }
}

pub(crate) fn row_effective_filed_date(r: &SecXbrlQuarterRecord) -> &str {
    let eff = r.effective_filed_date.trim();
    if !eff.is_empty() {
        return eff;
    }
    r.first_filed_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            r.filed_date
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("")
}

/// Canonicalizes persisted SEC XBRL rows on read: repairs share-scale unit omissions,
/// derives non-calendar fiscal quarters from FY anchors, keeps the latest
/// `effective_filed_date` version per `(period_end, is_fy)`, and merges duplicate non-FY
/// rows sharing the same `effective_filed_date` (preventing calendar-`frame` vs `fp` split rows).
#[must_use]
pub fn canonicalize_xbrl_rows(rows: &[SecXbrlQuarterRecord]) -> Vec<SecXbrlQuarterRecord> {
    if rows.is_empty() {
        return Vec::new();
    }
    let mut fy_anchors: Vec<NaiveDate> = rows
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .filter_map(|r| NaiveDate::parse_from_str(&r.period_end, "%Y-%m-%d").ok())
        .collect();
    fy_anchors.sort();
    fy_anchors.dedup();

    let mut normalized: Vec<(bool, SecXbrlQuarterRecord)> = rows
        .iter()
        .map(|raw| {
            let mut r = raw.clone();
            r.diluted_shares = normalized_diluted_shares(&r);
            r.basic_shares = normalized_basic_shares(&r);
            let is_fy = r.fiscal_period == "FY";
            if !is_fy && let Some(fp) = derive_quarter_from_fy_anchors(&r.period_end, &fy_anchors) {
                r.fiscal_period = fp.to_string();
            }
            (is_fy, r)
        })
        .collect();

    // Sort descending by (period_end, is_fy, effective_filed_date, filed_date, is_amendment, accession_no)
    // so the latest bitemporal version is deterministically selected as primary.
    normalized.sort_by(|(a_fy, a), (b_fy, b)| {
        b.period_end
            .cmp(&a.period_end)
            .then_with(|| b_fy.cmp(a_fy))
            .then_with(|| row_effective_filed_date(b).cmp(row_effective_filed_date(a)))
            .then_with(|| {
                b.filed_date
                    .as_deref()
                    .unwrap_or("")
                    .cmp(a.filed_date.as_deref().unwrap_or(""))
            })
            .then_with(|| {
                b.form
                    .trim()
                    .ends_with("/A")
                    .cmp(&a.form.trim().ends_with("/A"))
            })
            .then_with(|| {
                b.accession_no
                    .as_deref()
                    .unwrap_or("")
                    .cmp(a.accession_no.as_deref().unwrap_or(""))
            })
    });

    let mut by_key: HashMap<(String, bool), SecXbrlQuarterRecord> = HashMap::new();
    for (is_fy, r) in normalized {
        let key = (r.period_end.clone(), is_fy);
        match by_key.get_mut(&key) {
            Some(existing) => {
                match (&existing.first_filed_date, &r.first_filed_date) {
                    (Some(e), Some(n)) if !n.is_empty() && n < e => {
                        existing.first_filed_date = Some(n.clone());
                    }
                    (None, Some(n)) if !n.is_empty() => {
                        existing.first_filed_date = Some(n.clone());
                    }
                    _ => {}
                }
                let same_non_restated_vintage = row_effective_filed_date(existing)
                    == row_effective_filed_date(&r)
                    && !existing.form.trim().ends_with("/A");
                if same_non_restated_vintage {
                    macro_rules! fill_opt {
                        ($field:ident) => {
                            if existing.$field.is_none() {
                                existing.$field = r.$field;
                            }
                        };
                    }
                    fill_opt!(revenue_usd);
                    fill_opt!(eps_diluted);
                    fill_opt!(operating_income_usd);
                    fill_opt!(da_usd);
                    fill_opt!(net_income_usd);
                    fill_opt!(ocf_usd);
                    fill_opt!(capex_usd);
                    fill_opt!(buybacks_usd);
                    fill_opt!(cash_st_inv_usd);
                    fill_opt!(total_debt_usd);
                    fill_opt!(short_term_debt_usd);
                    fill_opt!(equity_usd);
                    fill_opt!(basic_shares);
                    fill_opt!(diluted_shares);
                    fill_opt!(repurchased_shares);
                    fill_opt!(commercial_paper_usd);
                    fill_opt!(tax_expense_usd);
                    fill_opt!(pretax_income_usd);
                    fill_opt!(total_assets_usd);
                    fill_opt!(current_assets_usd);
                    fill_opt!(current_liabilities_usd);
                    fill_opt!(accounts_receivable_usd);
                    fill_opt!(inventory_usd);
                    fill_opt!(ppe_net_usd);
                    fill_opt!(goodwill_intangibles_usd);
                    fill_opt!(operating_lease_liability_usd);
                    fill_opt!(sbc_usd);
                    fill_opt!(interest_expense_usd);
                    fill_opt!(cogs_usd);
                    fill_opt!(sga_usd);
                    fill_opt!(total_liabilities_usd);
                    fill_opt!(dividends_paid_usd);
                    fill_opt!(acquisitions_usd);
                    fill_opt!(debt_repayment_usd);
                    fill_opt!(debt_issuance_usd);
                    fill_opt!(cash_change_usd);
                    fill_opt!(preferred_stock_usd);
                    fill_opt!(minority_interest_usd);
                    fill_opt!(real_estate_gain_on_sale_usd);
                    fill_opt!(fact_provenance_json);
                    fill_opt!(currency);
                }
            }
            None => {
                by_key.insert(key, r);
            }
        }
    }
    let mut out: Vec<SecXbrlQuarterRecord> = by_key.into_values().collect();
    out.sort_by(|a, b| {
        b.period_end
            .cmp(&a.period_end)
            .then_with(|| (a.fiscal_period == "FY").cmp(&(b.fiscal_period == "FY")))
    });
    out
}

/// Quarterly rows sorted ascending, filtered to the most recent complete 4-quarter
/// trailing window: adjacent quarter-ends must be 60..=125 days apart, total span
/// 240..=305 days, and not shadowed by a strictly newer annual FY row.
pub(crate) fn quarterly_rows(rows: &[SecXbrlQuarterRecord]) -> Vec<&SecXbrlQuarterRecord> {
    let mut fy_anchors: Vec<NaiveDate> = rows
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .filter_map(|r| NaiveDate::parse_from_str(&r.period_end, "%Y-%m-%d").ok())
        .collect();
    fy_anchors.sort();
    fy_anchors.dedup();

    let mut by_end: HashMap<&str, &SecXbrlQuarterRecord> = HashMap::new();
    for r in rows.iter().filter(|r| r.fiscal_period != "FY") {
        let replace = by_end.get(r.period_end.as_str()).is_none_or(|cur| {
            let expected = derive_quarter_from_fy_anchors(&r.period_end, &fy_anchors);
            let r_match = expected == Some(r.fiscal_period.as_str());
            let c_match = expected == Some(cur.fiscal_period.as_str());
            (
                r_match,
                r.filed_date.as_deref().unwrap_or(""),
                r.ocf_usd.is_some(),
            ) > (
                c_match,
                cur.filed_date.as_deref().unwrap_or(""),
                cur.ocf_usd.is_some(),
            )
        });
        if replace {
            by_end.insert(r.period_end.as_str(), r);
        }
    }
    let mut fq: Vec<&SecXbrlQuarterRecord> = by_end.into_values().collect();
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

/// Derives the fiscal year for `period_end` / `fiscal_period` using persisted `FY`
/// (`10-K`) anchors first, falling back to `fiscal_period`-to-FYE month offsets.
pub(crate) fn derive_fiscal_year(
    period_end: &str,
    fiscal_period: &str,
    fy_anchors: &[(i32, NaiveDate)],
) -> Option<i32> {
    let q_date = NaiveDate::parse_from_str(period_end.trim(), "%Y-%m-%d").ok()?;
    let fp = fiscal_period.trim().to_ascii_uppercase();
    if fp == "FY" {
        return Some(q_date.year());
    }
    if !fy_anchors.is_empty() {
        // Prefer the earliest FY anchor ending on or after `q_date` within one fiscal year.
        if let Some(&(anchor_fy, _)) = fy_anchors
            .iter()
            .filter(|&&(_, d)| d >= q_date && (d - q_date).num_days() <= 375)
            .min_by_key(|&&(_, d)| d)
        {
            return Some(anchor_fy);
        }
        // Otherwise advance from the latest FY anchor ending within the prior 375 days.
        if let Some(&(anchor_fy, _)) = fy_anchors
            .iter()
            .filter(|&&(_, d)| d < q_date && (1..=375).contains(&(q_date - d).num_days()))
            .max_by_key(|&&(_, d)| d)
        {
            return Some(anchor_fy + 1);
        }
        if let Some(&(anchor_fy, anchor_date)) = fy_anchors
            .iter()
            .min_by_key(|&&(_, d)| (q_date - d).num_days().abs())
        {
            let delta = (q_date - anchor_date).num_days();
            if delta > 375 {
                let extra = 1 + (delta - 1) / 365;
                return Some(anchor_fy + i32::try_from(extra).unwrap_or(0));
            }
            if delta < -375 {
                let back = ((-delta) + 180) / 365;
                return Some(anchor_fy - i32::try_from(back).unwrap_or(0));
            }
            return Some(anchor_fy);
        }
    }
    // No 10-K anchor: infer fiscal year from remaining quarters to fiscal year-end.
    let remaining_months = match fp.as_str() {
        "Q1" => 9,
        "Q2" => 6,
        "Q3" => 3,
        _ => 0,
    };
    let fy = if q_date.month() + remaining_months > 12 {
        q_date.year() + 1
    } else {
        q_date.year()
    };
    Some(fy)
}

/// Formats a fiscal period label (`FY26`, `Q3'27`) anchored to `FY` rows in `all_rows`.
#[must_use]
pub fn fiscal_period_label(
    period_end: &str,
    fiscal_period: &str,
    all_rows: &[SecXbrlQuarterRecord],
) -> String {
    let mut fy_anchors: Vec<(i32, NaiveDate)> = all_rows
        .iter()
        .filter(|r| r.fiscal_period.eq_ignore_ascii_case("FY"))
        .filter_map(|r| {
            NaiveDate::parse_from_str(r.period_end.trim(), "%Y-%m-%d")
                .ok()
                .map(|d| (d.year(), d))
        })
        .collect();
    fy_anchors.sort_by_key(|&(_, d)| d);
    let fp = fiscal_period.trim().to_ascii_uppercase();
    if let Some(fy_yr) = derive_fiscal_year(period_end, &fp, &fy_anchors) {
        let yr2 = fy_yr.rem_euclid(100);
        if fp == "FY" {
            return format!("FY{yr2:02}");
        }
        if !fp.is_empty() {
            return format!("{fp}'{yr2:02}");
        }
    }
    short_period_label(period_end, fiscal_period)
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

/// Canonical >=2x forward / reverse stock-split integers.
const CANONICAL_INT_SPLIT_FACTORS: &[f64] = &[
    2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 10.0, 12.0, 15.0, 20.0, 25.0, 50.0, 100.0,
];

/// Canonical sub-2x forward and >0.5x reverse stock-split ratios (numerator, denominator)
/// with denominator <= 4 so organic buybacks/dilution <= 20% never collide.
const CANONICAL_SUB_2X_SPLIT_RATIOS: &[(u32, u32)] =
    &[(3, 2), (4, 3), (5, 4), (5, 3), (7, 4), (2, 3), (3, 4)];

/// True when consecutive share counts jump by a canonical stock-split or reverse-split ratio
/// (integer factors 2..=100 and reciprocals within 3%, or sub-2x ratios 3:2, 4:3, 5:4, 5:3, 7:4,
/// 2:3, 3:4 within 1%). Genuine non-split ATM dilution (e.g. 2.37x) returns false.
pub(crate) fn is_unadjusted_split_jump(curr: f64, prev: f64) -> bool {
    if !(curr.is_finite() && prev.is_finite() && prev > 0.0 && curr > 0.0) {
        return false;
    }
    let ratio = curr / prev;
    let matches_int = CANONICAL_INT_SPLIT_FACTORS
        .iter()
        .any(|&k| (ratio - k).abs() <= k * 0.03 || (ratio - 1.0 / k).abs() <= (1.0 / k) * 0.03);
    if matches_int {
        return true;
    }
    CANONICAL_SUB_2X_SPLIT_RATIOS.iter().any(|&(p, q)| {
        let target = f64::from(p) / f64::from(q);
        (ratio - target).abs() <= target * 0.01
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
