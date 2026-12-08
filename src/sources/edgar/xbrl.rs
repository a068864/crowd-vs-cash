use std::collections::HashMap;

use chrono::{NaiveDate, Utc};
use serde::Deserialize;

use crate::db::repo::SecXbrlQuarterRecord;
use crate::error::Result;
use crate::sources::parse_source_json;

#[derive(Debug, Deserialize)]
struct XbrlFactEntry {
    start: Option<String>,
    end: Option<String>,
    val: Option<f64>,
    accn: Option<String>,
    fp: Option<String>,
    form: Option<String>,
    filed: Option<String>,
    frame: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum FlowSpan {
    Q3m,
    Ytd6m,
    Ytd9m,
    Fy12m,
}

#[derive(Debug, Clone)]
struct FlowPoint {
    start: NaiveDate,
    end: NaiveDate,
    end_str: String,
    span: FlowSpan,
    fiscal_period: String,
    form: String,
    filed: String,
    accn: String,
    concept: String,
    priority: usize,
    val: f64,
}

#[derive(Debug, Clone)]
struct InstantPoint {
    filed: String,
    accn: String,
    form: String,
    concept: String,
    priority: usize,
    val: f64,
}

const REVENUE_CONCEPTS: &[&str] = &[
    "RevenueFromContractWithCustomerExcludingAssessedTax",
    "Revenues",
    "SalesRevenueNet",
    "RevenueFromContractWithCustomerIncludingAssessedTax",
    "RevenueFromContractWithCustomer",
    "Revenue",
];
const OPINC_CONCEPTS: &[&str] = &["OperatingIncomeLoss", "ProfitLossFromOperatingActivities"];
const NET_INCOME_CONCEPTS: &[&str] = &[
    "NetIncomeLoss",
    "ProfitLossAttributableToOwnersOfParent",
    "ProfitLoss",
];
const EPS_CONCEPTS: &[&str] = &["EarningsPerShareDiluted", "DilutedEarningsLossPerShare"];
const DILUTED_SHARES_CONCEPTS: &[&str] = &[
    "WeightedAverageNumberOfDilutedSharesOutstanding",
    "DilutedWeightedAverageShares",
    "WeightedAverageNumberOfSharesOutstandingBasic",
    "WeightedAverageShares",
];
const DA_COMBINED_CONCEPTS: &[&str] = &[
    "DepreciationDepletionAndAmortization",
    "DepreciationAndAmortization",
    "DepreciationAmortizationAndAccretionNet",
    "AdjustmentsForDepreciationAndAmortisationExpense",
    "DepreciationAndAmortisationExpense",
];
const OCF_CONCEPTS: &[&str] = &[
    "NetCashProvidedByUsedInOperatingActivities",
    "NetCashProvidedByUsedInOperatingActivitiesContinuingOperations",
    "CashFlowsFromUsedInOperatingActivities",
];
const CAPEX_CONCEPTS: &[&str] = &[
    "PaymentsToAcquirePropertyPlantAndEquipment",
    "PaymentsToAcquireProductiveAssets",
    "PaymentsToAcquireOilAndGasPropertyAndEquipment",
    "PaymentsToAcquireMachineryAndEquipment",
    "PurchaseOfPropertyPlantAndEquipmentClassifiedAsInvestingActivities",
    "PurchaseOfPropertyPlantAndEquipment",
];
const BUYBACK_CONCEPTS: &[&str] = &[
    "PaymentsForRepurchaseOfCommonStock",
    "PaymentsForRepurchaseOfEquity",
    "PaymentsToAcquireOrRedeemEntitysShares",
    "PurchaseOfTreasuryShares",
];
const CASH_COMBINED_CONCEPTS: &[&str] = &["CashCashEquivalentsAndShortTermInvestments"];
const CASH_ONLY_CONCEPTS: &[&str] = &[
    "CashAndCashEquivalentsAtCarryingValue",
    "Cash",
    "CashAndCashEquivalents",
];
const ST_INV_CONCEPTS: &[&str] = &[
    "MarketableSecuritiesCurrent",
    "ShortTermInvestments",
    "DebtSecuritiesCurrent",
    "AvailableForSaleSecuritiesDebtSecuritiesCurrent",
    "AvailableForSaleSecuritiesCurrent",
    "OtherShortTermInvestments",
    "ShorttermDepositsNotClassifiedAsCashEquivalents",
];
const LT_DEBT_NONCURRENT_CONCEPTS: &[&str] = &[
    "LongTermDebtNoncurrent",
    "LongTermNotesAndLoans",
    "LongTermNotesPayable",
    "OtherLongTermDebtNoncurrent",
    "UnsecuredLongTermDebt",
    "SeniorNotes",
    "NoncurrentPortionOfNoncurrentBorrowings",
    "LongtermBorrowings",
];
// Total LT-debt tags that often already include current maturities; pair only with short-term borrowings.
const LT_DEBT_INCLUSIVE_CONCEPTS: &[&str] = &[
    "LongTermDebtAndCapitalLeaseObligationsIncludingCurrentMaturities",
    "LongTermDebt",
    "LongTermDebtAndCapitalLeaseObligations",
];
const ST_DEBT_COMBINED_CONCEPTS: &[&str] = &[
    "DebtCurrent",
    "CurrentBorrowingsAndCurrentPortionOfNoncurrentBorrowings",
];
const ST_DEBT_CURR_LT_CONCEPTS: &[&str] = &[
    "LongTermDebtCurrent",
    "LongTermDebtAndCapitalLeaseObligationsCurrent",
    "NotesPayableCurrent",
    "NotesAndLoansPayableCurrent",
    "CurrentPortionOfLongtermBorrowings",
];
const ST_DEBT_BORROWINGS_CONCEPTS: &[&str] = &[
    "ShortTermBorrowings",
    "CommercialPaper",
    "ShorttermBorrowings",
];
const TOTAL_DEBT_FALLBACK_CONCEPTS: &[&str] = &[
    "DebtAndCapitalLeaseObligations",
    "NotesAndLoansPayable",
    "NotesPayable",
    "Borrowings",
];
const EQUITY_CONCEPTS: &[&str] = &[
    "StockholdersEquity",
    "EquityAttributableToOwnersOfParent",
    "PartnersCapital",
];
const TOTAL_ASSETS_CONCEPTS: &[&str] = &["Assets"];
const CURRENT_ASSETS_CONCEPTS: &[&str] = &["AssetsCurrent"];
const CURRENT_LIABILITIES_CONCEPTS: &[&str] = &["LiabilitiesCurrent"];
const AR_CONCEPTS: &[&str] = &[
    "AccountsReceivableNetCurrent",
    "ReceivablesNetCurrentReceivables",
    "AccountsAndOtherReceivablesNetCurrent",
    "TradeAndOtherReceivablesWithCompanies",
];
const INVENTORY_CONCEPTS: &[&str] = &["InventoryNet", "Inventories", "InventoryGross"];
const PPE_CONCEPTS: &[&str] = &[
    "PropertyPlantAndEquipmentNet",
    "PropertyPlantAndEquipment",
    "InvestmentPropertyNet",
    "RealEstateHeldForInvestment",
];
const GOODWILL_CONCEPTS: &[&str] = &["Goodwill"];
const INTANGIBLES_CONCEPTS: &[&str] = &[
    "FiniteLivedIntangibleAssetsNet",
    "IntangibleAssetsNetExcludingGoodwill",
    "IndefiniteLivedIntangibleAssets",
    "IntangibleAssetsNet",
];
const OPERATING_LEASE_LIAB_CONCEPTS: &[&str] = &[
    "OperatingLeaseLiability",
    "OperatingLeaseLiabilityNoncurrent",
    "OperatingLeaseLiabilitiesNoncurrent",
];
const SBC_CONCEPTS: &[&str] = &[
    "ShareBasedCompensation",
    "AllocatedShareBasedCompensationExpense",
];
const INTEREST_EXPENSE_CONCEPTS: &[&str] = &[
    "InterestExpense",
    "InterestExpenseDebt",
    "InterestExpenseNonoperating",
    "InterestExpenseLongTermDebt",
];
const DIVIDENDS_PAID_CONCEPTS: &[&str] = &[
    "PaymentsOfDividendsCommonStock",
    "PaymentsOfDividends",
    "PaymentsOfDividendsPreferredStock",
];
const ACQUISITIONS_CONCEPTS: &[&str] = &[
    "PaymentsToAcquireBusinessesGross",
    "PaymentsToAcquireBusinessesNetOfCashAcquired",
    "PaymentsToAcquireBusinesses",
];
const DEBT_REPAYMENT_CONCEPTS: &[&str] = &[
    "RepaymentsOfLongTermDebt",
    "RepaymentsOfDebt",
    "RepaymentsOfShortTermDebt",
];
const DEBT_ISSUANCE_CONCEPTS: &[&str] = &[
    "ProceedsFromIssuanceOfLongTermDebt",
    "ProceedsFromIssuanceOfDebt",
    "ProceedsFromIssuanceOfNotes",
];
const CASH_CHANGE_CONCEPTS: &[&str] = &[
    "NetIncreaseDecreaseInCashCashEquivalentsAndRestrictedCash",
    "NetIncreaseDecreaseInCashAndCashEquivalents",
];
const COGS_CONCEPTS: &[&str] = &[
    "CostOfGoodsAndServicesSold",
    "CostOfRevenue",
    "CostOfGoodsSold",
];
const SGA_CONCEPTS: &[&str] = &[
    "SellingGeneralAndAdministrationExpense",
    "SellingGeneralAndAdministrativeExpense",
];
const TOTAL_LIABILITIES_CONCEPTS: &[&str] = &["Liabilities"];
const PREFERRED_STOCK_CONCEPTS: &[&str] = &["PreferredStockValue"];
const MINORITY_INTEREST_CONCEPTS: &[&str] = &[
    "MinorityInterest",
    "StockholdersEquityAttributableToNoncontrollingStockholders",
    "RedeemableNoncontrollingInterestEquityCarryingAmount",
];

/// Per-fact provenance captured while parsing: the filing and XBRL tag that produced
/// each bucket value (serialized into `fact_provenance_json`).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct FactMeta {
    accession_no: String,
    form: String,
    filed: String,
    concept: String,
}

