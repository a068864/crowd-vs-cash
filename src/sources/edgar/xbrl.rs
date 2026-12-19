use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;

use chrono::{NaiveDate, Utc};
use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};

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
}

const MULTI_CLASS_SHARE_SPREAD_RATIO: f64 = 1.05;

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
    multi_class_ambiguous: bool,
}

#[derive(Debug, Clone)]
struct InstantPoint {
    filed: String,
    accn: String,
    form: String,
    concept: String,
    priority: usize,
    val: f64,
    multi_class_ambiguous: bool,
}

const REVENUE_CONCEPTS: &[&str] = &[
    "Revenues",
    "RevenuesNetOfInterestExpense",
    "RevenueFromContractWithCustomerExcludingAssessedTax",
    "SalesRevenueNet",
    "RevenueFromContractWithCustomerIncludingAssessedTax",
    "RevenueFromContractWithCustomer",
    "Revenue",
    "RealEstateRevenueNet",
    "OperatingLeaseLeaseIncome",
];
const BANK_NII_CONCEPTS: &[&str] = &["InterestIncomeExpenseNet"];
const BANK_NONINTEREST_INCOME_CONCEPTS: &[&str] = &["NoninterestIncome"];
const OPINC_CONCEPTS: &[&str] = &["OperatingIncomeLoss", "ProfitLossFromOperatingActivities"];
const NET_INCOME_CONCEPTS: &[&str] = &[
    "NetIncomeLoss",
    "ProfitLossAttributableToOwnersOfParent",
    "ProfitLoss",
];
const EPS_CONCEPTS: &[&str] = &["EarningsPerShareDiluted", "DilutedEarningsLossPerShare"];
const BASIC_SHARES_INSTANT_CONCEPTS: &[&str] = &[
    "EntityCommonStockSharesOutstanding",
    "CommonStockSharesOutstanding",
];
const TAX_EXPENSE_CONCEPTS: &[&str] = &["IncomeTaxExpenseBenefit"];
const PRETAX_INCOME_CONCEPTS: &[&str] = &[
    "IncomeLossFromContinuingOperationsBeforeIncomeTaxesExtraordinaryItemsNoncontrollingInterest",
    "IncomeLossFromContinuingOperationsBeforeIncomeTaxesMinorityInterestAndIncomeLossFromEquityMethodInvestments",
    "IncomeLossFromContinuingOperationsBeforeIncomeTaxesDomestic",
    "ProfitLossBeforeTax",
];
const DILUTED_SHARES_CONCEPTS: &[&str] = &[
    "WeightedAverageNumberOfDilutedSharesOutstanding",
    "WeightedAverageNumberOfShareOutstandingBasicAndDiluted",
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
    "RealEstateDepreciationAndAmortization",
];
const DA_DEP_COMPONENT_CONCEPTS: &[&str] = &["Depreciation"];
const DA_AMORT_COMPONENT_CONCEPTS: &[&str] = &["AmortizationOfIntangibleAssets"];
const OCF_CONCEPTS: &[&str] = &[
    "NetCashProvidedByUsedInOperatingActivities",
    "NetCashProvidedByUsedInOperatingActivitiesContinuingOperations",
    "CashFlowsFromUsedInOperatingActivities",
];
const CAPEX_CONCEPTS: &[&str] = &[
    "PaymentsToAcquirePropertyPlantAndEquipment",
    "PaymentsToAcquireProductiveAssets",
    "PaymentsToAcquireOtherPropertyPlantAndEquipment",
    "PaymentsToAcquirePropertyPlantAndEquipmentAndIntangibleAssets",
    "PaymentsToAcquireOilAndGasPropertyAndEquipment",
    "PaymentsToAcquireMachineryAndEquipment",
    "PurchaseOfPropertyPlantAndEquipmentClassifiedAsInvestingActivities",
    "PurchaseOfPropertyPlantAndEquipment",
    "AdditionsToPropertyPlantAndEquipment",
];
const CAP_SOFTWARE_CONCEPTS: &[&str] = &[
    "PaymentsToDevelopSoftware",
    "CapitalizedComputerSoftwareAdditions",
];
const RE_GAIN_LOSS_NET_CONCEPTS: &[&str] = &[
    "GainsLossesOnSalesOfInvestmentRealEstate",
    "GainLossOnSaleOfProperties",
];
const RE_GAIN_COMPONENT_CONCEPTS: &[&str] = &["GainOnSaleOfProperties"];
const RE_LOSS_COMPONENT_CONCEPTS: &[&str] = &["LossOnSaleOfProperties"];
const BUYBACK_CONCEPTS: &[&str] = &[
    "PaymentsForRepurchaseOfCommonStock",
    "PaymentsForRepurchaseOfEquity",
    "PaymentsToAcquireOrRedeemEntitysShares",
    "PurchaseOfTreasuryShares",
];
const REPURCHASED_SHARES_CONCEPTS: &[&str] = &[
    "StockRepurchasedDuringPeriodShares",
    "StockRepurchasedAndRetiredDuringPeriodShares",
    "TreasuryStockSharesAcquired",
];
const COMMERCIAL_PAPER_CONCEPTS: &[&str] = &["CommercialPaper"];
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
    "LongTermDebtAndCapitalLeaseObligations",
    "LongTermNotesAndLoans",
    "LongTermNotesPayable",
    "NoncurrentPortionOfNoncurrentBorrowings",
    "LongtermBorrowings",
    "ConvertibleDebtNoncurrent",
    "ConvertibleLongTermNotesPayable",
    "ConvertibleSeniorNotes",
    "LongTermDebtExcludingCurrentMaturities",
    "LongTermLineOfCredit",
    "SeniorLongTermNotes",
    "SubordinatedDebt",
    "FinanceLeaseLiabilityNoncurrent",
];
// Total LT-debt tags that often already include current maturities; pair only with short-term borrowings.
const LT_DEBT_INCLUSIVE_CONCEPTS: &[&str] = &[
    "LongTermDebtAndCapitalLeaseObligationsIncludingCurrentMaturities",
    "LongTermDebtAndFinanceLeaseObligations",
    "LongTermDebtAndFinanceLeaseObligationsIncludingCurrentMaturities",
    "DebtLongtermAndShorttermCombinedAmount",
    "LongTermDebt",
];
// Footnote-only debt slices: used only when neither primary noncurrent nor inclusive LT-debt tags exist.
const LT_DEBT_FOOTNOTE_CONCEPTS: &[&str] = &[
    "OtherLongTermDebtNoncurrent",
    "UnsecuredLongTermDebt",
    "SeniorNotes",
];
const ST_DEBT_COMBINED_CONCEPTS: &[&str] = &[
    "DebtCurrent",
    "CurrentBorrowingsAndCurrentPortionOfNoncurrentBorrowings",
];
const ST_DEBT_CURR_LT_CONCEPTS: &[&str] = &[
    "LongTermDebtCurrent",
    "LongTermDebtAndCapitalLeaseObligationsCurrent",
    "LongTermDebtAndFinanceLeaseObligationsCurrent",
    "ShortTermDebtAndCurrentMaturitiesOfLongTermDebt",
    "NotesPayableCurrent",
    "NotesAndLoansPayableCurrent",
    "CurrentPortionOfLongtermBorrowings",
    "ConvertibleDebtCurrent",
    "FinanceLeaseLiabilityCurrent",
];
const ST_DEBT_BORROWINGS_CONCEPTS: &[&str] = &[
    "ShortTermBorrowings",
    "CommercialPaper",
    "ShorttermBorrowings",
    "ShortTermBankLoansAndNotesPayable",
    "LinesOfCreditCurrent",
];
const DEBT_MATURITY_1Y_CONCEPTS: &[&str] =
    &["LongTermDebtMaturitiesRepaymentsOfPrincipalInNextTwelveMonths"];
const TOTAL_DEBT_FALLBACK_CONCEPTS: &[&str] = &[
    "DebtAndCapitalLeaseObligations",
    "ConvertibleDebt",
    "ConvertibleNotesPayable",
    "FinanceLeaseLiability",
    "LineOfCredit",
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
    "ReceivablesNetCurrent",
    "AccountsAndOtherReceivablesNetCurrent",
    "TradeAndOtherReceivablesWithCompanies",
    "TradeAndOtherCurrentReceivables",
];
const INVENTORY_CONCEPTS: &[&str] = &["InventoryNet", "Inventories", "InventoryGross"];
const PPE_CONCEPTS: &[&str] = &[
    "PropertyPlantAndEquipmentNet",
    "PropertyPlantAndEquipmentAndFinanceLeaseRightOfUseAssetAfterAccumulatedDepreciationAndAmortization",
    "PropertyPlantAndEquipment",
    "InvestmentPropertyNet",
    "RealEstateHeldForInvestment",
];
const GOODWILL_CONCEPTS: &[&str] = &["Goodwill"];
const INTANGIBLES_CONCEPTS: &[&str] = &[
    "IntangibleAssetsNetExcludingGoodwill",
    "IntangibleAssetsNet",
    "FiniteLivedIntangibleAssetsNet",
    "IndefiniteLivedIntangibleAssets",
];
const OPERATING_LEASE_LIAB_COMBINED_CONCEPTS: &[&str] = &["OperatingLeaseLiability"];
const OPERATING_LEASE_LIAB_NONCURRENT_CONCEPTS: &[&str] = &[
    "OperatingLeaseLiabilityNoncurrent",
    "OperatingLeaseLiabilitiesNoncurrent",
];
const OPERATING_LEASE_LIAB_CURRENT_CONCEPTS: &[&str] = &[
    "OperatingLeaseLiabilityCurrent",
    "OperatingLeaseLiabilitiesCurrent",
];
const SBC_CONCEPTS: &[&str] = &[
    "ShareBasedCompensation",
    "AllocatedShareBasedCompensationExpense",
    "ExpenseFromShareBasedPaymentTransactionsWithEmployees",
];
const INTEREST_EXPENSE_CONCEPTS: &[&str] = &[
    "InterestExpense",
    "InterestExpenseDebt",
    "InterestExpenseNonoperating",
    "InterestExpenseLongTermDebt",
];
const DIVIDENDS_PAID_CONCEPTS: &[&str] = &[
    "PaymentsOfDividends",
    "PaymentsOfDividendsCommonStock",
    "PaymentsOfDividendsPreferredStock",
];
const ACQUISITIONS_CONCEPTS: &[&str] = &[
    "PaymentsToAcquireBusinessesNetOfCashAcquired",
    "PaymentsToAcquireBusinesses",
    "PaymentsToAcquireBusinessesGross",
];
const DEBT_REPAYMENT_CONCEPTS: &[&str] = &[
    "RepaymentsOfDebt",
    "RepaymentsOfLongTermDebt",
    "RepaymentsOfShortTermDebt",
];
const DEBT_ISSUANCE_CONCEPTS: &[&str] = &[
    "ProceedsFromIssuanceOfDebt",
    "ProceedsFromIssuanceOfLongTermDebt",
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
const SGA_SELLING_COMPONENT_CONCEPTS: &[&str] = &["SellingAndMarketingExpense", "SellingExpense"];
const SGA_GA_COMPONENT_CONCEPTS: &[&str] = &["GeneralAndAdministrativeExpense"];
const TOTAL_LIABILITIES_CONCEPTS: &[&str] = &["Liabilities"];
const PREFERRED_STOCK_CONCEPTS: &[&str] = &[
    "PreferredStockValue",
    "ConvertiblePreferredStockValue",
    "RedeemablePreferredStockCarryingAmount",
    "TemporaryEquityCarryingAmountAttributableToParent",
];
const MINORITY_PERMANENT_CONCEPTS: &[&str] = &[
    "MinorityInterest",
    "NoncontrollingInterests",
    "StockholdersEquityAttributableToNoncontrollingStockholders",
];
const MINORITY_REDEEMABLE_CONCEPTS: &[&str] =
    &["RedeemableNoncontrollingInterestEquityCarryingAmount"];

// Strictly sorted ASCII list of every XBRL concept tag inspected by this parser.
// The streaming deserializer skips all other concepts via `IgnoredAny` without allocating.
const KNOWN_CONCEPTS: &[&str] = &[
    "AccountsAndOtherReceivablesNetCurrent",
    "AccountsReceivableNetCurrent",
    "AdditionsToPropertyPlantAndEquipment",
    "AdjustmentsForDepreciationAndAmortisationExpense",
    "AllocatedShareBasedCompensationExpense",
    "AmortizationOfIntangibleAssets",
    "Assets",
    "AssetsCurrent",
    "AvailableForSaleSecuritiesCurrent",
    "AvailableForSaleSecuritiesDebtSecuritiesCurrent",
    "Borrowings",
    "CapitalizedComputerSoftwareAdditions",
    "Cash",
    "CashAndCashEquivalents",
    "CashAndCashEquivalentsAtCarryingValue",
    "CashCashEquivalentsAndShortTermInvestments",
    "CashFlowsFromUsedInOperatingActivities",
    "CommercialPaper",
    "CommonStockSharesOutstanding",
    "ConvertibleDebt",
    "ConvertibleDebtCurrent",
    "ConvertibleDebtNoncurrent",
    "ConvertibleLongTermNotesPayable",
    "ConvertibleNotesPayable",
    "ConvertiblePreferredStockValue",
    "ConvertibleSeniorNotes",
    "CostOfGoodsAndServicesSold",
    "CostOfGoodsSold",
    "CostOfRevenue",
    "CurrentBorrowingsAndCurrentPortionOfNoncurrentBorrowings",
    "CurrentPortionOfLongtermBorrowings",
    "DebtAndCapitalLeaseObligations",
    "DebtCurrent",
    "DebtLongtermAndShorttermCombinedAmount",
    "DebtSecuritiesCurrent",
    "Depreciation",
    "DepreciationAmortizationAndAccretionNet",
    "DepreciationAndAmortisationExpense",
    "DepreciationAndAmortization",
    "DepreciationDepletionAndAmortization",
    "DilutedEarningsLossPerShare",
    "DilutedWeightedAverageShares",
    "EarningsPerShareDiluted",
    "EntityCommonStockSharesOutstanding",
    "EquityAttributableToOwnersOfParent",
    "ExpenseFromShareBasedPaymentTransactionsWithEmployees",
    "FinanceLeaseLiability",
    "FinanceLeaseLiabilityCurrent",
    "FinanceLeaseLiabilityNoncurrent",
    "FiniteLivedIntangibleAssetsNet",
    "GainLossOnSaleOfProperties",
    "GainOnSaleOfProperties",
    "GainsLossesOnSalesOfInvestmentRealEstate",
    "GeneralAndAdministrativeExpense",
    "Goodwill",
    "IncomeLossFromContinuingOperationsBeforeIncomeTaxesDomestic",
    "IncomeLossFromContinuingOperationsBeforeIncomeTaxesExtraordinaryItemsNoncontrollingInterest",
    "IncomeLossFromContinuingOperationsBeforeIncomeTaxesMinorityInterestAndIncomeLossFromEquityMethodInvestments",
    "IncomeTaxExpenseBenefit",
    "IndefiniteLivedIntangibleAssets",
    "IntangibleAssetsNet",
    "IntangibleAssetsNetExcludingGoodwill",
    "InterestExpense",
    "InterestExpenseDebt",
    "InterestExpenseLongTermDebt",
    "InterestExpenseNonoperating",
    "InterestIncomeExpenseNet",
    "Inventories",
    "InventoryGross",
    "InventoryNet",
    "InvestmentPropertyNet",
    "Liabilities",
    "LiabilitiesCurrent",
    "LineOfCredit",
    "LinesOfCreditCurrent",
    "LongTermDebt",
    "LongTermDebtAndCapitalLeaseObligations",
    "LongTermDebtAndCapitalLeaseObligationsCurrent",
    "LongTermDebtAndCapitalLeaseObligationsIncludingCurrentMaturities",
    "LongTermDebtAndFinanceLeaseObligations",
    "LongTermDebtAndFinanceLeaseObligationsCurrent",
    "LongTermDebtAndFinanceLeaseObligationsIncludingCurrentMaturities",
    "LongTermDebtCurrent",
    "LongTermDebtExcludingCurrentMaturities",
    "LongTermDebtMaturitiesRepaymentsOfPrincipalInNextTwelveMonths",
    "LongTermDebtNoncurrent",
    "LongTermLineOfCredit",
    "LongTermNotesAndLoans",
    "LongTermNotesPayable",
    "LongtermBorrowings",
    "LossOnSaleOfProperties",
    "MarketableSecuritiesCurrent",
    "MinorityInterest",
    "NetCashProvidedByUsedInOperatingActivities",
    "NetCashProvidedByUsedInOperatingActivitiesContinuingOperations",
    "NetIncomeLoss",
    "NetIncreaseDecreaseInCashAndCashEquivalents",
    "NetIncreaseDecreaseInCashCashEquivalentsAndRestrictedCash",
    "NoncontrollingInterests",
    "NoncurrentPortionOfNoncurrentBorrowings",
    "NoninterestIncome",
    "NotesAndLoansPayable",
    "NotesAndLoansPayableCurrent",
    "NotesPayable",
    "NotesPayableCurrent",
    "OperatingIncomeLoss",
    "OperatingLeaseLeaseIncome",
    "OperatingLeaseLiabilitiesCurrent",
    "OperatingLeaseLiabilitiesNoncurrent",
    "OperatingLeaseLiability",
    "OperatingLeaseLiabilityCurrent",
    "OperatingLeaseLiabilityNoncurrent",
    "OtherLongTermDebtNoncurrent",
    "OtherShortTermInvestments",
    "PartnersCapital",
    "PaymentsForRepurchaseOfCommonStock",
    "PaymentsForRepurchaseOfEquity",
    "PaymentsOfDividends",
    "PaymentsOfDividendsCommonStock",
    "PaymentsOfDividendsPreferredStock",
    "PaymentsToAcquireBusinesses",
    "PaymentsToAcquireBusinessesGross",
    "PaymentsToAcquireBusinessesNetOfCashAcquired",
    "PaymentsToAcquireMachineryAndEquipment",
    "PaymentsToAcquireOilAndGasPropertyAndEquipment",
    "PaymentsToAcquireOrRedeemEntitysShares",
    "PaymentsToAcquireOtherPropertyPlantAndEquipment",
    "PaymentsToAcquireProductiveAssets",
    "PaymentsToAcquirePropertyPlantAndEquipment",
    "PaymentsToAcquirePropertyPlantAndEquipmentAndIntangibleAssets",
    "PaymentsToDevelopSoftware",
    "PreferredStockValue",
    "ProceedsFromIssuanceOfDebt",
    "ProceedsFromIssuanceOfLongTermDebt",
    "ProceedsFromIssuanceOfNotes",
    "ProfitLoss",
    "ProfitLossAttributableToOwnersOfParent",
    "ProfitLossBeforeTax",
    "ProfitLossFromOperatingActivities",
    "PropertyPlantAndEquipment",
    "PropertyPlantAndEquipmentAndFinanceLeaseRightOfUseAssetAfterAccumulatedDepreciationAndAmortization",
    "PropertyPlantAndEquipmentNet",
    "PurchaseOfPropertyPlantAndEquipment",
    "PurchaseOfPropertyPlantAndEquipmentClassifiedAsInvestingActivities",
    "PurchaseOfTreasuryShares",
    "RealEstateDepreciationAndAmortization",
    "RealEstateHeldForInvestment",
    "RealEstateRevenueNet",
    "ReceivablesNetCurrent",
    "RedeemableNoncontrollingInterestEquityCarryingAmount",
    "RedeemablePreferredStockCarryingAmount",
    "RepaymentsOfDebt",
    "RepaymentsOfLongTermDebt",
    "RepaymentsOfShortTermDebt",
    "Revenue",
    "RevenueFromContractWithCustomer",
    "RevenueFromContractWithCustomerExcludingAssessedTax",
    "RevenueFromContractWithCustomerIncludingAssessedTax",
    "Revenues",
    "RevenuesNetOfInterestExpense",
    "SalesRevenueNet",
    "SellingAndMarketingExpense",
    "SellingExpense",
    "SellingGeneralAndAdministrationExpense",
    "SellingGeneralAndAdministrativeExpense",
    "SeniorLongTermNotes",
    "SeniorNotes",
    "ShareBasedCompensation",
    "ShortTermBankLoansAndNotesPayable",
    "ShortTermBorrowings",
    "ShortTermDebtAndCurrentMaturitiesOfLongTermDebt",
    "ShortTermInvestments",
    "ShorttermBorrowings",
    "ShorttermDepositsNotClassifiedAsCashEquivalents",
    "StockRepurchasedAndRetiredDuringPeriodShares",
    "StockRepurchasedDuringPeriodShares",
    "StockholdersEquity",
    "StockholdersEquityAttributableToNoncontrollingStockholders",
    "SubordinatedDebt",
    "TemporaryEquityCarryingAmountAttributableToParent",
    "TradeAndOtherCurrentReceivables",
    "TradeAndOtherReceivablesWithCompanies",
    "TreasuryStockSharesAcquired",
    "UnsecuredLongTermDebt",
    "WeightedAverageNumberOfDilutedSharesOutstanding",
    "WeightedAverageNumberOfShareOutstandingBasicAndDiluted",
    "WeightedAverageNumberOfSharesOutstandingBasic",
    "WeightedAverageShares",
];

type UnitMap = HashMap<String, Vec<XbrlFactEntry>>;
type ConceptMap = HashMap<String, UnitMap>;

#[derive(Default)]
struct XbrlFacts {
    taxonomies: [ConceptMap; 3], // [0] = "us-gaap", [1] = "ifrs-full", [2] = "dei"
    has_facts: bool,
}

#[derive(Default, Deserialize)]
struct ConceptUnitsOnly {
    #[serde(default)]
    units: UnitMap,
}

struct FilteredTaxonomy(ConceptMap);

impl<'de> Deserialize<'de> for FilteredTaxonomy {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct TaxVisitor;
        impl<'de> Visitor<'de> for TaxVisitor {
            type Value = FilteredTaxonomy;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("taxonomy concept map")
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut out = HashMap::new();
                while let Some(key) = map.next_key::<Cow<'de, str>>()? {
                    if KNOWN_CONCEPTS.binary_search(&key.as_ref()).is_ok() {
                        let concept: ConceptUnitsOnly = map.next_value()?;
                        out.insert(key.into_owned(), concept.units);
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(FilteredTaxonomy(out))
            }
        }
        deserializer.deserialize_map(TaxVisitor)
    }
}

struct FactsDeserialize([ConceptMap; 3]);

impl<'de> Deserialize<'de> for FactsDeserialize {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        deserializer.deserialize_map(XbrlFactsSectionVisitor)
    }
}

struct XbrlFactsSectionVisitor;

impl<'de> Deserialize<'de> for XbrlFacts {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct RootVisitor;
        impl<'de> Visitor<'de> for RootVisitor {
            type Value = XbrlFacts;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("companyfacts root object")
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut out = XbrlFacts::default();
                while let Some(key) = map.next_key::<Cow<'de, str>>()? {
                    if key == "facts" {
                        let parsed: FactsDeserialize = map.next_value()?;
                        out.taxonomies = parsed.0;
                        out.has_facts = true;
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(out)
            }
        }
        deserializer.deserialize_map(RootVisitor)
    }
}

impl<'de> Visitor<'de> for XbrlFactsSectionVisitor {
    type Value = FactsDeserialize;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("companyfacts.facts object")
    }

    fn visit_map<A: MapAccess<'de>>(
        self,
        mut map: A,
    ) -> std::result::Result<Self::Value, A::Error> {
        let mut taxonomies: [ConceptMap; 3] = [HashMap::new(), HashMap::new(), HashMap::new()];
        while let Some(key) = map.next_key::<Cow<'de, str>>()? {
            match key.as_ref() {
                "us-gaap" => taxonomies[0] = map.next_value::<FilteredTaxonomy>()?.0,
                "ifrs-full" => taxonomies[1] = map.next_value::<FilteredTaxonomy>()?.0,
                "dei" => taxonomies[2] = map.next_value::<FilteredTaxonomy>()?.0,
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(FactsDeserialize(taxonomies))
    }
}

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
    multi_class_ambiguous: bool,
}

#[derive(Debug, Default)]
struct XbrlPeriodBucket {
    fiscal_period: String,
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
    short_term_debt: Option<f64>,
    equity: Option<f64>,
    basic_shares: Option<f64>,
    diluted_shares: Option<f64>,
    repurchased_shares: Option<f64>,
    commercial_paper: Option<f64>,
    tax_expense: Option<f64>,
    pretax_income: Option<f64>,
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
    real_estate_gain_on_sale: Option<f64>,
    accession_no: String,
    fact_meta: std::collections::BTreeMap<String, FactMeta>,
}

fn exceeds_cutoff(filed: &str, cutoff_filed: Option<&str>) -> bool {
    let Some(cutoff) = cutoff_filed else {
        return false;
    };
    let f = filed.trim();
    !f.is_empty() && f > cutoff
}

fn concept_all_tags_in(concept: &str, allowed: &[&str]) -> bool {
    let base = concept.strip_suffix(" - sum(Q1..Q3)").unwrap_or(concept);
    let mut any = false;
    for part in base.split(" - ") {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            return false;
        }
        let tag = trimmed.split_once(':').map_or(trimmed, |(_, t)| t);
        if !allowed.contains(&tag) {
            return false;
        }
        any = true;
    }
    any
}

fn is_ppe_only_capex_concept(concept: &str) -> bool {
    concept_all_tags_in(
        concept,
        &[
            "PaymentsToAcquirePropertyPlantAndEquipment",
            "AdditionsToPropertyPlantAndEquipment",
        ],
    )
}

fn is_asc606_contract_revenue_concept(concept: &str) -> bool {
    concept_all_tags_in(
        concept,
        &[
            "RevenueFromContractWithCustomerExcludingAssessedTax",
            "RevenueFromContractWithCustomerIncludingAssessedTax",
            "RevenueFromContractWithCustomer",
        ],
    )
}

fn field_materially_changed(old: Option<f64>, new: Option<f64>) -> bool {
    match (old, new) {
        (None, Some(_)) => true,
        (Some(o), Some(n)) => (n - o).abs() > 1e-6 * o.abs().max(1.0),
        _ => false,
    }
}

fn has_material_financial_change(old: &SecXbrlQuarterRecord, new: &XbrlPeriodBucket) -> bool {
    let pairs = [
        (old.revenue_usd, new.revenue),
        (old.eps_diluted, new.eps_diluted),
        (old.operating_income_usd, new.operating_income),
        (old.da_usd, new.da),
        (old.net_income_usd, new.net_income),
        (old.ocf_usd, new.ocf),
        (old.capex_usd, new.capex),
        (old.buybacks_usd, new.buybacks),
        (old.cash_st_inv_usd, new.cash_st_inv),
        (old.total_debt_usd, new.total_debt),
        (old.short_term_debt_usd, new.short_term_debt),
        (old.equity_usd, new.equity),
        (old.basic_shares, new.basic_shares),
        (old.diluted_shares, new.diluted_shares),
        (old.repurchased_shares, new.repurchased_shares),
        (old.commercial_paper_usd, new.commercial_paper),
        (old.tax_expense_usd, new.tax_expense),
        (old.pretax_income_usd, new.pretax_income),
        (old.total_assets_usd, new.total_assets),
        (old.current_assets_usd, new.current_assets),
        (old.current_liabilities_usd, new.current_liabilities),
        (old.accounts_receivable_usd, new.accounts_receivable),
        (old.inventory_usd, new.inventory),
        (old.ppe_net_usd, new.ppe_net),
        (old.goodwill_intangibles_usd, new.goodwill_intangibles),
        (
            old.operating_lease_liability_usd,
            new.operating_lease_liability,
        ),
        (old.sbc_usd, new.sbc),
        (old.interest_expense_usd, new.interest_expense),
        (old.cogs_usd, new.cogs),
        (old.sga_usd, new.sga),
        (old.total_liabilities_usd, new.total_liabilities),
        (old.dividends_paid_usd, new.dividends_paid),
        (old.acquisitions_usd, new.acquisitions),
        (old.debt_repayment_usd, new.debt_repayment),
        (old.debt_issuance_usd, new.debt_issuance),
        (old.cash_change_usd, new.cash_change),
        (old.preferred_stock_usd, new.preferred_stock),
        (old.minority_interest_usd, new.minority_interest),
        (
            old.real_estate_gain_on_sale_usd,
            new.real_estate_gain_on_sale,
        ),
    ];
    pairs
        .into_iter()
        .any(|(o, n)| field_materially_changed(o, n))
}