/// A resolved flow bucket value carrying its source filing + XBRL tag.
#[derive(Debug, Clone)]
struct ResolvedFlow {
    form: String,
    filed: String,
    accn: String,
    concept: String,
    val: f64,
}

#[derive(Debug, Default)]
struct XbrlPeriodBucket {
    form: String,
    filed_date: String,
    revenue: Option<f64>,
    eps_diluted: Option<f64>,
    operating_income: Option<f64>,
    da: Option<f64>,
    net_income: Option<f64>,
    ocf: Option<f64>,
    capex: Option<f64>,
    buybacks: Option<f64>,
    cash_st_inv: Option<f64>,
    total_debt: Option<f64>,
    equity: Option<f64>,
    diluted_shares: Option<f64>,
    total_assets: Option<f64>,
    current_assets: Option<f64>,
    current_liabilities: Option<f64>,
    accounts_receivable: Option<f64>,
    inventory: Option<f64>,
    ppe_net: Option<f64>,
    goodwill_intangibles: Option<f64>,
    operating_lease_liability: Option<f64>,
    sbc: Option<f64>,
    interest_expense: Option<f64>,
    cogs: Option<f64>,
    sga: Option<f64>,
    total_liabilities: Option<f64>,
    preferred_stock: Option<f64>,
    minority_interest: Option<f64>,
    dividends_paid: Option<f64>,
    acquisitions: Option<f64>,
    debt_repayment: Option<f64>,
    debt_issuance: Option<f64>,
    cash_change: Option<f64>,
    accession_no: String,
    fact_meta: HashMap<String, FactMeta>,
}