fn collect_cutoff_dates(
    facts: &[ConceptMap; 3],
    min_end: &str,
    max_end: &str,
) -> (std::collections::BTreeSet<String>, bool) {
    let mut per_end_filed: HashMap<String, std::collections::BTreeSet<String>> = HashMap::new();
    let mut all_cutoffs = std::collections::BTreeSet::new();
    for tax_obj in facts {
        for units in tax_obj.values() {
            for entries in units.values() {
                for e in entries {
                    let Some(form) = e.form.as_deref().map(str::trim) else {
                        continue;
                    };
                    if !matches!(
                        form,
                        "10-Q" | "10-K" | "10-Q/A" | "10-K/A" | "20-F" | "20-F/A"
                    ) {
                        continue;
                    }
                    let Some(end_str) = e.end.as_deref().map(str::trim).filter(|s| s.len() == 10)
                    else {
                        continue;
                    };
                    if end_str < min_end || end_str > max_end {
                        continue;
                    }
                    let Some(filed) = e.filed.as_deref().map(str::trim).filter(|s| s.len() == 10)
                    else {
                        continue;
                    };
                    all_cutoffs.insert(filed.to_string());
                    per_end_filed
                        .entry(end_str.to_string())
                        .or_default()
                        .insert(filed.to_string());
                }
            }
        }
    }
    let has_multiple = per_end_filed.values().any(|s| s.len() > 1);
    (all_cutoffs, has_multiple)
}

#[expect(
    clippy::too_many_arguments,
    reason = "flat record constructor from parsed period bucket"
)]
fn bucket_to_record(
    sym: &str,
    primary_ccy: &str,
    now: i64,
    period_end: String,
    is_annual: bool,
    fiscal_period: String,
    b: XbrlPeriodBucket,
    earliest_filed: &HashMap<(String, bool), String>,
) -> SecXbrlQuarterRecord {
    let first_filed_date = earliest_filed
        .get(&(period_end.clone(), is_annual))
        .or_else(|| {
            if !is_annual && fiscal_period == "Q4" {
                earliest_filed.get(&(period_end.clone(), true))
            } else {
                None
            }
        })
        .cloned()
        .or_else(|| (!b.filed_date.is_empty()).then(|| b.filed_date.clone()));
    let effective_filed_date = first_filed_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| (!b.filed_date.trim().is_empty()).then_some(b.filed_date.trim()))
        .unwrap_or(period_end.as_str())
        .to_string();
    SecXbrlQuarterRecord {
        symbol: sym.to_string(),
        period_end,
        fiscal_period,
        effective_filed_date,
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
        short_term_debt_usd: b.short_term_debt,
        equity_usd: b.equity,
        basic_shares: b.basic_shares,
        diluted_shares: b.diluted_shares,
        repurchased_shares: b.repurchased_shares,
        commercial_paper_usd: b.commercial_paper,
        tax_expense_usd: b.tax_expense,
        pretax_income_usd: b.pretax_income,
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
        real_estate_gain_on_sale_usd: b.real_estate_gain_on_sale,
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
        currency: Some(primary_ccy.to_string()),
        filed_date: if b.filed_date.is_empty() {
            None
        } else {
            Some(b.filed_date)
        },
        first_filed_date,
        updated_at: now,
    }
}

/// Pure parser for SEC EDGAR XBRL `companyfacts` JSON.
/// Extracts 5 years of quarterly (`Q1`–`Q4`, deriving standalone `Q2`/`Q3`/`Q4` from YTD/FY
/// for both income-statement and cash-flow-statement items) plus annual `FY` actuals and
/// balance-sheet instant snapshots (cash, non-overlapping debt, equity).
pub fn parse_xbrl_company_facts_json(
    body: &str,
    symbol: &str,
) -> Result<Vec<SecXbrlQuarterRecord>> {
    let parsed: XbrlFacts = parse_source_json("edgar_xbrl", "XBRL companyfacts JSON", body)?;

    if !parsed.has_facts {
        return Ok(Vec::new());
    }
    let facts = &parsed.taxonomies;
    let primary_ccy = detect_primary_currency(facts);

    let mut earliest_filed: HashMap<(String, bool), String> = HashMap::new();
    let latest_buckets = resolve_buckets_as_of(facts, &primary_ccy, None, &mut earliest_filed);

    // Collect all FY end dates so non-calendar fiscal quarters derive strictly from
    // elapsed days into the issuer's fiscal year (never from calendar `CYyyyyQq` frames).
    let mut fy_anchor_dates: Vec<NaiveDate> = latest_buckets
        .keys()
        .filter(|(_, is_annual)| *is_annual)
        .filter_map(|(end_str, _)| NaiveDate::parse_from_str(end_str, "%Y-%m-%d").ok())
        .collect();
    fy_anchor_dates.sort();
    fy_anchor_dates.dedup();

    let mut quarterly_keys: Vec<(String, String)> = Vec::new();
    let mut annual_keys: Vec<(String, String)> = Vec::new();
    for ((period_end, is_annual), b) in &latest_buckets {
        let fp = if *is_annual {
            "FY".to_string()
        } else {
            derive_fiscal_quarter_from_fy(period_end, &fy_anchor_dates).unwrap_or_else(|| {
                if b.fiscal_period.is_empty() {
                    "Q".to_string()
                } else {
                    b.fiscal_period.clone()
                }
            })
        };
        if *is_annual {
            annual_keys.push((period_end.clone(), fp));
        } else {
            quarterly_keys.push((period_end.clone(), fp));
        }
    }
    quarterly_keys.sort_by(|a, b| b.0.cmp(&a.0));
    quarterly_keys.truncate(28); // 7 full years of quarterly history for PIT 5y TTM
    annual_keys.sort_by(|a, b| b.0.cmp(&a.0));
    annual_keys.truncate(9); // >=9 annual periods (>=2,900d) so Q1-Q3 issuers retain >=6 FY points

    let mut retained_fps: HashMap<(String, bool), String> = HashMap::new();
    for (pe, fp) in quarterly_keys {
        retained_fps.insert((pe, false), fp);
    }
    for (pe, fp) in annual_keys {
        retained_fps.insert((pe, true), fp);
    }
    if retained_fps.is_empty() {
        return Ok(Vec::new());
    }

    let min_retained_end = retained_fps
        .keys()
        .map(|(pe, _)| pe.as_str())
        .min()
        .unwrap_or("9999-12-31");
    let max_retained_end = retained_fps
        .keys()
        .map(|(pe, _)| pe.as_str())
        .max()
        .unwrap_or("0000-01-01");
    let scan_min_end = NaiveDate::parse_from_str(min_retained_end, "%Y-%m-%d")
        .map(|d| {
            (d - chrono::Duration::days(365))
                .format("%Y-%m-%d")
                .to_string()
        })
        .unwrap_or_else(|_| min_retained_end.to_string());
    let (cutoffs, has_multiple_filings) =
        collect_cutoff_dates(facts, &scan_min_end, max_retained_end);

    let now = Utc::now().timestamp();
    let sym = symbol.to_uppercase();
    let mut out: Vec<SecXbrlQuarterRecord> = Vec::new();

    if !has_multiple_filings || cutoffs.is_empty() {
        for ((period_end, is_annual), b) in latest_buckets {
            let Some(fp) = retained_fps.get(&(period_end.clone(), is_annual)).cloned() else {
                continue;
            };
            out.push(bucket_to_record(
                &sym,
                &primary_ccy,
                now,
                period_end,
                is_annual,
                fp,
                b,
                &earliest_filed,
            ));
        }
    } else {
        let mut versions_by_key: HashMap<(String, bool), Vec<SecXbrlQuarterRecord>> =
            HashMap::new();
        for cutoff in &cutoffs {
            let mut scratch_earliest: HashMap<(String, bool), String> = HashMap::new();
            let snap = resolve_buckets_as_of(
                facts,
                &primary_ccy,
                Some(cutoff.as_str()),
                &mut scratch_earliest,
            );
            for ((period_end, is_annual), b) in snap {
                let Some(fp) = retained_fps.get(&(period_end.clone(), is_annual)).cloned() else {
                    continue;
                };
                let versions = versions_by_key
                    .entry((period_end.clone(), is_annual))
                    .or_default();
                if let Some(prev) = versions.last() {
                    if cutoff.as_str() > prev.effective_filed_date.as_str()
                        && has_material_financial_change(prev, &b)
                    {
                        let mut cand = bucket_to_record(
                            &sym,
                            &primary_ccy,
                            now,
                            period_end,
                            is_annual,
                            fp,
                            b,
                            &earliest_filed,
                        );
                        cand.effective_filed_date = cutoff.clone();
                        versions.push(cand);
                    }
                } else {
                    let mut cand = bucket_to_record(
                        &sym,
                        &primary_ccy,
                        now,
                        period_end,
                        is_annual,
                        fp,
                        b,
                        &earliest_filed,
                    );
                    let init_eff = cand
                        .first_filed_date
                        .as_deref()
                        .map(str::trim)
                        .filter(|f| !f.is_empty() && *f <= cutoff.as_str())
                        .unwrap_or(cutoff.as_str())
                        .to_string();
                    cand.effective_filed_date = init_eff;
                    versions.push(cand);
                }
            }
        }
        for ((period_end, is_annual), b) in latest_buckets {
            let key = (period_end.clone(), is_annual);
            if versions_by_key.contains_key(&key) {
                continue;
            }
            if let Some(fp) = retained_fps.get(&key).cloned() {
                versions_by_key
                    .entry(key)
                    .or_default()
                    .push(bucket_to_record(
                        &sym,
                        &primary_ccy,
                        now,
                        period_end,
                        is_annual,
                        fp,
                        b,
                        &earliest_filed,
                    ));
            }
        }
        for versions in versions_by_key.into_values() {
            out.extend(versions);
        }
    }

    out.sort_by(|a, b| {
        b.period_end
            .cmp(&a.period_end)
            .then_with(|| b.fiscal_period.cmp(&a.fiscal_period))
            .then_with(|| b.effective_filed_date.cmp(&a.effective_filed_date))
    });
    Ok(out)
}