/// Pure parser for SEC EDGAR XBRL `companyfacts` JSON.
/// Extracts 5 years of quarterly (`Q1`–`Q4`, deriving standalone `Q2`/`Q3`/`Q4` from YTD/FY
/// for both income-statement and cash-flow-statement items) plus annual `FY` actuals and
/// balance-sheet instant snapshots (cash, non-overlapping debt, equity).
pub fn parse_xbrl_company_facts_json(
    body: &str,
    symbol: &str,
) -> Result<Vec<SecXbrlQuarterRecord>> {
    let root: serde_json::Value = parse_source_json("edgar_xbrl", "XBRL companyfacts JSON", body)?;

    let Some(facts) = root.get("facts") else {
        return Ok(Vec::new());
    };

    let primary_ccy = detect_primary_currency(facts);
    let ccy_slice = [primary_ccy.as_str()];
    let eps_unit = format!("{primary_ccy}/shares");
    let eps_slice = [eps_unit.as_str()];

    let rev_flows = collect_flow_points(facts, REVENUE_CONCEPTS, &ccy_slice, false);
    let opinc_flows = collect_flow_points(facts, OPINC_CONCEPTS, &ccy_slice, false);
    let ni_flows = collect_flow_points(facts, NET_INCOME_CONCEPTS, &ccy_slice, false);
    let eps_flows = collect_flow_points(facts, EPS_CONCEPTS, &eps_slice, false);
    let shares_flows = collect_flow_points(facts, DILUTED_SHARES_CONCEPTS, &["shares"], false);
    let da_flows = collect_flow_points(facts, DA_COMBINED_CONCEPTS, &ccy_slice, true);
    let ocf_flows = collect_flow_points(facts, OCF_CONCEPTS, &ccy_slice, false);
    let capex_flows = collect_flow_points(facts, CAPEX_CONCEPTS, &ccy_slice, true);
    let buyback_flows = collect_flow_points(facts, BUYBACK_CONCEPTS, &ccy_slice, true);
    let sbc_flows = collect_flow_points(facts, SBC_CONCEPTS, &ccy_slice, false);
    let interest_flows = collect_flow_points(facts, INTEREST_EXPENSE_CONCEPTS, &ccy_slice, true);
    let dividends_flows = collect_flow_points(facts, DIVIDENDS_PAID_CONCEPTS, &ccy_slice, true);
    let acquisitions_flows = collect_flow_points(facts, ACQUISITIONS_CONCEPTS, &ccy_slice, true);
    let debt_repay_flows = collect_flow_points(facts, DEBT_REPAYMENT_CONCEPTS, &ccy_slice, true);
    let debt_issue_flows = collect_flow_points(facts, DEBT_ISSUANCE_CONCEPTS, &ccy_slice, false);
    let cash_change_flows = collect_flow_points(facts, CASH_CHANGE_CONCEPTS, &ccy_slice, false);
    let cogs_flows = collect_flow_points(facts, COGS_CONCEPTS, &ccy_slice, true);
    let sga_flows = collect_flow_points(facts, SGA_CONCEPTS, &ccy_slice, true);

    // Resolve standalone quarters (including derived Q2/Q3/Q4 from YTD & FY) + FY
    let rev_resolved = resolve_flow_series(&rev_flows, true);
    let opinc_resolved = resolve_flow_series(&opinc_flows, true);
    let ni_resolved = resolve_flow_series(&ni_flows, true);
    // Standalone 3M EPS from 10-Q takes precedence; derive missing Q4 EPS as FY - 9M YTD.
    let eps_resolved = resolve_flow_series(&eps_flows, true);
    let shares_resolved = resolve_flow_series(&shares_flows, false); // non-additive weighted avg
    let da_resolved = resolve_flow_series(&da_flows, true);
    let ocf_resolved = resolve_flow_series(&ocf_flows, true);
    let capex_resolved = resolve_flow_series(&capex_flows, true);
    let buyback_resolved = resolve_flow_series(&buyback_flows, true);
    let sbc_resolved = resolve_flow_series(&sbc_flows, true);
    let interest_resolved = resolve_flow_series(&interest_flows, true);
    let dividends_resolved = resolve_flow_series(&dividends_flows, true);
    let acquisitions_resolved = resolve_flow_series(&acquisitions_flows, true);
    let debt_repay_resolved = resolve_flow_series(&debt_repay_flows, true);
    let debt_issue_resolved = resolve_flow_series(&debt_issue_flows, true);
    let cash_change_resolved = resolve_flow_series(&cash_change_flows, true);
    let cogs_resolved = resolve_flow_series(&cogs_flows, true);
    let sga_resolved = resolve_flow_series(&sga_flows, true);

    // Balance-sheet instant snapshots keyed by `end` date
    let cash_combined = collect_instant_points(facts, CASH_COMBINED_CONCEPTS, &ccy_slice);
    let cash_only = collect_instant_points(facts, CASH_ONLY_CONCEPTS, &ccy_slice);
    let st_inv = collect_instant_points(facts, ST_INV_CONCEPTS, &ccy_slice);
    let lt_debt_noncurrent = collect_instant_points(facts, LT_DEBT_NONCURRENT_CONCEPTS, &ccy_slice);
    let lt_debt_inclusive = collect_instant_points(facts, LT_DEBT_INCLUSIVE_CONCEPTS, &ccy_slice);
    let st_debt_combined = collect_instant_points(facts, ST_DEBT_COMBINED_CONCEPTS, &ccy_slice);
    let st_debt_curr_lt = collect_instant_points(facts, ST_DEBT_CURR_LT_CONCEPTS, &ccy_slice);
    let st_debt_borrow = collect_instant_points(facts, ST_DEBT_BORROWINGS_CONCEPTS, &ccy_slice);
    let debt_fallback = collect_instant_points(facts, TOTAL_DEBT_FALLBACK_CONCEPTS, &ccy_slice);
    let equity_inst = collect_instant_points(facts, EQUITY_CONCEPTS, &ccy_slice);
    let total_assets_inst = collect_instant_points(facts, TOTAL_ASSETS_CONCEPTS, &ccy_slice);
    let current_assets_inst = collect_instant_points(facts, CURRENT_ASSETS_CONCEPTS, &ccy_slice);
    let current_liabilities_inst =
        collect_instant_points(facts, CURRENT_LIABILITIES_CONCEPTS, &ccy_slice);
    let ar_inst = collect_instant_points(facts, AR_CONCEPTS, &ccy_slice);
    let inventory_inst = collect_instant_points(facts, INVENTORY_CONCEPTS, &ccy_slice);
    let ppe_inst = collect_instant_points(facts, PPE_CONCEPTS, &ccy_slice);
    let goodwill_inst = collect_instant_points(facts, GOODWILL_CONCEPTS, &ccy_slice);
    let intangibles_inst = collect_instant_points(facts, INTANGIBLES_CONCEPTS, &ccy_slice);
    let lease_liab_inst = collect_instant_points(facts, OPERATING_LEASE_LIAB_CONCEPTS, &ccy_slice);
    let total_liabilities_inst =
        collect_instant_points(facts, TOTAL_LIABILITIES_CONCEPTS, &ccy_slice);
    let preferred_stock_inst =
        collect_instant_points(facts, PREFERRED_STOCK_CONCEPTS, &ccy_slice);
    let minority_interest_inst =
        collect_instant_points(facts, MINORITY_INTEREST_CONCEPTS, &ccy_slice);

    let mut buckets: HashMap<(String, String), XbrlPeriodBucket> = HashMap::new();

    macro_rules! merge_series {
        ($series:expr, $field:ident) => {
            for ((end_str, fp), rf) in $series {
                let b = buckets.entry((end_str, fp)).or_default();
                b.$field = Some(rf.val);
                b.fact_meta.insert(
                    stringify!($field).to_string(),
                    FactMeta {
                        accession_no: rf.accn.clone(),
                        form: rf.form.clone(),
                        filed: rf.filed.clone(),
                        concept: rf.concept.clone(),
                    },
                );
                if b.filed_date.is_empty() || rf.filed >= b.filed_date {
                    b.form = rf.form.clone();
                    b.filed_date = rf.filed.clone();
                    b.accession_no = rf.accn.clone();
                }
            }
        };
    }

    merge_series!(rev_resolved, revenue);
    merge_series!(opinc_resolved, operating_income);
    merge_series!(ni_resolved, net_income);
    merge_series!(eps_resolved, eps_diluted);
    merge_series!(shares_resolved, diluted_shares);
    merge_series!(da_resolved, da);
    merge_series!(ocf_resolved, ocf);
    merge_series!(capex_resolved, capex);
    merge_series!(buyback_resolved, buybacks);
    merge_series!(sbc_resolved, sbc);
    merge_series!(interest_resolved, interest_expense);
    merge_series!(dividends_resolved, dividends_paid);
    merge_series!(acquisitions_resolved, acquisitions);
    merge_series!(debt_repay_resolved, debt_repayment);
    merge_series!(debt_issue_resolved, debt_issuance);
    merge_series!(cash_change_resolved, cash_change);
    merge_series!(cogs_resolved, cogs);
    merge_series!(sga_resolved, sga);

    // Attach balance-sheet instant snapshots to every bucket matching `period_end`
    for ((end_str, _), b) in buckets.iter_mut() {
        b.cash_st_inv = cash_combined.get(end_str).map(|c| c.val).or_else(|| {
            cash_only
                .get(end_str)
                .map(|c| c.val + st_inv.get(end_str).map(|s| s.val.max(0.0)).unwrap_or(0.0))
        });

        let st_part = if let Some(d) = st_debt_combined.get(end_str) {
            Some(d.val.max(0.0))
        } else {
            match (st_debt_curr_lt.get(end_str), st_debt_borrow.get(end_str)) {
                (Some(a), Some(b_v)) => Some(a.val.max(0.0) + b_v.val.max(0.0)),
                (Some(a), None) => Some(a.val.max(0.0)),
                (None, Some(b_v)) => Some(b_v.val.max(0.0)),
                (None, None) => None,
            }
        };
        let lt_noncurrent_part = lt_debt_noncurrent.get(end_str).map(|d| d.val.max(0.0));
        let lt_inclusive_part = lt_debt_inclusive.get(end_str).map(|d| d.val.max(0.0));
        let st_borrow_part = st_debt_borrow.get(end_str).map(|d| d.val.max(0.0));
        b.total_debt = match (lt_noncurrent_part, lt_inclusive_part, st_part) {
            (Some(lt), _, Some(st)) => Some(lt + st),
            (Some(lt), _, None) => Some(lt),
            (None, Some(lt_inc), _) => Some(lt_inc + st_borrow_part.unwrap_or(0.0)),
            (None, None, Some(st)) => Some(st),
            (None, None, None) => debt_fallback.get(end_str).map(|d| d.val.max(0.0)),
        };

        b.equity = equity_inst.get(end_str).map(|e| e.val);

        let set = |b: &mut XbrlPeriodBucket,
                   field: &str,
                   series: &HashMap<String, InstantPoint>|
         -> Option<f64> {
            series.get(end_str).map(|pt| {
                attach_instant_meta(b, field, pt);
                pt.val
            })
        };
        b.total_assets = set(b, "total_assets", &total_assets_inst);
        b.current_assets = set(b, "current_assets", &current_assets_inst);
        b.current_liabilities = set(b, "current_liabilities", &current_liabilities_inst);
        b.accounts_receivable = set(b, "accounts_receivable", &ar_inst);
        b.inventory = set(b, "inventory", &inventory_inst);
        b.ppe_net = set(b, "ppe_net", &ppe_inst);
        b.operating_lease_liability = set(b, "operating_lease_liability", &lease_liab_inst);
        b.total_liabilities = set(b, "total_liabilities", &total_liabilities_inst);
        b.preferred_stock = set(b, "preferred_stock", &preferred_stock_inst);
        b.minority_interest = set(b, "minority_interest", &minority_interest_inst);

        // Goodwill + intangibles: sum whichever tags exist; provenance keeps both tags.
        let g_pt = goodwill_inst.get(end_str);
        let i_pt = intangibles_inst.get(end_str);
        b.goodwill_intangibles = match (g_pt, i_pt) {
            (Some(g), Some(i)) => Some(g.val + i.val),
            (Some(g), None) => Some(g.val),
            (None, Some(i)) => Some(i.val),
            (None, None) => None,
        };
        let gi = match (g_pt, i_pt) {
            (Some(g), Some(i)) => Some((
                if g.filed >= i.filed { g } else { i },
                format!("{},{}", g.concept, i.concept),
            )),
            (Some(g), None) => Some((g, g.concept.clone())),
            (None, Some(i)) => Some((i, i.concept.clone())),
            (None, None) => None,
        };
        if let Some((pt, concept)) = gi {
            attach_instant_meta(b, "goodwill_intangibles", pt);
            if let Some(meta) = b.fact_meta.get_mut("goodwill_intangibles") {
                meta.concept = concept;
            }
        }
    }

    let now = Utc::now().timestamp();
    let sym = symbol.to_uppercase();
    let mut quarterly: Vec<SecXbrlQuarterRecord> = Vec::new();
    let mut annual: Vec<SecXbrlQuarterRecord> = Vec::new();

    for ((period_end, fiscal_period), b) in buckets {
        let rec = SecXbrlQuarterRecord {
            symbol: sym.clone(),
            period_end,
            fiscal_period: fiscal_period.clone(),
            form: b.form,
            revenue_usd: b.revenue,
            eps_diluted: b.eps_diluted,
            operating_income_usd: b.operating_income,
            da_usd: b.da,
            net_income_usd: b.net_income,
            ocf_usd: b.ocf,
            capex_usd: b.capex,
            buybacks_usd: b.buybacks,
            cash_st_inv_usd: b.cash_st_inv,
            total_debt_usd: b.total_debt,
            equity_usd: b.equity,
            diluted_shares: b.diluted_shares,
            total_assets_usd: b.total_assets,
            current_assets_usd: b.current_assets,
            current_liabilities_usd: b.current_liabilities,
            accounts_receivable_usd: b.accounts_receivable,
            inventory_usd: b.inventory,
            ppe_net_usd: b.ppe_net,
            goodwill_intangibles_usd: b.goodwill_intangibles,
            operating_lease_liability_usd: b.operating_lease_liability,
            sbc_usd: b.sbc,
            interest_expense_usd: b.interest_expense,
            cogs_usd: b.cogs,
            sga_usd: b.sga,
            total_liabilities_usd: b.total_liabilities,
            preferred_stock_usd: b.preferred_stock,
            minority_interest_usd: b.minority_interest,
            dividends_paid_usd: b.dividends_paid,
            acquisitions_usd: b.acquisitions,
            debt_repayment_usd: b.debt_repayment,
            debt_issuance_usd: b.debt_issuance,
            cash_change_usd: b.cash_change,
            accession_no: if b.accession_no.is_empty() {
                None
            } else {
                Some(b.accession_no)
            },
            fact_provenance_json: if b.fact_meta.is_empty() {
                None
            } else {
                serde_json::to_string(&b.fact_meta).ok()
            },
            currency: Some(primary_ccy.clone()),
            filed_date: if b.filed_date.is_empty() {
                None
            } else {
                Some(b.filed_date)
            },
            updated_at: now,
        };
        if fiscal_period == "FY" {
            annual.push(rec);
        } else {
            quarterly.push(rec);
        }
    }

    quarterly.sort_by(|a, b| b.period_end.cmp(&a.period_end));
    quarterly.truncate(20); // 5 full years of quarterly history
    annual.sort_by(|a, b| b.period_end.cmp(&a.period_end));
    annual.truncate(6); // 6 annual points needed for 5-year CAGRs and ROIIC

    let mut combined = quarterly;
    combined.extend(annual);
    combined.sort_by(|a, b| b.period_end.cmp(&a.period_end));
    Ok(combined)
}

fn detect_primary_currency(facts: &serde_json::Value) -> String {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for taxonomy in ["us-gaap", "ifrs-full"] {
        let Some(tax_obj) = facts.get(taxonomy).and_then(|v| v.as_object()) else {
            continue;
        };
        for concept in REVENUE_CONCEPTS.iter().chain(NET_INCOME_CONCEPTS.iter()) {
            let Some(units) = tax_obj
                .get(*concept)
                .and_then(|c| c.get("units"))
                .and_then(|u| u.as_object())
            else {
                continue;
            };
            for (k, v) in units {
                if k.len() == 3
                    && k.chars().all(|c| c.is_ascii_uppercase())
                    && let Some(arr) = v.as_array()
                    && !arr.is_empty()
                {
                    *counts.entry(k.clone()).or_insert(0) += arr.len();
                }
            }
        }
    }
    counts
        .into_iter()
        .max_by(|(ka, ca), (kb, cb)| {
            ca.cmp(cb)
                .then_with(|| (ka == "USD").cmp(&(kb == "USD")))
                .then_with(|| kb.cmp(ka))
        })
        .map(|(k, _)| k)
        .unwrap_or_else(|| "USD".to_string())
}

fn collect_flow_points(
    facts: &serde_json::Value,
    concepts: &[&str],
    unit_keys: &[&str],
    take_abs: bool,
) -> Vec<FlowPoint> {
    // Deduplicate by (start, end, span): prefer newer `filed` date, and on equal `filed` date prefer lower `priority` index.
    let mut best: HashMap<(NaiveDate, NaiveDate, FlowSpan), FlowPoint> = HashMap::new();

    for taxonomy in ["us-gaap", "ifrs-full"] {
        let Some(tax_obj) = facts.get(taxonomy).and_then(|v| v.as_object()) else {
            continue;
        };
        for (priority, concept) in concepts.iter().enumerate() {
            let Some(entries) = extract_unit_entries(tax_obj.get(*concept), unit_keys) else {
                continue;
            };
            for e in entries {
                let Some(mut pt) =
                    classify_flow_entry(&e, priority, format!("{taxonomy}:{concept}"))
                else {
                    continue;
                };
                if take_abs {
                    pt.val = pt.val.abs();
                }
                let key = (pt.start, pt.end, pt.span);
                match best.get(&key) {
                    Some(cur) => {
                        let better = pt.filed > cur.filed
                            || (pt.filed == cur.filed && pt.priority < cur.priority);
                        if better {
                            best.insert(key, pt);
                        }
                    }
                    None => {
                        best.insert(key, pt);
                    }
                }
            }
        }
    }
    let mut pts: Vec<FlowPoint> = best.into_values().collect();
    pts.sort_by(|a, b| {
        b.filed
            .cmp(&a.filed)
            .then_with(|| b.end.cmp(&a.end))
            .then_with(|| a.priority.cmp(&b.priority))
            .then_with(|| a.start.cmp(&b.start))
    });
    pts
}