#[expect(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "legacy XBRL bucket resolver predating complexity ratchet"
)]
fn resolve_buckets_as_of(
    facts: &[ConceptMap; 3],
    primary_ccy: &str,
    cutoff_filed: Option<&str>,
    earliest_filed: &mut HashMap<(String, bool), String>,
) -> HashMap<(String, bool), XbrlPeriodBucket> {
    let ccy_slice = [primary_ccy];
    let eps_unit = format!("{primary_ccy}/shares");
    let eps_slice = [eps_unit.as_str()];

    let rev_flows = collect_flow_points(
        facts,
        REVENUE_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let bank_nii_flows = collect_flow_points(
        facts,
        BANK_NII_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let bank_nonint_flows = collect_flow_points(
        facts,
        BANK_NONINTEREST_INCOME_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let opinc_flows = collect_flow_points(
        facts,
        OPINC_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let ni_flows = collect_flow_points(
        facts,
        NET_INCOME_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let eps_flows = collect_flow_points(
        facts,
        EPS_CONCEPTS,
        &eps_slice,
        cutoff_filed,
        earliest_filed,
    );
    let shares_flows = collect_flow_points_inner(
        facts,
        DILUTED_SHARES_CONCEPTS,
        &["shares"],
        true,
        cutoff_filed,
        earliest_filed,
    );
    let tax_flows = collect_flow_points(
        facts,
        TAX_EXPENSE_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let pretax_flows = collect_flow_points(
        facts,
        PRETAX_INCOME_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let da_flows = collect_flow_points(
        facts,
        DA_COMBINED_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let da_dep_flows = collect_flow_points(
        facts,
        DA_DEP_COMPONENT_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let da_amort_flows = collect_flow_points(
        facts,
        DA_AMORT_COMPONENT_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let ocf_flows = collect_flow_points(
        facts,
        OCF_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let capex_flows = collect_flow_points(
        facts,
        CAPEX_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let cap_sw_flows = collect_flow_points(
        facts,
        CAP_SOFTWARE_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let buyback_flows = collect_flow_points(
        facts,
        BUYBACK_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let repurchased_shares_flows = collect_flow_points(
        facts,
        REPURCHASED_SHARES_CONCEPTS,
        &["shares"],
        cutoff_filed,
        earliest_filed,
    );
    let sbc_flows = collect_flow_points(
        facts,
        SBC_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let interest_flows = collect_flow_points(
        facts,
        INTEREST_EXPENSE_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let dividends_flows = collect_flow_points(
        facts,
        DIVIDENDS_PAID_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let acquisitions_flows = collect_flow_points(
        facts,
        ACQUISITIONS_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let debt_repay_flows = collect_flow_points(
        facts,
        DEBT_REPAYMENT_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let debt_issue_flows = collect_flow_points(
        facts,
        DEBT_ISSUANCE_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let cash_change_flows = collect_flow_points(
        facts,
        CASH_CHANGE_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let cogs_flows = collect_flow_points(
        facts,
        COGS_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let sga_flows = collect_flow_points(
        facts,
        SGA_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let sga_sell_flows = collect_flow_points(
        facts,
        SGA_SELLING_COMPONENT_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let sga_ga_flows = collect_flow_points(
        facts,
        SGA_GA_COMPONENT_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let re_gain_loss_net_flows = collect_flow_points(
        facts,
        RE_GAIN_LOSS_NET_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let re_gain_comp_flows = collect_flow_points(
        facts,
        RE_GAIN_COMPONENT_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );
    let re_loss_comp_flows = collect_flow_points(
        facts,
        RE_LOSS_COMPONENT_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
        earliest_filed,
    );

    // Resolve standalone quarters (including derived Q2/Q3/Q4 from YTD & FY) + FY
    let mut rev_resolved = resolve_flow_series(&rev_flows, true, false);
    let bank_nii_resolved = resolve_flow_series(&bank_nii_flows, true, false);
    let bank_nonint_resolved = resolve_flow_series(&bank_nonint_flows, true, false);
    for (key, (fp_nii, rf_nii)) in bank_nii_resolved {
        let existing_is_asc606_only = rev_resolved
            .get(&key)
            .is_some_and(|(_, existing)| is_asc606_contract_revenue_concept(&existing.concept));
        if rev_resolved.contains_key(&key) && !existing_is_asc606_only {
            continue;
        }
        if let Some((_, rf_nonint)) = bank_nonint_resolved.get(&key) {
            let dominant = if filing_rank(&rf_nii.filed, &rf_nii.form, &rf_nii.accn)
                >= filing_rank(&rf_nonint.filed, &rf_nonint.form, &rf_nonint.accn)
            {
                &rf_nii
            } else {
                rf_nonint
            };
            rev_resolved.insert(
                key,
                (
                    fp_nii,
                    ResolvedFlow {
                        form: dominant.form.clone(),
                        filed: dominant.filed.clone(),
                        accn: dominant.accn.clone(),
                        concept: format!("{}+{}", rf_nii.concept, rf_nonint.concept),
                        val: rf_nii.val + rf_nonint.val,
                        multi_class_ambiguous: rf_nii.multi_class_ambiguous
                            || rf_nonint.multi_class_ambiguous,
                    },
                ),
            );
        } else if !existing_is_asc606_only {
            rev_resolved.insert(key, (fp_nii, rf_nii));
        }
    }

    let opinc_resolved = resolve_flow_series(&opinc_flows, true, false);
    let ni_resolved = resolve_flow_series(&ni_flows, true, false);
    // Diluted EPS is non-additive across quarters; never derive Q4 EPS as FY - 9M YTD.
    let eps_resolved = resolve_flow_series(&eps_flows, false, false);
    let shares_resolved = resolve_flow_series(&shares_flows, false, false); // non-additive weighted avg
    let tax_resolved = resolve_flow_series(&tax_flows, true, false);
    let pretax_resolved = resolve_flow_series(&pretax_flows, true, false);
    let da_combined_resolved = resolve_flow_series(&da_flows, true, true);
    let da_dep_resolved = resolve_flow_series(&da_dep_flows, true, true);
    let da_amort_resolved = resolve_flow_series(&da_amort_flows, true, true);
    let da_resolved = merge_component_sum(da_combined_resolved, da_dep_resolved, da_amort_resolved);
    let ocf_resolved = resolve_flow_series(&ocf_flows, true, false);
    let mut capex_resolved = resolve_flow_series(&capex_flows, true, true);
    let cap_sw_resolved = resolve_flow_series(&cap_sw_flows, true, true);
    for (key, (_, base_rf)) in &mut capex_resolved {
        if is_ppe_only_capex_concept(&base_rf.concept)
            && let Some((_, sw_rf)) = cap_sw_resolved.get(key)
            && sw_rf.val.is_finite()
            && sw_rf.val > 0.0
        {
            base_rf.val += sw_rf.val;
            base_rf.concept = format!("{},{}", base_rf.concept, sw_rf.concept);
            if filing_rank(&sw_rf.filed, &sw_rf.form, &sw_rf.accn)
                > filing_rank(&base_rf.filed, &base_rf.form, &base_rf.accn)
            {
                base_rf.form = sw_rf.form.clone();
                base_rf.filed = sw_rf.filed.clone();
                base_rf.accn = sw_rf.accn.clone();
            }
            base_rf.multi_class_ambiguous |= sw_rf.multi_class_ambiguous;
        }
    }

    let buyback_resolved = resolve_flow_series(&buyback_flows, true, true);
    let repurchased_shares_resolved = resolve_flow_series(&repurchased_shares_flows, true, true);
    let sbc_resolved = resolve_flow_series(&sbc_flows, true, true);
    let interest_resolved = resolve_flow_series(&interest_flows, true, true);
    let dividends_resolved = resolve_flow_series(&dividends_flows, true, true);
    // Net-of-cash acquisitions is signed (negative = net cash inflow when target cash > price).
    let acquisitions_resolved = resolve_flow_series(&acquisitions_flows, true, false);
    let debt_repay_resolved = resolve_flow_series(&debt_repay_flows, true, true);
    let debt_issue_resolved = resolve_flow_series(&debt_issue_flows, true, false);
    let cash_change_resolved = resolve_flow_series(&cash_change_flows, true, false);
    let cogs_resolved = resolve_flow_series(&cogs_flows, true, true);
    let sga_combined_resolved = resolve_flow_series(&sga_flows, true, true);
    let sga_sell_resolved = resolve_flow_series(&sga_sell_flows, true, true);
    let sga_ga_resolved = resolve_flow_series(&sga_ga_flows, true, true);
    let sga_resolved =
        merge_component_sum(sga_combined_resolved, sga_sell_resolved, sga_ga_resolved);

    let mut re_gain_on_sale_resolved = resolve_flow_series(&re_gain_loss_net_flows, true, false);
    let re_gain_comp_resolved = resolve_flow_series(&re_gain_comp_flows, true, true);
    let re_loss_comp_resolved = resolve_flow_series(&re_loss_comp_flows, true, true);
    let mut comp_keys: Vec<(String, bool)> = re_gain_comp_resolved
        .keys()
        .chain(re_loss_comp_resolved.keys())
        .cloned()
        .collect();
    comp_keys.sort();
    comp_keys.dedup();
    for key in comp_keys {
        if re_gain_on_sale_resolved.contains_key(&key) {
            continue;
        }
        match (
            re_gain_comp_resolved.get(&key),
            re_loss_comp_resolved.get(&key),
        ) {
            (Some((fp_g, rf_g)), Some((_, rf_l))) => {
                let dominant = if filing_rank(&rf_g.filed, &rf_g.form, &rf_g.accn)
                    >= filing_rank(&rf_l.filed, &rf_l.form, &rf_l.accn)
                {
                    rf_g
                } else {
                    rf_l
                };
                re_gain_on_sale_resolved.insert(
                    key,
                    (
                        fp_g.clone(),
                        ResolvedFlow {
                            form: dominant.form.clone(),
                            filed: dominant.filed.clone(),
                            accn: dominant.accn.clone(),
                            concept: format!("{}-{}", rf_g.concept, rf_l.concept),
                            val: rf_g.val - rf_l.val,
                            multi_class_ambiguous: rf_g.multi_class_ambiguous
                                || rf_l.multi_class_ambiguous,
                        },
                    ),
                );
            }
            (Some((fp_g, rf_g)), None) => {
                re_gain_on_sale_resolved.insert(key, (fp_g.clone(), rf_g.clone()));
            }
            (None, Some((fp_l, rf_l))) => {
                re_gain_on_sale_resolved.insert(
                    key,
                    (
                        fp_l.clone(),
                        ResolvedFlow {
                            form: rf_l.form.clone(),
                            filed: rf_l.filed.clone(),
                            accn: rf_l.accn.clone(),
                            concept: format!("-{}", rf_l.concept),
                            val: -rf_l.val,
                            multi_class_ambiguous: rf_l.multi_class_ambiguous,
                        },
                    ),
                );
            }
            (None, None) => {}
        }
    }

    // Balance-sheet instant snapshots keyed by `end` date
    let cash_combined =
        collect_instant_points(facts, CASH_COMBINED_CONCEPTS, &ccy_slice, cutoff_filed);
    let cash_only = collect_instant_points(facts, CASH_ONLY_CONCEPTS, &ccy_slice, cutoff_filed);
    let st_inv = collect_instant_points(facts, ST_INV_CONCEPTS, &ccy_slice, cutoff_filed);
    let lt_debt_noncurrent =
        collect_instant_points(facts, LT_DEBT_NONCURRENT_CONCEPTS, &ccy_slice, cutoff_filed);
    let lt_debt_inclusive =
        collect_instant_points(facts, LT_DEBT_INCLUSIVE_CONCEPTS, &ccy_slice, cutoff_filed);
    let lt_debt_footnote =
        collect_instant_points(facts, LT_DEBT_FOOTNOTE_CONCEPTS, &ccy_slice, cutoff_filed);
    let st_debt_combined =
        collect_instant_points(facts, ST_DEBT_COMBINED_CONCEPTS, &ccy_slice, cutoff_filed);
    let st_debt_curr_lt =
        collect_instant_points(facts, ST_DEBT_CURR_LT_CONCEPTS, &ccy_slice, cutoff_filed);
    let st_debt_borrow =
        collect_instant_points(facts, ST_DEBT_BORROWINGS_CONCEPTS, &ccy_slice, cutoff_filed);
    let commercial_paper_inst =
        collect_instant_points(facts, COMMERCIAL_PAPER_CONCEPTS, &ccy_slice, cutoff_filed);
    let debt_maturity_1y =
        collect_instant_points(facts, DEBT_MATURITY_1Y_CONCEPTS, &ccy_slice, cutoff_filed);
    let debt_fallback = collect_instant_points(
        facts,
        TOTAL_DEBT_FALLBACK_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
    );
    let equity_inst = collect_instant_points(facts, EQUITY_CONCEPTS, &ccy_slice, cutoff_filed);
    let (basic_shares_by_end, basic_shares_by_accn) =
        collect_basic_shares_instants(facts, BASIC_SHARES_INSTANT_CONCEPTS, cutoff_filed);
    let total_assets_inst =
        collect_instant_points(facts, TOTAL_ASSETS_CONCEPTS, &ccy_slice, cutoff_filed);
    let current_assets_inst =
        collect_instant_points(facts, CURRENT_ASSETS_CONCEPTS, &ccy_slice, cutoff_filed);
    let current_liabilities_inst = collect_instant_points(
        facts,
        CURRENT_LIABILITIES_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
    );
    let ar_inst = collect_instant_points(facts, AR_CONCEPTS, &ccy_slice, cutoff_filed);
    let inventory_inst =
        collect_instant_points(facts, INVENTORY_CONCEPTS, &ccy_slice, cutoff_filed);
    let ppe_inst = collect_instant_points(facts, PPE_CONCEPTS, &ccy_slice, cutoff_filed);
    let goodwill_inst = collect_instant_points(facts, GOODWILL_CONCEPTS, &ccy_slice, cutoff_filed);
    let intangibles_inst =
        collect_instant_points(facts, INTANGIBLES_CONCEPTS, &ccy_slice, cutoff_filed);
    let lease_liab_combined = collect_instant_points(
        facts,
        OPERATING_LEASE_LIAB_COMBINED_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
    );
    let lease_liab_noncurrent = collect_instant_points(
        facts,
        OPERATING_LEASE_LIAB_NONCURRENT_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
    );
    let lease_liab_current = collect_instant_points(
        facts,
        OPERATING_LEASE_LIAB_CURRENT_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
    );
    let total_liabilities_inst =
        collect_instant_points(facts, TOTAL_LIABILITIES_CONCEPTS, &ccy_slice, cutoff_filed);
    let preferred_stock_inst =
        collect_instant_points(facts, PREFERRED_STOCK_CONCEPTS, &ccy_slice, cutoff_filed);
    let minority_perm_inst =
        collect_instant_points(facts, MINORITY_PERMANENT_CONCEPTS, &ccy_slice, cutoff_filed);
    let minority_redeem_inst = collect_instant_points(
        facts,
        MINORITY_REDEEMABLE_CONCEPTS,
        &ccy_slice,
        cutoff_filed,
    );

    // Key buckets by (period_end, is_annual) so at most one quarterly bucket exists per
    // period_end and filing-level `fp` differences can never split one quarter into two rows.
    let mut buckets: HashMap<(String, bool), XbrlPeriodBucket> = HashMap::new();

    macro_rules! merge_series {
        ($series:expr, $field:ident) => {
            for ((end_str, is_annual), (fp, rf)) in $series {
                let b = buckets.entry((end_str, is_annual)).or_default();
                if is_annual {
                    b.fiscal_period = "FY".to_string();
                } else if fp_specificity(&fp, &rf.form) > fp_specificity(&b.fiscal_period, &b.form)
                {
                    b.fiscal_period = fp;
                } else if b.fiscal_period.is_empty() {
                    b.fiscal_period = fp;
                }
                if rf.multi_class_ambiguous {
                    b.$field = None;
                    b.fact_meta.insert(
                        format!("{}_multi_class", stringify!($field)),
                        FactMeta {
                            accession_no: rf.accn.clone(),
                            form: rf.form.clone(),
                            filed: rf.filed.clone(),
                            concept: format!("{}[multi_class_ambiguous]", rf.concept),
                        },
                    );
                } else {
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
                }
                let newer_filing = b.filed_date.is_empty()
                    || filing_rank(&rf.filed, &rf.form, &rf.accn)
                        > filing_rank(&b.filed_date, &b.form, &b.accession_no);
                if newer_filing {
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
    merge_series!(tax_resolved, tax_expense);
    merge_series!(pretax_resolved, pretax_income);
    merge_series!(da_resolved, da);
    merge_series!(ocf_resolved, ocf);
    merge_series!(capex_resolved, capex);
    merge_series!(buyback_resolved, buybacks);
    merge_series!(repurchased_shares_resolved, repurchased_shares);
    merge_series!(sbc_resolved, sbc);
    merge_series!(interest_resolved, interest_expense);
    merge_series!(dividends_resolved, dividends_paid);
    merge_series!(acquisitions_resolved, acquisitions);
    merge_series!(debt_repay_resolved, debt_repayment);
    merge_series!(debt_issue_resolved, debt_issuance);
    merge_series!(cash_change_resolved, cash_change);
    merge_series!(cogs_resolved, cogs);
    merge_series!(sga_resolved, sga);
    merge_series!(re_gain_on_sale_resolved, real_estate_gain_on_sale);

    // Attach balance-sheet instant snapshots to every bucket matching `period_end`
    for ((end_str, is_annual), b) in &mut buckets {
        b.cash_st_inv = if let Some(c) = cash_combined.get(end_str) {
            attach_instant_meta(b, "cash_st_inv", c);
            Some(c.val)
        } else if let Some(c) = cash_only.get(end_str) {
            if let Some(s) = st_inv.get(end_str) {
                let dom = if c.filed >= s.filed { c } else { s };
                attach_instant_meta(b, "cash_st_inv", dom);
                if let Some(meta) = b.fact_meta.get_mut("cash_st_inv") {
                    meta.concept = format!("{},{}", c.concept, s.concept);
                }
                Some(c.val + s.val.max(0.0))
            } else {
                attach_instant_meta(b, "cash_st_inv", c);
                Some(c.val)
            }
        } else {
            None
        };

        let st_part = if let Some(d) = st_debt_combined.get(end_str) {
            attach_instant_meta(b, "short_term_debt", d);
            Some(d.val.max(0.0))
        } else {
            match (st_debt_curr_lt.get(end_str), st_debt_borrow.get(end_str)) {
                (Some(a), Some(b_v)) => {
                    let dom = if a.filed >= b_v.filed { a } else { b_v };
                    attach_instant_meta(b, "short_term_debt", dom);
                    Some(a.val.max(0.0) + b_v.val.max(0.0))
                }
                (Some(a), None) => {
                    attach_instant_meta(b, "short_term_debt", a);
                    Some(a.val.max(0.0))
                }
                (None, Some(b_v)) => {
                    attach_instant_meta(b, "short_term_debt", b_v);
                    Some(b_v.val.max(0.0))
                }
                (None, None) => None,
            }
        };
        let maturity_1y_pt = debt_maturity_1y.get(end_str);
        b.short_term_debt = st_part.or_else(|| {
            maturity_1y_pt.map(|pt| {
                attach_instant_meta(b, "short_term_debt", pt);
                pt.val.max(0.0)
            })
        });
        let lt_noncurrent_pt = lt_debt_noncurrent.get(end_str);
        let lt_inclusive_pt = lt_debt_inclusive.get(end_str);
        let lt_footnote_pt = lt_debt_footnote.get(end_str);
        let st_borrow_pt = st_debt_borrow.get(end_str);
        let lt_noncurrent_part = lt_noncurrent_pt.map(|d| d.val.max(0.0));
        let lt_inclusive_part = lt_inclusive_pt.map(|d| d.val.max(0.0));
        let lt_footnote_part = lt_footnote_pt.map(|d| d.val.max(0.0));
        let st_borrow_part = st_borrow_pt.map(|d| d.val.max(0.0));
        let st_curr_lt_part = st_debt_curr_lt.get(end_str).map(|d| d.val.max(0.0));
        b.total_debt = match (lt_noncurrent_part, lt_inclusive_part, st_part) {
            (Some(lt), _, Some(st)) => {
                if let Some(pt) = lt_noncurrent_pt {
                    attach_instant_meta(b, "total_debt", pt);
                }
                Some(lt + st)
            }
            (Some(lt), _, None) => {
                if let Some(pt) = lt_noncurrent_pt {
                    attach_instant_meta(b, "total_debt", pt);
                }
                Some(lt)
            }
            (None, Some(lt_inc), _) => {
                if let Some(pt) = lt_inclusive_pt {
                    attach_instant_meta(b, "total_debt", pt);
                }
                // If an issuer tagged noncurrent-only debt under `LongTermDebt` (< current maturities),
                // include current maturities; otherwise `lt_inc` already includes current maturities.
                let extra_curr = st_curr_lt_part.filter(|curr| lt_inc < *curr).unwrap_or(0.0);
                Some(lt_inc + st_borrow_part.unwrap_or(0.0) + extra_curr)
            }
            (None, None, Some(st)) => {
                if let Some(pt) = lt_footnote_pt
                    .or_else(|| st_debt_combined.get(end_str))
                    .or_else(|| st_debt_curr_lt.get(end_str))
                    .or(st_borrow_pt)
                {
                    attach_instant_meta(b, "total_debt", pt);
                }
                Some(st + lt_footnote_part.unwrap_or(0.0))
            }
            (None, None, None) => {
                if let Some(pt) = lt_footnote_pt {
                    attach_instant_meta(b, "total_debt", pt);
                    Some(pt.val.max(0.0))
                } else if let Some(pt) = debt_fallback.get(end_str) {
                    attach_instant_meta(b, "total_debt", pt);
                    Some(pt.val.max(0.0))
                } else {
                    None
                }
            }
        };

        b.equity = equity_inst.get(end_str).map(|e| {
            attach_instant_meta(b, "equity", e);
            e.val
        });
        let accn_basic_pt = (!b.accession_no.is_empty())
            .then(|| basic_shares_by_accn.get(&b.accession_no))
            .flatten();
        let basic_pt = match accn_basic_pt {
            Some(pt) if pt.multi_class_ambiguous => Some(pt),
            _ => basic_shares_by_end.get(end_str).or(accn_basic_pt),
        };
        if let Some(pt) = basic_pt {
            if pt.multi_class_ambiguous {
                b.basic_shares = None;
                b.fact_meta.insert(
                    "basic_shares_multi_class".to_string(),
                    FactMeta {
                        accession_no: pt.accn.clone(),
                        form: pt.form.clone(),
                        filed: pt.filed.clone(),
                        concept: format!("{}[multi_class_ambiguous]", pt.concept),
                    },
                );
            } else {
                attach_instant_meta(b, "basic_shares", pt);
                b.basic_shares = Some(normalize_xbrl_share_scale(
                    pt.val,
                    b.net_income,
                    b.eps_diluted,
                ));
            }
        }
        b.diluted_shares = b
            .diluted_shares
            .map(|sh| normalize_xbrl_share_scale(sh, b.net_income, b.eps_diluted));

        // Non-additive diluted EPS (Bug 2): never subtract 9M YTD per-share EPS from FY EPS.
        // Instead, when a standalone ~90d quarter (e.g. Q4) lacks an explicit GAAP EPS fact,
        // derive it strictly from standalone net income / standalone ~90d diluted shares.
        if !*is_annual
            && b.eps_diluted.is_none()
            && !b.fact_meta.contains_key("diluted_shares_multi_class")
            && let (Some(ni), Some(sh)) = (b.net_income, b.diluted_shares)
            && ni.is_finite()
            && sh.is_finite()
            && sh > 0.0
        {
            let derived_eps = ni / sh;
            if derived_eps.is_finite() {
                b.eps_diluted = Some(derived_eps);
                if let Some(mut meta) = b
                    .fact_meta
                    .get("net_income")
                    .or_else(|| b.fact_meta.get("diluted_shares"))
                    .cloned()
                {
                    meta.concept =
                        "derived:NetIncomeLoss/WeightedAverageNumberOfDilutedSharesOutstanding"
                            .to_string();
                    b.fact_meta.insert("eps_diluted".to_string(), meta);
                }
            }
        }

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
        b.commercial_paper = set(b, "commercial_paper", &commercial_paper_inst);
        b.current_assets = set(b, "current_assets", &current_assets_inst);
        b.current_liabilities = set(b, "current_liabilities", &current_liabilities_inst);
        b.accounts_receivable = set(b, "accounts_receivable", &ar_inst);
        b.inventory = set(b, "inventory", &inventory_inst);
        b.ppe_net = set(b, "ppe_net", &ppe_inst);
        b.operating_lease_liability = if let Some(pt) = lease_liab_combined.get(end_str) {
            attach_instant_meta(b, "operating_lease_liability", pt);
            Some(pt.val)
        } else {
            match (
                lease_liab_noncurrent.get(end_str),
                lease_liab_current.get(end_str),
            ) {
                (Some(nc), Some(cur)) => {
                    let dom = if nc.filed >= cur.filed { nc } else { cur };
                    attach_instant_meta(b, "operating_lease_liability", dom);
                    if let Some(meta) = b.fact_meta.get_mut("operating_lease_liability") {
                        meta.concept = format!("{},{}", nc.concept, cur.concept);
                    }
                    Some(nc.val + cur.val)
                }
                (Some(nc), None) => {
                    attach_instant_meta(b, "operating_lease_liability", nc);
                    Some(nc.val)
                }
                (None, Some(cur)) => {
                    attach_instant_meta(b, "operating_lease_liability", cur);
                    Some(cur.val)
                }
                (None, None) => None,
            }
        };
        b.total_liabilities = set(b, "total_liabilities", &total_liabilities_inst);
        b.preferred_stock = set(b, "preferred_stock", &preferred_stock_inst);
        let perm_nci = minority_perm_inst.get(end_str);
        let red_nci = minority_redeem_inst.get(end_str);
        b.minority_interest = match (perm_nci, red_nci) {
            (Some(p), Some(r)) => {
                let dom = if p.filed >= r.filed { p } else { r };
                attach_instant_meta(b, "minority_interest", dom);
                if let Some(meta) = b.fact_meta.get_mut("minority_interest") {
                    meta.concept = format!("{},{}", p.concept, r.concept);
                }
                Some(p.val + r.val)
            }
            (Some(p), None) => {
                attach_instant_meta(b, "minority_interest", p);
                Some(p.val)
            }
            (None, Some(r)) => {
                attach_instant_meta(b, "minority_interest", r);
                Some(r.val)
            }
            (None, None) => None,
        };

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

    buckets
}

/// Repairs SEC XBRL unit-scale omissions where share counts are tagged in millions or
/// thousands (e.g. `708.3` instead of `708_300_000`) by cross-checking `net_income / eps_diluted`.
#[must_use]
pub fn normalize_xbrl_share_scale(
    shares: f64,
    net_income: Option<f64>,
    eps_diluted: Option<f64>,
) -> f64 {
    if !shares.is_finite() || shares <= 0.0 || shares >= 1_000_000.0 {
        return shares;
    }
    if let (Some(ni), Some(eps)) = (net_income, eps_diluted)
        && ni.is_finite()
        && eps.is_finite()
        && eps.abs() > 1e-6
        && ni.abs() > 1_000_000.0
    {
        let implied = (ni / eps).abs();
        let ratio = implied / shares;
        if (850_000.0..=1_150_000.0).contains(&ratio) {
            return shares * 1_000_000.0;
        }
        if (850.0..=1_150.0).contains(&ratio) {
            return shares * 1_000.0;
        }
    }
    shares
}

fn derive_fiscal_quarter_from_fy(period_end: &str, fy_anchors: &[NaiveDate]) -> Option<String> {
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
        Some("Q1".to_string())
    } else if (155..=205).contains(&days_into_fy) {
        Some("Q2".to_string())
    } else if (240..=295).contains(&days_into_fy) {
        Some("Q3".to_string())
    } else if (330..=400).contains(&days_into_fy) {
        Some("Q4".to_string())
    } else {
        None
    }
}

fn merge_component_sum(
    mut combined: HashMap<(String, bool), (String, ResolvedFlow)>,
    part_a: HashMap<(String, bool), (String, ResolvedFlow)>,
    part_b: HashMap<(String, bool), (String, ResolvedFlow)>,
) -> HashMap<(String, bool), (String, ResolvedFlow)> {
    for (key, (fp_a, rf_a)) in part_a {
        if combined.contains_key(&key) {
            continue;
        }
        if let Some((_, rf_b)) = part_b.get(&key) {
            let dominant = if filing_rank(&rf_a.filed, &rf_a.form, &rf_a.accn)
                >= filing_rank(&rf_b.filed, &rf_b.form, &rf_b.accn)
            {
                &rf_a
            } else {
                rf_b
            };
            combined.insert(
                key,
                (
                    fp_a,
                    ResolvedFlow {
                        form: dominant.form.clone(),
                        filed: dominant.filed.clone(),
                        accn: dominant.accn.clone(),
                        concept: format!("{},{}", rf_a.concept, rf_b.concept),
                        val: rf_a.val + rf_b.val,
                        multi_class_ambiguous: rf_a.multi_class_ambiguous
                            || rf_b.multi_class_ambiguous,
                    },
                ),
            );
        }
    }
    combined
}

fn detect_primary_currency(facts: &[ConceptMap; 3]) -> String {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for tax_obj in &facts[..2] {
        for concept in REVENUE_CONCEPTS.iter().chain(NET_INCOME_CONCEPTS.iter()) {
            let Some(units) = tax_obj.get(*concept) else {
                continue;
            };
            for (k, arr) in units {
                if k.len() == 3 && k.chars().all(|c| c.is_ascii_uppercase()) && !arr.is_empty() {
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
        .map_or_else(|| "USD".to_string(), |(k, _)| k)
}

fn is_amendment_form(form: &str) -> bool {
    form.trim().ends_with("/A")
}

fn filing_rank<'a>(filed: &'a str, form: &str, accn: &'a str) -> (&'a str, bool, &'a str) {
    (filed, is_amendment_form(form), accn)
}

fn fp_specificity(fp: &str, form: &str) -> u8 {
    match fp {
        "Q1" | "Q2" | "Q3" | "Q4" => {
            if form.starts_with("10-Q") || form.is_empty() {
                3
            } else {
                2
            }
        }
        "Q" => 1,
        _ => 0,
    }
}

fn cross_concept_beats(cand: (usize, &str, &str, &str), cur: (usize, &str, &str, &str)) -> bool {
    let (cand_priority, cand_filed, cand_form, cand_accn) = cand;
    let (cur_priority, cur_filed, cur_form, cur_accn) = cur;
    let cand_amend = is_amendment_form(cand_form);
    let cur_amend = is_amendment_form(cur_form);
    if cand_amend && !cur_amend && cand_filed >= cur_filed {
        return true;
    }
    if cur_amend && !cand_amend && cur_filed >= cand_filed {
        return false;
    }
    // Prefer a strictly newer filing (taxonomy migration / comparative restatement)
    // before concept priority; break same-date ties by primary concept priority.
    if cand_filed != cur_filed {
        return cand_filed > cur_filed;
    }
    cand_priority < cur_priority
        || (cand_priority == cur_priority
            && filing_rank(cand_filed, cand_form, cand_accn)
                > filing_rank(cur_filed, cur_form, cur_accn))
}

fn collect_flow_points(
    facts: &[ConceptMap; 3],
    concepts: &[&str],
    unit_keys: &[&str],
    cutoff_filed: Option<&str>,
    earliest_filed: &mut HashMap<(String, bool), String>,
) -> Vec<FlowPoint> {
    collect_flow_points_inner(
        facts,
        concepts,
        unit_keys,
        false,
        cutoff_filed,
        earliest_filed,
    )
}

fn collect_flow_points_inner(
    facts: &[ConceptMap; 3],
    concepts: &[&str],
    unit_keys: &[&str],
    flag_multi_class: bool,
    cutoff_filed: Option<&str>,
    earliest_filed: &mut HashMap<(String, bool), String>,
) -> Vec<FlowPoint> {
    struct FlowAggregate {
        pt: FlowPoint,
        min_val: f64,
        max_val: f64,
    }

    // Pass 1: Deduplicate within each (concept, start, end, span) by (filed, is_amendment, accn)
    // so restatements and same-day /A amendments win within their own concept.
    let mut per_concept: HashMap<(usize, NaiveDate, NaiveDate, FlowSpan), FlowAggregate> =
        HashMap::new();

    for (taxonomy, tax_obj) in ["us-gaap", "ifrs-full"].into_iter().zip(facts[..2].iter()) {
        for (priority, concept) in concepts.iter().enumerate() {
            let Some(entries) = extract_unit_entries(tax_obj.get(*concept), unit_keys) else {
                continue;
            };
            for e in entries {
                let Some(pt) = classify_flow_entry(e, priority, format!("{taxonomy}:{concept}"))
                else {
                    continue;
                };
                if exceeds_cutoff(&pt.filed, cutoff_filed) {
                    continue;
                }
                if pt.filed.len() == 10
                    && pt.filed.as_str() >= pt.end_str.as_str()
                    && NaiveDate::parse_from_str(&pt.filed, "%Y-%m-%d").is_ok()
                {
                    let e_key = (pt.end_str.clone(), pt.span == FlowSpan::Fy12m);
                    match earliest_filed.get_mut(&e_key) {
                        Some(cur) if pt.filed < *cur => *cur = pt.filed.clone(),
                        None => {
                            earliest_filed.insert(e_key, pt.filed.clone());
                        }
                        _ => {}
                    }
                }
                let key = (priority, pt.start, pt.end, pt.span);
                match per_concept.get_mut(&key) {
                    Some(agg) => {
                        let cand_rank = filing_rank(&pt.filed, &pt.form, &pt.accn);
                        let cur_rank = filing_rank(&agg.pt.filed, &agg.pt.form, &agg.pt.accn);
                        if cand_rank > cur_rank {
                            let val = pt.val;
                            agg.pt = pt;
                            agg.min_val = val;
                            agg.max_val = val;
                        } else if cand_rank == cur_rank
                            && flag_multi_class
                            && pt.val > 0.0
                            && agg.min_val > 0.0
                        {
                            agg.min_val = agg.min_val.min(pt.val);
                            agg.max_val = agg.max_val.max(pt.val);
                            if (agg.max_val / agg.min_val) > MULTI_CLASS_SHARE_SPREAD_RATIO {
                                agg.pt.multi_class_ambiguous = true;
                            }
                        }
                    }
                    None => {
                        let val = pt.val;
                        per_concept.insert(
                            key,
                            FlowAggregate {
                                pt,
                                min_val: val,
                                max_val: val,
                            },
                        );
                    }
                }
            }
        }
    }

    // Pass 2: Across concepts for the same (start, end, span), prefer lower `priority`
    // (broadest consolidated primary tag beats narrower footnote tag even if mentioned later).
    let mut best: HashMap<(NaiveDate, NaiveDate, FlowSpan), FlowPoint> = HashMap::new();
    for agg in per_concept.into_values() {
        let pt = agg.pt;
        let key = (pt.start, pt.end, pt.span);
        match best.get(&key) {
            Some(cur) => {
                let better = cross_concept_beats(
                    (pt.priority, &pt.filed, &pt.form, &pt.accn),
                    (cur.priority, &cur.filed, &cur.form, &cur.accn),
                );
                if better {
                    best.insert(key, pt);
                }
            }
            None => {
                best.insert(key, pt);
            }
        }
    }

    let mut pts: Vec<FlowPoint> = best.into_values().collect();
    pts.sort_by(|a, b| {
        b.filed
            .cmp(&a.filed)
            .then_with(|| is_amendment_form(&b.form).cmp(&is_amendment_form(&a.form)))
            .then_with(|| b.end.cmp(&a.end))
            .then_with(|| a.priority.cmp(&b.priority))
            .then_with(|| a.start.cmp(&b.start))
    });
    pts
}

fn collect_instant_points(
    facts: &[ConceptMap; 3],
    concepts: &[&str],
    unit_keys: &[&str],
    cutoff_filed: Option<&str>,
) -> HashMap<String, InstantPoint> {
    // Pass 1: Latest (filed, is_amendment, accn) within each (concept, end_str).
    let mut per_concept: HashMap<(usize, String), InstantPoint> = HashMap::new();
    for (taxonomy, tax_obj) in ["us-gaap", "ifrs-full"].into_iter().zip(facts[..2].iter()) {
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
                if !matches!(
                    form,
                    "10-Q" | "10-K" | "10-Q/A" | "10-K/A" | "20-F" | "20-F/A"
                ) {
                    continue;
                }
                let Some(end_str) = e.end.as_deref().map(str::trim).filter(|s| s.len() == 10)
                else {
                    continue;
                };
                let filed = e.filed.clone().unwrap_or_default();
                if exceeds_cutoff(&filed, cutoff_filed) {
                    continue;
                }
                let pt = InstantPoint {
                    filed,
                    accn: e.accn.clone().unwrap_or_default(),
                    form: form.to_string(),
                    concept: format!("{taxonomy}:{concept}"),
                    priority,
                    val,
                    multi_class_ambiguous: false,
                };
                let key = (priority, end_str.to_string());
                match per_concept.get(&key) {
                    Some(cur) => {
                        let better = filing_rank(&pt.filed, &pt.form, &pt.accn)
                            > filing_rank(&cur.filed, &cur.form, &cur.accn);
                        if better {
                            per_concept.insert(key, pt);
                        }
                    }
                    None => {
                        per_concept.insert(key, pt);
                    }
                }
            }
        }
    }

    // Pass 2: Choose lowest-priority (primary consolidated) concept per end_str.
    let mut best: HashMap<String, InstantPoint> = HashMap::new();
    for ((_, end_str), pt) in per_concept {
        match best.get(&end_str) {
            Some(cur) => {
                let better = cross_concept_beats(
                    (pt.priority, &pt.filed, &pt.form, &pt.accn),
                    (cur.priority, &cur.filed, &cur.form, &cur.accn),
                );
                if better {
                    best.insert(end_str, pt);
                }
            }
            None => {
                best.insert(end_str, pt);
            }
        }
    }
    best
}

fn collect_basic_shares_instants(
    facts: &[ConceptMap; 3],
    concepts: &[&str],
    cutoff_filed: Option<&str>,
) -> (HashMap<String, InstantPoint>, HashMap<String, InstantPoint>) {
    let mut per_concept: HashMap<(usize, String), (InstantPoint, f64, f64)> = HashMap::new();
    let mut by_accn: HashMap<String, (InstantPoint, String, f64, f64)> = HashMap::new();
    for (taxonomy, tax_obj) in ["dei", "us-gaap", "ifrs-full"]
        .into_iter()
        .zip([&facts[2], &facts[0], &facts[1]])
    {
        for (priority, concept) in concepts.iter().enumerate() {
            let Some(entries) = extract_unit_entries(tax_obj.get(*concept), &["shares"]) else {
                continue;
            };
            for e in entries {
                if e.start.is_some() {
                    continue;
                }
                let Some(val) = e.val.filter(|v| v.is_finite() && *v > 0.0) else {
                    continue;
                };
                let Some(form) = e.form.as_deref().map(str::trim) else {
                    continue;
                };
                if !matches!(
                    form,
                    "10-Q" | "10-K" | "10-Q/A" | "10-K/A" | "20-F" | "20-F/A"
                ) {
                    continue;
                }
                let Some(end_str) = e.end.as_deref().map(str::trim).filter(|s| s.len() == 10)
                else {
                    continue;
                };
                let pt = InstantPoint {
                    filed: e.filed.clone().unwrap_or_default(),
                    accn: e.accn.clone().unwrap_or_default(),
                    form: form.to_string(),
                    concept: format!("{taxonomy}:{concept}"),
                    priority,
                    val,
                    multi_class_ambiguous: false,
                };
                if exceeds_cutoff(&pt.filed, cutoff_filed) {
                    continue;
                }
                if taxonomy == "dei" && !pt.accn.is_empty() {
                    match by_accn.get_mut(&pt.accn) {
                        Some((cur, cur_end, min_val, max_val)) => {
                            let cand_rank = filing_rank(&pt.filed, &pt.form, &pt.accn);
                            let cur_rank = filing_rank(&cur.filed, &cur.form, &cur.accn);
                            if cand_rank > cur_rank
                                || (cand_rank == cur_rank && end_str > cur_end.as_str())
                            {
                                *cur = pt.clone();
                                *cur_end = end_str.to_string();
                                *min_val = val;
                                *max_val = val;
                            } else if cand_rank == cur_rank && end_str == cur_end.as_str() {
                                *min_val = min_val.min(val);
                                *max_val = max_val.max(val);
                                if (*max_val / *min_val) > MULTI_CLASS_SHARE_SPREAD_RATIO {
                                    cur.multi_class_ambiguous = true;
                                }
                            }
                        }
                        None => {
                            by_accn.insert(
                                pt.accn.clone(),
                                (pt.clone(), end_str.to_string(), val, val),
                            );
                        }
                    }
                }
                let key = (priority, end_str.to_string());
                match per_concept.get_mut(&key) {
                    Some((cur, min_val, max_val)) => {
                        let cand_rank = filing_rank(&pt.filed, &pt.form, &pt.accn);
                        let cur_rank = filing_rank(&cur.filed, &cur.form, &cur.accn);
                        if cand_rank > cur_rank {
                            *cur = pt;
                            *min_val = val;
                            *max_val = val;
                        } else if cand_rank == cur_rank {
                            *min_val = min_val.min(val);
                            *max_val = max_val.max(val);
                            if (*max_val / *min_val) > MULTI_CLASS_SHARE_SPREAD_RATIO {
                                cur.multi_class_ambiguous = true;
                            }
                        }
                    }
                    None => {
                        per_concept.insert(key, (pt, val, val));
                    }
                }
            }
        }
    }
    let mut best_by_end: HashMap<String, InstantPoint> = HashMap::new();
    for ((_, end_str), (pt, _, _)) in per_concept {
        let replace = best_by_end.get(&end_str).is_none_or(|cur| {
            cross_concept_beats(
                (pt.priority, &pt.filed, &pt.form, &pt.accn),
                (cur.priority, &cur.filed, &cur.form, &cur.accn),
            )
        });
        if replace {
            best_by_end.insert(end_str, pt);
        }
    }
    let best_by_accn = by_accn
        .into_iter()
        .map(|(accn, (pt, _, _, _))| (accn, pt))
        .collect();
    (best_by_end, best_by_accn)
}

/// Resolves standalone `Q1`–`Q4` and `FY` buckets from collected flow points,
/// optionally deriving missing standalone `Q2`/`Q3` (from YTD diffs) and `Q4` (from `FY - 9M YTD`).
/// Keyed by `(period_end, is_annual)` so one quarter can never split across mismatched `fp` labels.
fn resolve_flow_series(
    points: &[FlowPoint],
    derive_from_ytd: bool,
    take_abs: bool,
) -> HashMap<(String, bool), (String, ResolvedFlow)> {
    let mut out: HashMap<(String, bool), (String, ResolvedFlow)> = HashMap::new();
    let mut q3m_list: Vec<&FlowPoint> = Vec::new();
    let mut ytd6_list: Vec<&FlowPoint> = Vec::new();
    let mut ytd9_list: Vec<&FlowPoint> = Vec::new();
    let mut fy_list: Vec<&FlowPoint> = Vec::new();

    for p in points {
        match p.span {
            FlowSpan::Q3m => {
                q3m_list.push(p);
                let key = (p.end_str.clone(), false);
                let val = if take_abs { p.val.abs() } else { p.val };
                let replace = out.get(&key).is_none_or(|(_, rf)| {
                    filing_rank(&p.filed, &p.form, &p.accn)
                        > filing_rank(&rf.filed, &rf.form, &rf.accn)
                });
                if replace {
                    // Preserve a more specific 10-Q/frame quarter label if the replacing 10-K/A
                    // comparative fact lacked a frame label.
                    let chosen_fp = match out.get(&key) {
                        Some((old_fp, old_rf))
                            if fp_specificity(old_fp, &old_rf.form)
                                > fp_specificity(&p.fiscal_period, &p.form) =>
                        {
                            old_fp.clone()
                        }
                        _ => p.fiscal_period.clone(),
                    };
                    out.insert(
                        key,
                        (
                            chosen_fp,
                            ResolvedFlow {
                                form: p.form.clone(),
                                filed: p.filed.clone(),
                                accn: p.accn.clone(),
                                concept: p.concept.clone(),
                                val,
                                multi_class_ambiguous: p.multi_class_ambiguous,
                            },
                        ),
                    );
                }
            }
            FlowSpan::Ytd6m => ytd6_list.push(p),
            FlowSpan::Ytd9m => ytd9_list.push(p),
            FlowSpan::Fy12m => {
                fy_list.push(p);
                let key = (p.end_str.clone(), true);
                let val = if take_abs { p.val.abs() } else { p.val };
                let replace = out.get(&key).is_none_or(|(_, rf)| {
                    filing_rank(&p.filed, &p.form, &p.accn)
                        > filing_rank(&rf.filed, &rf.form, &rf.accn)
                });
                if replace {
                    out.insert(
                        key,
                        (
                            "FY".to_string(),
                            ResolvedFlow {
                                form: p.form.clone(),
                                filed: p.filed.clone(),
                                accn: p.accn.clone(),
                                concept: p.concept.clone(),
                                val,
                                multi_class_ambiguous: p.multi_class_ambiguous,
                            },
                        ),
                    );
                }
            }
        }
    }

    if !derive_from_ytd {
        return out;
    }

    fn find_matching<'a>(
        candidates: &[&'a FlowPoint],
        target: &FlowPoint,
    ) -> Option<&'a FlowPoint> {
        let same_fy_start = |a: NaiveDate, b: NaiveDate| (a - b).num_days().abs() <= 5;
        candidates
            .iter()
            .copied()
            .find(|c| {
                c.concept == target.concept
                    && same_fy_start(c.start, target.start)
                    && (60..=125).contains(&(target.end - c.end).num_days())
            })
            .or_else(|| {
                candidates.iter().copied().find(|c| {
                    same_fy_start(c.start, target.start)
                        && (60..=125).contains(&(target.end - c.end).num_days())
                })
            })
    }

    // Derive standalone Q2 = YTD_6M - Q1(3M) when missing
    for y6 in &ytd6_list {
        let key = (y6.end_str.clone(), false);
        if out.contains_key(&key) {
            continue;
        }
        if let Some(q1) = find_matching(&q3m_list, y6) {
            out.insert(key, ("Q2".to_string(), derived_diff(y6, q1, take_abs)));
        }
    }

    // Derive standalone Q3 = YTD_9M - YTD_6M when missing
    for y9 in &ytd9_list {
        let key = (y9.end_str.clone(), false);
        if out.contains_key(&key) {
            continue;
        }
        if let Some(y6) = find_matching(&ytd6_list, y9) {
            out.insert(key, ("Q3".to_string(), derived_diff(y9, y6, take_abs)));
        }
    }

    // Derive standalone Q4 = FY_12M - YTD_9M when missing, or FY_12M - (Q1 + Q2 + Q3)
    // when standalone Q1/Q2/Q3 exist in the same fiscal year without YTD_9M.
    for fy in &fy_list {
        let key = (fy.end_str.clone(), false);
        if out.contains_key(&key) {
            continue;
        }
        if let Some(y9) = find_matching(&ytd9_list, fy) {
            out.insert(key, ("Q4".to_string(), derived_diff(fy, y9, take_abs)));
            continue;
        }
        let mut quarters: Vec<(NaiveDate, f64, String, String, String, String)> = out
            .iter()
            .filter_map(|((end_str, is_annual), (_, rf))| {
                if *is_annual {
                    return None;
                }
                let dt = NaiveDate::parse_from_str(end_str, "%Y-%m-%d").ok()?;
                let into_fy = (dt - fy.start).num_days();
                let rem = (fy.end - dt).num_days();
                ((55..=310).contains(&into_fy) && rem >= 60).then(|| {
                    (
                        dt,
                        rf.val,
                        rf.filed.clone(),
                        rf.form.clone(),
                        rf.accn.clone(),
                        rf.concept.clone(),
                    )
                })
            })
            .collect();
        quarters.sort_by_key(|(dt, _, _, _, _, _)| *dt);
        if quarters.len() == 3
            && (60..=125).contains(&(quarters[1].0 - quarters[0].0).num_days())
            && (60..=125).contains(&(quarters[2].0 - quarters[1].0).num_days())
            && (155..=205).contains(&(quarters[2].0 - quarters[0].0).num_days())
        {
            let fy_val = if take_abs { fy.val.abs() } else { fy.val };
            let q_sum: f64 = quarters.iter().map(|q| q.1).sum();
            let raw_diff = fy_val - q_sum;
            let mut dom_filed = fy.filed.clone();
            let mut dom_accn = fy.accn.clone();
            for q in &quarters {
                if filing_rank(&q.2, &q.3, &q.4) > filing_rank(&dom_filed, &fy.form, &dom_accn) {
                    dom_filed = q.2.clone();
                    dom_accn = q.4.clone();
                }
            }
            out.insert(
                key,
                (
                    "Q4".to_string(),
                    ResolvedFlow {
                        form: fy.form.clone(),
                        filed: dom_filed,
                        accn: dom_accn,
                        concept: format!("{} - sum(Q1..Q3)", fy.concept),
                        val: clean_diff(raw_diff),
                        multi_class_ambiguous: fy.multi_class_ambiguous,
                    },
                ),
            );
        }
    }

    out
}

/// Derived YTD-diff value: provenance carries both component tags and the later-filed
/// filing so derived numbers remain auditable.
fn derived_diff(minuend: &FlowPoint, subtrahend: &FlowPoint, take_abs: bool) -> ResolvedFlow {
    let dominant = if filing_rank(&minuend.filed, &minuend.form, &minuend.accn)
        >= filing_rank(&subtrahend.filed, &subtrahend.form, &subtrahend.accn)
    {
        minuend
    } else {
        subtrahend
    };
    let raw_diff = if take_abs && minuend.val <= 0.0 && subtrahend.val <= 0.0 {
        (-minuend.val) - (-subtrahend.val)
    } else if take_abs
        && minuend.concept != subtrahend.concept
        && (minuend.val < 0.0 || subtrahend.val < 0.0)
    {
        minuend.val.abs() - subtrahend.val.abs()
    } else {
        minuend.val - subtrahend.val
    };
    ResolvedFlow {
        form: minuend.form.clone(),
        filed: dominant.filed.clone(),
        accn: dominant.accn.clone(),
        concept: format!("{} - {}", minuend.concept, subtrahend.concept),
        val: clean_diff(raw_diff),
        multi_class_ambiguous: minuend.multi_class_ambiguous || subtrahend.multi_class_ambiguous,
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

fn extract_unit_entries<'a>(
    concept_units: Option<&'a UnitMap>,
    unit_keys: &[&str],
) -> Option<&'a [XbrlFactEntry]> {
    let units = concept_units?;
    unit_keys
        .iter()
        .find_map(|key| units.get(*key).map(Vec::as_slice))
}

fn classify_flow_entry(e: &XbrlFactEntry, priority: usize, concept: String) -> Option<FlowPoint> {
    let val = e.val.filter(|v| v.is_finite())?;
    let form = e.form.as_deref()?.trim();
    if !matches!(
        form,
        "10-Q" | "10-K" | "10-Q/A" | "10-K/A" | "20-F" | "20-F/A"
    ) {
        return None;
    }
    let start_str = e.start.as_deref()?.trim();
    let end_str = e.end.as_deref()?.trim();
    let start = NaiveDate::parse_from_str(start_str, "%Y-%m-%d").ok()?;
    let end = NaiveDate::parse_from_str(end_str, "%Y-%m-%d").ok()?;
    let days = (end - start).num_days();

    let raw_fp = e.fp.as_deref().unwrap_or("").trim().to_uppercase();

    let (span, fiscal_period) = if (60..=125).contains(&days) {
        // Never use SEC `frame` (`CYyyyyQq`), which is always a calendar quarter and mislabels
        // non-calendar fiscal-year issuers (e.g. SMCI Q1 FY27 ending Sep 30 -> CY2026Q3).
        // Final fiscal quarter labels are derived from FY anchors in `parse_xbrl_company_facts_json`.
        let fp = if form.starts_with("10-Q") && matches!(raw_fp.as_str(), "Q1" | "Q2" | "Q3" | "Q4")
        {
            raw_fp
        } else {
            "Q".to_string()
        };
        (FlowSpan::Q3m, fp)
    } else if (155..=205).contains(&days) {
        (FlowSpan::Ytd6m, "YTD6".to_string())
    } else if (240..=295).contains(&days) {
        (FlowSpan::Ytd9m, "YTD9".to_string())
    } else if (330..=400).contains(&days) && (form.starts_with("10-K") || form.starts_with("20-F"))
    {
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
        multi_class_ambiguous: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_concepts_is_sorted_and_complete() {
        assert!(KNOWN_CONCEPTS.windows(2).all(|w| w[0] < w[1]));
        let all_slices: [&[&str]; 60] = [
            REVENUE_CONCEPTS,
            BANK_NII_CONCEPTS,
            BANK_NONINTEREST_INCOME_CONCEPTS,
            OPINC_CONCEPTS,
            NET_INCOME_CONCEPTS,
            EPS_CONCEPTS,
            BASIC_SHARES_INSTANT_CONCEPTS,
            TAX_EXPENSE_CONCEPTS,
            PRETAX_INCOME_CONCEPTS,
            DILUTED_SHARES_CONCEPTS,
            DA_COMBINED_CONCEPTS,
            DA_DEP_COMPONENT_CONCEPTS,
            DA_AMORT_COMPONENT_CONCEPTS,
            OCF_CONCEPTS,
            CAPEX_CONCEPTS,
            CAP_SOFTWARE_CONCEPTS,
            BUYBACK_CONCEPTS,
            REPURCHASED_SHARES_CONCEPTS,
            CASH_COMBINED_CONCEPTS,
            CASH_ONLY_CONCEPTS,
            ST_INV_CONCEPTS,
            LT_DEBT_NONCURRENT_CONCEPTS,
            LT_DEBT_INCLUSIVE_CONCEPTS,
            LT_DEBT_FOOTNOTE_CONCEPTS,
            ST_DEBT_COMBINED_CONCEPTS,
            ST_DEBT_CURR_LT_CONCEPTS,
            ST_DEBT_BORROWINGS_CONCEPTS,
            COMMERCIAL_PAPER_CONCEPTS,
            DEBT_MATURITY_1Y_CONCEPTS,
            TOTAL_DEBT_FALLBACK_CONCEPTS,
            EQUITY_CONCEPTS,
            TOTAL_ASSETS_CONCEPTS,
            CURRENT_ASSETS_CONCEPTS,
            CURRENT_LIABILITIES_CONCEPTS,
            AR_CONCEPTS,
            INVENTORY_CONCEPTS,
            PPE_CONCEPTS,
            GOODWILL_CONCEPTS,
            INTANGIBLES_CONCEPTS,
            OPERATING_LEASE_LIAB_COMBINED_CONCEPTS,
            OPERATING_LEASE_LIAB_NONCURRENT_CONCEPTS,
            OPERATING_LEASE_LIAB_CURRENT_CONCEPTS,
            SBC_CONCEPTS,
            INTEREST_EXPENSE_CONCEPTS,
            DIVIDENDS_PAID_CONCEPTS,
            ACQUISITIONS_CONCEPTS,
            DEBT_REPAYMENT_CONCEPTS,
            DEBT_ISSUANCE_CONCEPTS,
            CASH_CHANGE_CONCEPTS,
            COGS_CONCEPTS,
            SGA_CONCEPTS,
            SGA_SELLING_COMPONENT_CONCEPTS,
            SGA_GA_COMPONENT_CONCEPTS,
            TOTAL_LIABILITIES_CONCEPTS,
            PREFERRED_STOCK_CONCEPTS,
            MINORITY_PERMANENT_CONCEPTS,
            MINORITY_REDEEMABLE_CONCEPTS,
            RE_GAIN_LOSS_NET_CONCEPTS,
            RE_GAIN_COMPONENT_CONCEPTS,
            RE_LOSS_COMPONENT_CONCEPTS,
        ];
        for slice in all_slices {
            for concept in slice {
                assert!(
                    KNOWN_CONCEPTS.binary_search(concept).is_ok(),
                    "missing concept in KNOWN_CONCEPTS: {concept}"
                );
            }
        }
    }

    #[test]
    fn parses_convertible_debt_current_and_noncurrent_for_refinancing_cliff() {
        let json = r#"{
          "cik": 1640147,
          "entityName": "SNOWFLAKE INC.",
          "facts": {
            "us-gaap": {
              "OperatingIncomeLoss": {
                "units": {
                  "USD": [
                    { "start": "2025-02-01", "end": "2026-01-31", "val": 500000000.0, "accn": "0001640147-26-000008", "fy": 2026, "fp": "FY", "form": "10-K", "filed": "2026-03-20" }
                  ]
                }
              },
              "InterestExpense": {
                "units": {
                  "USD": [
                    { "start": "2025-02-01", "end": "2026-01-31", "val": 100000000.0, "accn": "0001640147-26-000008", "fy": 2026, "fp": "FY", "form": "10-K", "filed": "2026-03-20" }
                  ]
                }
              },
              "ConvertibleDebtCurrent": {
                "units": {
                  "USD": [
                    { "end": "2026-01-31", "val": 884756000.0, "accn": "0001640147-26-000008", "fy": 2026, "fp": "FY", "form": "10-K", "filed": "2026-03-20" }
                  ]
                }
              },
              "ConvertibleDebtNoncurrent": {
                "units": {
                  "USD": [
                    { "end": "2026-01-31", "val": 5386516000.0, "accn": "0001640147-26-000008", "fy": 2026, "fp": "FY", "form": "10-K", "filed": "2026-03-20" }
                  ]
                }
              }
            }
          }
        }"#;
        let rows = parse_xbrl_company_facts_json(json, "SNOW").unwrap();
        let fy = rows.iter().find(|r| r.fiscal_period == "FY").unwrap();
        assert_eq!(fy.short_term_debt_usd, Some(884_756_000.0));
        assert_eq!(fy.total_debt_usd, Some(6_271_272_000.0));
        let cliff = crate::stats::compute_refinancing_cliff(crate::stats::ForensicsInput {
            rows: &rows,
            issuer: crate::stats::IssuerClass::GeneralCorporate,
            cik: Some("0001640147"),
            ..Default::default()
        });
        assert!(matches!(cliff, crate::stats::MetricValue::Computed { .. }));
    }

    #[test]
    fn later_amendment_on_synonym_tag_beats_unamended_primary_concept() {
        let json = r#"{
          "cik": 999999,
          "entityName": "RESTATE SYM",
          "facts": {
            "us-gaap": {
              "Revenues": {
                "units": {
                  "USD": [
                    { "start": "2025-01-01", "end": "2025-12-31", "val": 1000000000.0, "accn": "0000999999-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                  ]
                }
              },
              "RevenueFromContractWithCustomerExcludingAssessedTax": {
                "units": {
                  "USD": [
                    { "start": "2025-01-01", "end": "2025-12-31", "val": 920000000.0, "accn": "0000999999-26-000002", "fp": "FY", "form": "10-K/A", "filed": "2026-04-01" }
                  ]
                }
              },
              "StockholdersEquity": {
                "units": {
                  "USD": [
                    { "end": "2025-12-31", "val": 500000000.0, "accn": "0000999999-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                  ]
                }
              },
              "EquityAttributableToOwnersOfParent": {
                "units": {
                  "USD": [
                    { "end": "2025-12-31", "val": 470000000.0, "accn": "0000999999-26-000002", "fp": "FY", "form": "10-K/A", "filed": "2026-04-01" }
                  ]
                }
              }
            }
          }
        }"#;
        let rows = parse_xbrl_company_facts_json(json, "RSYM").unwrap();
        let fy = rows.iter().find(|r| r.fiscal_period == "FY").unwrap();
        assert_eq!(fy.revenue_usd, Some(920_000_000.0));
        assert_eq!(fy.equity_usd, Some(470_000_000.0));
        assert_eq!(fy.form, "10-K/A");
    }

    #[test]
    fn multi_class_share_counts_in_same_filing_are_quarantined() {
        let dual_class_json = r#"{
          "cik": 1067983,
          "entityName": "DUAL CLASS CORP",
          "facts": {
            "dei": {
              "EntityCommonStockSharesOutstanding": {
                "units": {
                  "shares": [
                    { "end": "2026-09-30", "val": 540000.0, "accn": "0001067983-26-000010", "fp": "Q3", "form": "10-Q", "filed": "2026-11-02" },
                    { "end": "2026-09-30", "val": 1330000000.0, "accn": "0001067983-26-000010", "fp": "Q3", "form": "10-Q", "filed": "2026-11-02" }
                  ]
                }
              }
            },
            "us-gaap": {
              "Revenues": {
                "units": {
                  "USD": [
                    { "start": "2026-07-01", "end": "2026-09-30", "val": 90000000000.0, "accn": "0001067983-26-000010", "fp": "Q3", "form": "10-Q", "filed": "2026-11-02" }
                  ]
                }
              },
              "WeightedAverageNumberOfDilutedSharesOutstanding": {
                "units": {
                  "shares": [
                    { "start": "2026-07-01", "end": "2026-09-30", "val": 1429998.0, "accn": "0001067983-26-000010", "fp": "Q3", "form": "10-Q", "filed": "2026-11-02" },
                    { "start": "2026-07-01", "end": "2026-09-30", "val": 2144997000.0, "accn": "0001067983-26-000010", "fp": "Q3", "form": "10-Q", "filed": "2026-11-02" }
                  ]
                }
              }
            }
          }
        }"#;
        let rows = parse_xbrl_company_facts_json(dual_class_json, "DUAL-B").unwrap();
        let q3 = rows.iter().find(|r| r.period_end == "2026-09-30").unwrap();
        assert_eq!(q3.basic_shares, None);
        assert_eq!(q3.diluted_shares, None);
        let prov = q3.fact_provenance_json.as_deref().unwrap();
        assert!(prov.contains("basic_shares_multi_class"), "{prov}");
        assert!(prov.contains("diluted_shares_multi_class"), "{prov}");

        let single_class_json = r#"{
          "cik": 100001,
          "entityName": "SINGLE CLASS CORP",
          "facts": {
            "dei": {
              "EntityCommonStockSharesOutstanding": {
                "units": {
                  "shares": [
                    { "end": "2026-09-30", "val": 1000000000.0, "accn": "0000100001-26-000010", "fp": "Q3", "form": "10-Q", "filed": "2026-11-02" }
                  ]
                }
              }
            },
            "us-gaap": {
              "Revenues": {
                "units": {
                  "USD": [
                    { "start": "2026-07-01", "end": "2026-09-30", "val": 10000000000.0, "accn": "0000100001-26-000010", "fp": "Q3", "form": "10-Q", "filed": "2026-11-02" }
                  ]
                }
              }
            }
          }
        }"#;
        let single_rows = parse_xbrl_company_facts_json(single_class_json, "SNGL").unwrap();
        let single_q3 = single_rows
            .iter()
            .find(|r| r.period_end == "2026-09-30")
            .unwrap();
        assert_eq!(single_q3.basic_shares, Some(1_000_000_000.0));
    }

    #[test]
    fn cover_page_multi_class_ambiguity_is_not_shadowed_by_single_class_balance_sheet_fact() {
        let json = r#"{
          "cik": 1067983,
          "entityName": "COVER SHADOW CORP",
          "facts": {
            "dei": {
              "EntityCommonStockSharesOutstanding": {
                "units": {
                  "shares": [
                    { "end": "2026-10-24", "val": 1430000.0, "accn": "0001-26-000100", "fp": "Q3", "form": "10-Q", "filed": "2026-11-02" },
                    { "end": "2026-10-24", "val": 1300000000.0, "accn": "0001-26-000100", "fp": "Q3", "form": "10-Q", "filed": "2026-11-02" }
                  ]
                }
              }
            },
            "us-gaap": {
              "CommonStockSharesOutstanding": {
                "units": {
                  "shares": [
                    { "end": "2026-09-30", "val": 1430000.0, "accn": "0001-26-000100", "fp": "Q3", "form": "10-Q", "filed": "2026-11-02" }
                  ]
                }
              },
              "Revenues": {
                "units": {
                  "USD": [
                    { "start": "2026-07-01", "end": "2026-09-30", "val": 90000000000.0, "accn": "0001-26-000100", "fp": "Q3", "form": "10-Q", "filed": "2026-11-02" }
                  ]
                }
              }
            }
          }
        }"#;
        let rows = parse_xbrl_company_facts_json(json, "DUAL-B").unwrap();
        let q3 = rows.iter().find(|r| r.period_end == "2026-09-30").unwrap();
        assert_eq!(q3.basic_shares, None);
        let prov = q3.fact_provenance_json.as_deref().unwrap();
        assert!(prov.contains("basic_shares_multi_class"), "{prov}");
    }

    #[test]
    fn bank_gaap_revenue_extraction_and_gross_interest_guard() {
        // 1. RevenuesNetOfInterestExpense wins over ASC 606 fee-only RevenueFromContractWithCustomerExcludingAssessedTax.
        let bank_net_rev_json = r#"{
          "facts": {
            "us-gaap": {
              "RevenuesNetOfInterestExpense": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 160000000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "RevenueFromContractWithCustomerExcludingAssessedTax": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 42000000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              }
            }
          }
        }"#;
        let rows = parse_xbrl_company_facts_json(bank_net_rev_json, "JPM").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].revenue_usd, Some(160_000_000_000.0));

        // 2. When no top-level revenue tag exists, synthesize NII + NoninterestIncome.
        let bank_synth_json = r#"{
          "facts": {
            "us-gaap": {
              "InterestIncomeExpenseNet": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 90000000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" },
                  { "start": "2024-01-01", "end": "2024-12-31", "val": 85000000000.0, "accn": "0001-25-000001", "fp": "FY", "form": "10-K", "filed": "2025-02-15" }
                ]}
              },
              "NoninterestIncome": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 70000000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              }
            }
          }
        }"#;
        let synth = parse_xbrl_company_facts_json(bank_synth_json, "BAC").unwrap();
        let fy25 = synth.iter().find(|r| r.period_end == "2025-12-31").unwrap();
        let fy24 = synth.iter().find(|r| r.period_end == "2024-12-31").unwrap();
        assert_eq!(fy25.revenue_usd, Some(160_000_000_000.0));
        assert_eq!(fy24.revenue_usd, Some(85_000_000_000.0));

        // 3. Gross InterestAndDividendIncomeOperating alone must NEVER be treated as revenue.
        let gross_only_json = r#"{
          "facts": {
            "us-gaap": {
              "InterestAndDividendIncomeOperating": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 120000000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "NetIncomeLoss": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 25000000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              }
            }
          }
        }"#;
        let gross = parse_xbrl_company_facts_json(gross_only_json, "GROSS").unwrap();
        assert_eq!(gross[0].revenue_usd, None);

        // 4. Bank with NII + NoninterestIncome + ASC 606 fee-only revenue (and no top-level
        //    Revenues/RevenuesNetOfInterestExpense) must synthesize NII + NoninterestIncome.
        let bank_asc606_override_json = r#"{
          "facts": {
            "us-gaap": {
              "RevenueFromContractWithCustomerExcludingAssessedTax": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 35000000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "InterestIncomeExpenseNet": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 90000000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "NoninterestIncome": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 70000000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              }
            }
          }
        }"#;
        let bank_override = parse_xbrl_company_facts_json(bank_asc606_override_json, "C").unwrap();
        assert_eq!(bank_override[0].revenue_usd, Some(160_000_000_000.0));

        // 5. Non-bank with ASC 606 revenue + InterestIncomeExpenseNet WITHOUT NoninterestIncome
        //    preserves ASC 606 revenue.
        let nonbank_asc606_json = r#"{
          "facts": {
            "us-gaap": {
              "RevenueFromContractWithCustomerExcludingAssessedTax": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 50000000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "InterestIncomeExpenseNet": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 1000000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              }
            }
          }
        }"#;
        let nonbank = parse_xbrl_company_facts_json(nonbank_asc606_json, "NBK").unwrap();
        assert_eq!(nonbank[0].revenue_usd, Some(50_000_000_000.0));
    }

    #[test]
    fn reit_lease_revenue_da_and_gain_on_sale_adjusts_ffo() {
        let reit_json = r#"{
          "facts": {
            "us-gaap": {
              "OperatingLeaseLeaseIncome": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 5000000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "OperatingIncomeLoss": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 1800000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "NetIncomeLoss": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 1000000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "RealEstateDepreciationAndAmortization": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 1200000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "GainsLossesOnSalesOfInvestmentRealEstate": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 300000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "PaymentsOfDividendsCommonStock": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 1500000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "InterestExpense": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 400000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "LongTermDebtNoncurrent": {
                "units": { "USD": [
                  { "end": "2025-12-31", "val": 10000000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "LongTermDebtCurrent": {
                "units": { "USD": [
                  { "end": "2025-12-31", "val": 1000000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              }
            }
          }
        }"#;
        let rows = parse_xbrl_company_facts_json(reit_json, "O").unwrap();
        assert_eq!(rows[0].revenue_usd, Some(5_000_000_000.0));
        assert_eq!(rows[0].da_usd, Some(1_200_000_000.0));
        assert_eq!(rows[0].real_estate_gain_on_sale_usd, Some(300_000_000.0));

        // FFO = NI (1.0B) + D&A (1.2B) - GainOnSale (0.3B) = 1.9B.
        let cap = crate::stats::compute_capital(crate::stats::CapitalInput {
            rows: &rows,
            issuer: crate::stats::IssuerClass::Reit,
            cik: Some("0000726728"),
            ..Default::default()
        });
        let sy = cap.shareholder_yield.as_value().unwrap();
        assert_eq!(sy.reit_ffo_proxy_usd, Some(1_900_000_000.0));

        // REIT refinancing_cliff also uses gain-adjusted FFO (1.9B, not 2.2B) as cash-flow denominator.
        let cliff = crate::stats::compute_refinancing_cliff(crate::stats::ForensicsInput {
            rows: &rows,
            issuer: crate::stats::IssuerClass::Reit,
            cik: Some("0000726728"),
            benchmark_5y_treasury_pct: Some(5.0),
            ig_oas_pct: Some(2.0),
            ..Default::default()
        });
        let cliff_val = cliff.as_value().unwrap();
        let expected_pct_fcf =
            crate::stats::round2((cliff_val.incremental_interest_usd / 1_900_000_000.0) * 100.0);
        assert_eq!(
            cliff_val.incremental_interest_pct_fcf,
            Some(expected_pct_fcf)
        );

        // Total `Revenues` takes precedence over `OperatingLeaseLeaseIncome` when both are present.
        let reit_both_rev_json = r#"{
          "facts": {
            "us-gaap": {
              "Revenues": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 5500000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "OperatingLeaseLeaseIncome": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 5000000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              }
            }
          }
        }"#;
        let both_rows = parse_xbrl_company_facts_json(reit_both_rev_json, "O2").unwrap();
        assert_eq!(both_rows[0].revenue_usd, Some(5_500_000_000.0));

        // Sign-normalized GainOnSaleOfProperties - LossOnSaleOfProperties when net tag absent.
        let comp_json = r#"{
          "facts": {
            "us-gaap": {
              "GainOnSaleOfProperties": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 50000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "LossOnSaleOfProperties": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": -80000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              }
            }
          }
        }"#;
        let comp_rows = parse_xbrl_company_facts_json(comp_json, "REIT2").unwrap();
        assert_eq!(
            comp_rows[0].real_estate_gain_on_sale_usd,
            Some(-30_000_000.0)
        );
    }

    #[test]
    fn saas_capitalized_software_adds_only_to_ppe_only_capex() {
        // 1. PPE-only tag (`PaymentsToAcquirePropertyPlantAndEquipment`) -> adds `PaymentsToDevelopSoftware`.
        let ppe_only_json = r#"{
          "facts": {
            "us-gaap": {
              "PaymentsToAcquirePropertyPlantAndEquipment": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 100000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "PaymentsToDevelopSoftware": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 40000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              }
            }
          }
        }"#;
        let ppe_rows = parse_xbrl_company_facts_json(ppe_only_json, "SAAS").unwrap();
        assert_eq!(ppe_rows[0].capex_usd, Some(140_000_000.0));

        // 2. Inclusive tag (`PaymentsToAcquirePropertyPlantAndEquipmentAndIntangibleAssets`) -> NEVER double-counts.
        let inclusive_json = r#"{
          "facts": {
            "us-gaap": {
              "PaymentsToAcquirePropertyPlantAndEquipmentAndIntangibleAssets": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 140000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "CapitalizedComputerSoftwareAdditions": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 40000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              }
            }
          }
        }"#;
        let inc_rows = parse_xbrl_company_facts_json(inclusive_json, "SAAS2").unwrap();
        assert_eq!(inc_rows[0].capex_usd, Some(140_000_000.0));

        // 3. AdditionsToPropertyPlantAndEquipment + CapitalizedComputerSoftwareAdditions -> adds.
        let add_ppe_json = r#"{
          "facts": {
            "us-gaap": {
              "AdditionsToPropertyPlantAndEquipment": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 80000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "CapitalizedComputerSoftwareAdditions": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 25000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              }
            }
          }
        }"#;
        let add_rows = parse_xbrl_company_facts_json(add_ppe_json, "SAAS3").unwrap();
        assert_eq!(add_rows[0].capex_usd, Some(105_000_000.0));

        // 4. ProductiveAssets (`PaymentsToAcquireProductiveAssets`) -> NEVER double-counts.
        let prod_assets_json = r#"{
          "facts": {
            "us-gaap": {
              "PaymentsToAcquireProductiveAssets": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 120000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              },
              "PaymentsToDevelopSoftware": {
                "units": { "USD": [
                  { "start": "2025-01-01", "end": "2025-12-31", "val": 35000000.0, "accn": "0001-26-000001", "fp": "FY", "form": "10-K", "filed": "2026-02-15" }
                ]}
              }
            }
          }
        }"#;
        let prod_rows = parse_xbrl_company_facts_json(prod_assets_json, "SAAS4").unwrap();
        assert_eq!(prod_rows[0].capex_usd, Some(120_000_000.0));
    }

    #[test]
    fn bitemporal_parser_collapses_unchanged_comparatives_and_splits_material_restatement() {
        let json = r#"{
          "facts": {
            "us-gaap": {
              "NetIncomeLoss": {
                "units": { "USD": [
                  { "start": "2022-01-01", "end": "2022-12-31", "val": 100000000.0, "accn": "0001-23-000001", "fp": "FY", "form": "10-K", "filed": "2023-02-15" },
                  { "start": "2022-01-01", "end": "2022-12-31", "val": 100000000.0, "accn": "0001-24-000001", "fp": "FY", "form": "10-K", "filed": "2024-02-15" },
                  { "start": "2022-01-01", "end": "2022-12-31", "val": 50000000.0, "accn": "0001-25-000001", "fp": "FY", "form": "10-K/A", "filed": "2025-02-15" }
                ]}
              }
            }
          }
        }"#;
        let rows = parse_xbrl_company_facts_json(json, "BITEMP").unwrap();
        assert_eq!(
            rows.len(),
            2,
            "unchanged 2024 comparative must collapse onto 2023-02-15, while 2025-02-15 restatement emits v2: {rows:#?}"
        );
        assert_eq!(rows[0].effective_filed_date, "2025-02-15");
        assert_eq!(rows[0].net_income_usd, Some(50_000_000.0));
        assert_eq!(rows[1].effective_filed_date, "2023-02-15");
        assert_eq!(rows[1].net_income_usd, Some(100_000_000.0));
    }
}