fn collect_instant_points(
    facts: &serde_json::Value,
    concepts: &[&str],
    unit_keys: &[&str],
) -> HashMap<String, InstantPoint> {
    let mut best: HashMap<String, InstantPoint> = HashMap::new();
    for taxonomy in ["us-gaap", "ifrs-full"] {
        let Some(tax_obj) = facts.get(taxonomy).and_then(|v| v.as_object()) else {
            continue;
        };
        for (priority, concept) in concepts.iter().enumerate() {
            let Some(entries) = extract_unit_entries(tax_obj.get(*concept), unit_keys) else {
                continue;
            };
            for e in entries {
                if e.start.is_some() {
                    continue; // Balance sheet instant facts have no `start`
                }
                let Some(val) = e.val.filter(|v| v.is_finite()) else {
                    continue;
                };
                let Some(form) = e.form.as_deref().map(str::trim) else {
                    continue;
                };
                if !matches!(form, "10-Q" | "10-K" | "10-Q/A" | "10-K/A" | "20-F") {
                    continue;
                }
                let Some(end_str) = e.end.as_deref().map(str::trim).filter(|s| s.len() == 10)
                else {
                    continue;
                };
                let filed = e.filed.clone().unwrap_or_default();
                let pt = InstantPoint {
                    filed,
                    accn: e.accn.clone().unwrap_or_default(),
                    form: form.to_string(),
                    concept: format!("{taxonomy}:{concept}"),
                    priority,
                    val,
                };
                match best.get(end_str) {
                    Some(cur) => {
                        let better = pt.filed > cur.filed
                            || (pt.filed == cur.filed && pt.priority < cur.priority);
                        if better {
                            best.insert(end_str.to_string(), pt);
                        }
                    }
                    None => {
                        best.insert(end_str.to_string(), pt);
                    }
                }
            }
        }
    }
    best
}

/// Resolves standalone `Q1`–`Q4` and `FY` buckets from collected flow points,
/// optionally deriving missing standalone `Q2`/`Q3` (from YTD diffs) and `Q4` (from `FY - 9M YTD`).
fn resolve_flow_series(
    points: &[FlowPoint],
    derive_from_ytd: bool,
) -> HashMap<(String, String), ResolvedFlow> {
    let mut out: HashMap<(String, String), ResolvedFlow> = HashMap::new();
    let mut q3m_list: Vec<&FlowPoint> = Vec::new();
    let mut ytd6_list: Vec<&FlowPoint> = Vec::new();
    let mut ytd9_list: Vec<&FlowPoint> = Vec::new();
    let mut fy_list: Vec<&FlowPoint> = Vec::new();

    for p in points {
        match p.span {
            FlowSpan::Q3m => {
                q3m_list.push(p);
                let key = (p.end_str.clone(), p.fiscal_period.clone());
                let replace = out.get(&key).map(|rf| p.filed > rf.filed).unwrap_or(true);
                if replace {
                    out.insert(
                        key,
                        ResolvedFlow {
                            form: p.form.clone(),
                            filed: p.filed.clone(),
                            accn: p.accn.clone(),
                            concept: p.concept.clone(),
                            val: p.val,
                        },
                    );
                }
            }
            FlowSpan::Ytd6m => ytd6_list.push(p),
            FlowSpan::Ytd9m => ytd9_list.push(p),
            FlowSpan::Fy12m => {
                fy_list.push(p);
                let key = (p.end_str.clone(), "FY".to_string());
                let replace = out.get(&key).map(|rf| p.filed > rf.filed).unwrap_or(true);
                if replace {
                    out.insert(
                        key,
                        ResolvedFlow {
                            form: p.form.clone(),
                            filed: p.filed.clone(),
                            accn: p.accn.clone(),
                            concept: p.concept.clone(),
                            val: p.val,
                        },
                    );
                }
            }
        }
    }

    if !derive_from_ytd {
        return out;
    }

    let same_fy_start = |a: NaiveDate, b: NaiveDate| (a - b).num_days().abs() <= 5;

    // Derive standalone Q2 = YTD_6M - Q1(3M) when missing
    for y6 in &ytd6_list {
        let already = out.keys().any(|(e, fp)| e == &y6.end_str && fp != "FY");
        if already {
            continue;
        }
        if let Some(q1) = q3m_list.iter().find(|q| {
            same_fy_start(q.start, y6.start) && (60..=115).contains(&(y6.end - q.end).num_days())
        }) {
            out.insert((y6.end_str.clone(), "Q2".to_string()), derived_diff(y6, q1));
        }
    }

    // Derive standalone Q3 = YTD_9M - YTD_6M when missing
    for y9 in &ytd9_list {
        let already = out.keys().any(|(e, fp)| e == &y9.end_str && fp != "FY");
        if already {
            continue;
        }
        if let Some(y6) = ytd6_list.iter().find(|y| {
            same_fy_start(y.start, y9.start) && (60..=115).contains(&(y9.end - y.end).num_days())
        }) {
            out.insert((y9.end_str.clone(), "Q3".to_string()), derived_diff(y9, y6));
        }
    }

    // Derive standalone Q4 = FY_12M - YTD_9M when missing
    for fy in &fy_list {
        let already = out.keys().any(|(e, fp)| e == &fy.end_str && fp != "FY");
        if already {
            continue;
        }
        if let Some(y9) = ytd9_list.iter().find(|y| {
            same_fy_start(y.start, fy.start) && (60..=115).contains(&(fy.end - y.end).num_days())
        }) {
            out.insert((fy.end_str.clone(), "Q4".to_string()), derived_diff(fy, y9));
        }
    }

    out
}

/// Derived YTD-diff value: provenance carries both component tags and the later-filed
/// filing so derived numbers remain auditable.
fn derived_diff(minuend: &FlowPoint, subtrahend: &FlowPoint) -> ResolvedFlow {
    let dominant = if minuend.filed >= subtrahend.filed {
        minuend
    } else {
        subtrahend
    };
    ResolvedFlow {
        form: minuend.form.clone(),
        filed: dominant.filed.clone(),
        accn: dominant.accn.clone(),
        concept: format!("{} - {}", minuend.concept, subtrahend.concept),
        val: clean_diff(minuend.val - subtrahend.val),
    }
}

fn attach_instant_meta(b: &mut XbrlPeriodBucket, field: &str, pt: &InstantPoint) {
    b.fact_meta.insert(
        field.to_string(),
        FactMeta {
            accession_no: pt.accn.clone(),
            form: pt.form.clone(),
            filed: pt.filed.clone(),
            concept: pt.concept.clone(),
        },
    );
}

fn clean_diff(v: f64) -> f64 {
    // Eliminate binary float dust on small per-share differences (e.g., 8.98 - 6.88 = 2.0999999999999996)
    // without altering large dollar flows.
    if v.abs() < 1e6 {
        (v * 10_000.0).round() / 10_000.0
    } else {
        v
    }
}

fn extract_unit_entries(
    concept_val: Option<&serde_json::Value>,
    unit_keys: &[&str],
) -> Option<Vec<XbrlFactEntry>> {
    let units = concept_val?.get("units")?.as_object()?;
    for key in unit_keys {
        if let Some(arr) = units.get(*key)
            && let Ok(entries) = serde_json::from_value::<Vec<XbrlFactEntry>>(arr.clone())
        {
            return Some(entries);
        }
    }
    None
}

fn classify_flow_entry(e: &XbrlFactEntry, priority: usize, concept: String) -> Option<FlowPoint> {
    let val = e.val.filter(|v| v.is_finite())?;
    let form = e.form.as_deref()?.trim();
    if !matches!(form, "10-Q" | "10-K" | "10-Q/A" | "10-K/A" | "20-F") {
        return None;
    }
    let start_str = e.start.as_deref()?.trim();
    let end_str = e.end.as_deref()?.trim();
    let start = NaiveDate::parse_from_str(start_str, "%Y-%m-%d").ok()?;
    let end = NaiveDate::parse_from_str(end_str, "%Y-%m-%d").ok()?;
    let days = (end - start).num_days();

    let raw_fp = e.fp.as_deref().unwrap_or("").trim().to_uppercase();
    let frame = e.frame.as_deref().unwrap_or("").trim().to_uppercase();

    let (span, fiscal_period) = if (60..=115).contains(&days) {
        let fp = if matches!(raw_fp.as_str(), "Q1" | "Q2" | "Q3" | "Q4") {
            raw_fp
        } else if frame.ends_with("Q1") {
            "Q1".to_string()
        } else if frame.ends_with("Q2") {
            "Q2".to_string()
        } else if frame.ends_with("Q3") {
            "Q3".to_string()
        } else if frame.ends_with("Q4") || raw_fp == "FY" {
            "Q4".to_string()
        } else {
            "Q".to_string()
        };
        (FlowSpan::Q3m, fp)
    } else if (155..=205).contains(&days) {
        (FlowSpan::Ytd6m, "YTD6".to_string())
    } else if (245..=295).contains(&days) {
        (FlowSpan::Ytd9m, "YTD9".to_string())
    } else if (330..=400).contains(&days) && (form.starts_with("10-K") || form == "20-F") {
        (FlowSpan::Fy12m, "FY".to_string())
    } else {
        return None;
    };

    Some(FlowPoint {
        start,
        end,
        end_str: end_str.to_string(),
        span,
        fiscal_period,
        form: form.to_string(),
        filed: e.filed.clone().unwrap_or_default(),
        accn: e.accn.clone().unwrap_or_default(),
        concept,
        priority,
        val,
    })
}
