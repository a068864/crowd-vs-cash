use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

macro_rules! impl_sqlite_text_enum {
    ($ty:ty, $parse:expr) => {
        impl ToSql for $ty {
            fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                Ok(ToSqlOutput::from(self.as_str()))
            }
        }

        impl FromSql for $ty {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                let raw = value.as_str()?;
                ($parse)(raw).ok_or_else(|| {
                    FromSqlError::Other(
                        format!("unknown SQLite enum value '{raw}' for {}", stringify!($ty))
                            .into(),
                    )
                })
            }
        }
    };
}

impl_sqlite_text_enum!(crate::stats::IssuerClass, |s: &str| {
    Some(crate::stats::IssuerClass::from_label(s).unwrap_or_default())
});
impl_sqlite_text_enum!(Form4TxClass, Form4TxClass::from_db_str);
impl_sqlite_text_enum!(SecAcuteEventKind, SecAcuteEventKind::from_db_str);
impl_sqlite_text_enum!(LinkBasis, LinkBasis::from_db_str);
impl_sqlite_text_enum!(crate::service::SourceFailureKind, |s: &str| {
    Some(crate::service::SourceFailureKind::from_str_code(s))
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Economic intent classification of an SEC Form 4 non-derivative transaction."
)]
pub enum Form4TxClass {
    DiscretionaryOpenMarketBuy,
    PlannedOpenMarketBuy,
    DiscretionaryOpenMarketSell,
    #[serde(rename = "planned_10b5_1_sell")]
    Planned10b51Sell,
    TaxWithholding,
    #[default]
    DerivativeOrGrantMechanic,
}

impl Form4TxClass {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DiscretionaryOpenMarketBuy => "discretionary_open_market_buy",
            Self::PlannedOpenMarketBuy => "planned_open_market_buy",
            Self::DiscretionaryOpenMarketSell => "discretionary_open_market_sell",
            Self::Planned10b51Sell => "planned_10b5_1_sell",
            Self::TaxWithholding => "tax_withholding",
            Self::DerivativeOrGrantMechanic => "derivative_or_grant_mechanic",
        }
    }

    #[must_use]
    pub fn from_db_str(raw: &str) -> Option<Self> {
        match raw.trim() {
            "discretionary_open_market_buy" => Some(Self::DiscretionaryOpenMarketBuy),
            "planned_open_market_buy" => Some(Self::PlannedOpenMarketBuy),
            "discretionary_open_market_sell" => Some(Self::DiscretionaryOpenMarketSell),
            "planned_10b5_1_sell" => Some(Self::Planned10b51Sell),
            "tax_withholding" => Some(Self::TaxWithholding),
            "derivative_or_grant_mechanic" => Some(Self::DerivativeOrGrantMechanic),
            _ => None,
        }
    }

    #[must_use]
    pub fn classify(tx_code: &str, is_10b5_1: bool) -> Self {
        match tx_code.trim().to_ascii_uppercase().as_str() {
            "F" => Self::TaxWithholding,
            "P" if is_10b5_1 => Self::PlannedOpenMarketBuy,
            "P" => Self::DiscretionaryOpenMarketBuy,
            "S" if is_10b5_1 => Self::Planned10b51Sell,
            "S" => Self::DiscretionaryOpenMarketSell,
            _ => Self::DerivativeOrGrantMechanic,
        }
    }
}

#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[schemars(
    description = "Typed intra-quarter SEC acute event extracted from submissions metadata."
)]
pub enum SecAcuteEventKind {
    #[serde(rename = "item_1_01_material_agreement")]
    Item101MaterialAgreement,
    #[serde(rename = "item_1_02_termination_agreement")]
    Item102TerminationAgreement,
    #[serde(rename = "item_1_03_bankruptcy_receivership")]
    Item103BankruptcyReceivership,
    #[serde(rename = "item_1_05_cybersecurity_incident")]
    Item105CybersecurityIncident,
    #[serde(rename = "item_2_03_direct_financial_obligation")]
    Item203DirectFinancialObligation,
    #[serde(rename = "item_2_04_triggering_event_acceleration")]
    Item204TriggeringEventAcceleration,
    #[serde(rename = "item_2_06_material_impairments")]
    Item206MaterialImpairments,
    #[serde(rename = "item_4_01_auditor_change")]
    Item401AuditorChange,
    #[serde(rename = "item_4_02_non_reliance_restatement")]
    Item402NonRelianceRestatement,
    #[serde(rename = "item_5_02_officer_director_change")]
    Item502OfficerDirectorChange,
    #[serde(rename = "late_filing_nt_10k")]
    LateFilingNt10k,
    #[serde(rename = "late_filing_nt_10q")]
    LateFilingNt10q,
    #[default]
    #[serde(rename = "form_144_planned_sale")]
    Form144PlannedSale,
    #[serde(rename = "ownership_sc_13d")]
    OwnershipSc13d,
    #[serde(rename = "ownership_sc_13g")]
    OwnershipSc13g,
}

impl SecAcuteEventKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Item101MaterialAgreement => "item_1_01_material_agreement",
            Self::Item102TerminationAgreement => "item_1_02_termination_agreement",
            Self::Item103BankruptcyReceivership => "item_1_03_bankruptcy_receivership",
            Self::Item105CybersecurityIncident => "item_1_05_cybersecurity_incident",
            Self::Item203DirectFinancialObligation => "item_2_03_direct_financial_obligation",
            Self::Item204TriggeringEventAcceleration => "item_2_04_triggering_event_acceleration",
            Self::Item206MaterialImpairments => "item_2_06_material_impairments",
            Self::Item401AuditorChange => "item_4_01_auditor_change",
            Self::Item402NonRelianceRestatement => "item_4_02_non_reliance_restatement",
            Self::Item502OfficerDirectorChange => "item_5_02_officer_director_change",
            Self::LateFilingNt10k => "late_filing_nt_10k",
            Self::LateFilingNt10q => "late_filing_nt_10q",
            Self::Form144PlannedSale => "form_144_planned_sale",
            Self::OwnershipSc13d => "ownership_sc_13d",
            Self::OwnershipSc13g => "ownership_sc_13g",
        }
    }

    #[must_use]
    pub fn from_db_str(raw: &str) -> Option<Self> {
        match raw.trim() {
            "item_1_01_material_agreement" => Some(Self::Item101MaterialAgreement),
            "item_1_02_termination_agreement" => Some(Self::Item102TerminationAgreement),
            "item_1_03_bankruptcy_receivership" => Some(Self::Item103BankruptcyReceivership),
            "item_1_05_cybersecurity_incident" => Some(Self::Item105CybersecurityIncident),
            "item_2_03_direct_financial_obligation" => Some(Self::Item203DirectFinancialObligation),
            "item_2_04_triggering_event_acceleration" => {
                Some(Self::Item204TriggeringEventAcceleration)
            }
            "item_2_06_material_impairments" => Some(Self::Item206MaterialImpairments),
            "item_4_01_auditor_change" => Some(Self::Item401AuditorChange),
            "item_4_02_non_reliance_restatement" => Some(Self::Item402NonRelianceRestatement),
            "item_5_02_officer_director_change" => Some(Self::Item502OfficerDirectorChange),
            "late_filing_nt_10k" => Some(Self::LateFilingNt10k),
            "late_filing_nt_10q" => Some(Self::LateFilingNt10q),
            "form_144_planned_sale" => Some(Self::Form144PlannedSale),
            "ownership_sc_13d" => Some(Self::OwnershipSc13d),
            "ownership_sc_13g" => Some(Self::OwnershipSc13g),
            _ => None,
        }
    }

    #[must_use]
    pub const fn is_distress_shock(self) -> bool {
        matches!(
            self,
            Self::Item103BankruptcyReceivership
                | Self::Item401AuditorChange
                | Self::Item402NonRelianceRestatement
                | Self::Item204TriggeringEventAcceleration
                | Self::LateFilingNt10k
                | Self::LateFilingNt10q
        )
    }

    #[must_use]
    pub const fn human_label(self) -> &'static str {
        match self {
            Self::Item101MaterialAgreement => "8-K Item 1.01 Material Definitive Agreement",
            Self::Item102TerminationAgreement => "8-K Item 1.02 Termination of Material Agreement",
            Self::Item103BankruptcyReceivership => "8-K Item 1.03 Bankruptcy or Receivership",
            Self::Item105CybersecurityIncident => "8-K Item 1.05 Material Cybersecurity Incident",
            Self::Item203DirectFinancialObligation => {
                "8-K Item 2.03 Direct Financial Obligation / Off-Balance Sheet"
            }
            Self::Item204TriggeringEventAcceleration => {
                "8-K Item 2.04 Triggering Events / Acceleration of Obligation"
            }
            Self::Item206MaterialImpairments => "8-K Item 2.06 Material Impairments",
            Self::Item401AuditorChange => "8-K Item 4.01 Auditor Change",
            Self::Item402NonRelianceRestatement => {
                "8-K Item 4.02 Non-Reliance on Financial Statements / Restatement"
            }
            Self::Item502OfficerDirectorChange => {
                "8-K Item 5.02 Departure/Election of Directors or Principal Officers"
            }
            Self::LateFilingNt10k => "NT 10-K Notification of Late Annual Filing",
            Self::LateFilingNt10q => "NT 10-Q Notification of Late Quarterly Filing",
            Self::Form144PlannedSale => "Form 144 Notice of Proposed Sale of Securities",
            Self::OwnershipSc13d => "Schedule 13D Activist / >5% Beneficial Ownership",
            Self::OwnershipSc13g => "Schedule 13G Passive >5% Beneficial Ownership",
        }
    }
}

/// Shared optional SEC Item 2.03 and Form 144 detail fields shared across DB records,
/// forensic summaries, and MCP acute-event views via `#[serde(flatten)]`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AcuteEventDetails {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Item 2.03 direct financial obligation principal amount (USD).")]
    pub obligation_principal_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Item 2.03 distress/covenant-breach indicator.")]
    pub obligation_distress_indicator: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Form 144 seller name.")]
    pub seller_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Form 144 seller relationship to issuer.")]
    pub seller_relationship: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Form 144 planned shares to sell.")]
    pub planned_shares: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Form 144 planned aggregate sale value (USD).")]
    pub planned_value_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Form 144 Rule 10b5-1 plan flag.")]
    pub is_10b5_1: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Form 144 approximate sale date (YYYY-MM-DD).")]
    pub approx_sale_date: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SecAcuteEventRecord {
    pub symbol: String,
    pub accession_no: String,
    pub event_kind: SecAcuteEventKind,
    pub form: String,
    pub item_code: Option<String>,
    pub filing_date: String,
    pub acceptance_datetime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seller_cik: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_10b5_1_adoption_date: Option<String>,
    #[serde(default)]
    pub xml_parsed: bool,
    #[serde(flatten)]
    pub details: AcuteEventDetails,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Coupling strength between a ticker and a linked prediction-market contract."
)]
pub enum LinkBasis {
    DirectSettlement,
    #[default]
    MacroProxy,
    NarrativeOnly,
}

impl LinkBasis {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DirectSettlement => "direct_settlement",
            Self::MacroProxy => "macro_proxy",
            Self::NarrativeOnly => "narrative_only",
        }
    }

    #[must_use]
    pub fn from_db_str(raw: &str) -> Option<Self> {
        match raw.trim() {
            "direct_settlement" => Some(Self::DirectSettlement),
            "macro_proxy" => Some(Self::MacroProxy),
            "narrative_only" => Some(Self::NarrativeOnly),
            _ => None,
        }
    }

    #[must_use]
    pub fn parse_cli(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "direct_settlement" | "direct" => Some(Self::DirectSettlement),
            "macro_proxy" | "macro" => Some(Self::MacroProxy),
            "narrative_only" | "narrative" => Some(Self::NarrativeOnly),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TickerRecord {
    pub symbol: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cik: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wiki_slug: Option<String>,
    pub added_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watched_at: Option<String>,
}

impl TickerRecord {
    #[must_use]
    pub fn is_incomplete(&self) -> bool {
        self.cik.is_none() || self.wiki_slug.is_none()
    }

    #[must_use]
    pub fn is_watched(&self) -> bool {
        self.watched_at.is_some()
    }

    #[must_use]
    pub fn metadata(&self) -> TickerMetadata {
        TickerMetadata::from(self)
    }
}

/// Entity metadata for a `tickers` row, omitting `watched_at` so cache writes
/// cannot mutate watchlist membership.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TickerMetadata {
    pub symbol: String,
    pub name: String,
    pub cik: Option<String>,
    pub wiki_slug: Option<String>,
    pub added_at: i64,
}

impl From<&TickerRecord> for TickerMetadata {
    fn from(record: &TickerRecord) -> Self {
        Self {
            symbol: record.symbol.clone(),
            name: record.name.clone(),
            cik: record.cik.clone(),
            wiki_slug: record.wiki_slug.clone(),
            added_at: record.added_at,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EventLinkRecord {
    pub id: i64,
    pub symbol: String,
    pub venue: String,
    pub external_id: String,
    pub title: String,
    pub relation: String,
    #[serde(default)]
    pub link_basis: LinkBasis,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyMetricRow {
    pub symbol: String,
    pub trade_date: String,
    pub wiki_views: Option<i64>,
    pub finra_short_vol: Option<f64>,
    pub finra_total_vol: Option<f64>,
    pub finra_short_ratio: Option<f64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SecXbrlQuarterRecord {
    pub symbol: String,
    pub period_end: String,
    pub fiscal_period: String,
    pub form: String,
    pub revenue_usd: Option<f64>,
    pub eps_diluted: Option<f64>,
    pub operating_income_usd: Option<f64>,
    pub da_usd: Option<f64>,
    pub net_income_usd: Option<f64>,
    pub ocf_usd: Option<f64>,
    pub capex_usd: Option<f64>,
    pub buybacks_usd: Option<f64>,
    pub cash_st_inv_usd: Option<f64>,
    pub total_debt_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_term_debt_usd: Option<f64>,
    pub equity_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basic_shares: Option<f64>,
    pub diluted_shares: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repurchased_shares: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commercial_paper_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tax_expense_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pretax_income_usd: Option<f64>,
    pub total_assets_usd: Option<f64>,
    pub current_assets_usd: Option<f64>,
    pub current_liabilities_usd: Option<f64>,
    pub accounts_receivable_usd: Option<f64>,
    pub inventory_usd: Option<f64>,
    pub ppe_net_usd: Option<f64>,
    pub goodwill_intangibles_usd: Option<f64>,
    pub operating_lease_liability_usd: Option<f64>,
    pub sbc_usd: Option<f64>,
    pub interest_expense_usd: Option<f64>,
    pub cogs_usd: Option<f64>,
    pub sga_usd: Option<f64>,
    pub total_liabilities_usd: Option<f64>,
    pub dividends_paid_usd: Option<f64>,
    pub acquisitions_usd: Option<f64>,
    pub debt_repayment_usd: Option<f64>,
    pub debt_issuance_usd: Option<f64>,
    pub cash_change_usd: Option<f64>,
    pub preferred_stock_usd: Option<f64>,
    pub minority_interest_usd: Option<f64>,
    pub accession_no: Option<String>,
    pub fact_provenance_json: Option<String>,
    pub currency: Option<String>,
    pub filed_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_filed_date: Option<String>,
    #[serde(default)]
    pub effective_filed_date: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub real_estate_gain_on_sale_usd: Option<f64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalystRecommendationRecord {
    pub symbol: String,
    pub period: String,
    pub strong_buy: i64,
    pub buy: i64,
    pub hold: i64,
    pub sell: i64,
    pub strong_sell: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EarningsRecord {
    pub symbol: String,
    pub period: String,
    pub record_type: String,
    pub quarter: Option<i64>,
    pub year: Option<i64>,
    pub actual_eps: Option<f64>,
    pub estimate_eps: Option<f64>,
    pub surprise: Option<f64>,
    pub surprise_pct: Option<f64>,
    pub revenue_estimate: Option<f64>,
    pub revenue_actual: Option<f64>,
    pub hour: Option<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CftcCotRecord {
    pub contract_code: String,
    pub report_date: String,
    pub market_name: String,
    pub open_interest: f64,
    pub noncomm_long: f64,
    pub noncomm_short: f64,
    pub noncomm_net: f64,
    pub comm_long: Option<f64>,
    pub comm_short: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast_money_long: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast_money_short: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast_money_net: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slow_money_long: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slow_money_short: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slow_money_net: Option<f64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MacroSeriesObservationRecord {
    pub series_id: String,
    pub observation_date: String,
    pub value: f64,
    pub fetched_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketQuoteRecord {
    pub symbol: String,
    pub source: String,
    pub price: f64,
    pub change: Option<f64>,
    pub change_pct: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub open: Option<f64>,
    pub prev_close: Option<f64>,
    pub quote_ts: Option<i64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "flat DB/JSON DTO preserving Form 4 line boolean flags"
)]
pub struct InsiderTxRecord {
    pub accession_no: String,
    pub line_idx: i64,
    pub symbol: String,
    pub filing_date: String,
    pub trade_date: String,
    pub insider_name: String,
    pub insider_title: String,
    pub tx_code: String,
    pub shares: f64,
    pub price: f64,
    pub usd_value: f64,
    pub is_10b5_1: bool,
    /// Strict tri-state from top-level `<aff10b5One>`: Some(true), Some(false), or None (pre-2023/absent).
    #[serde(default)]
    pub aff_10b5_1: Option<bool>,
    pub is_corporate_insider: bool,
    #[serde(default)]
    pub is_officer: bool,
    pub is_ten_pct_owner: bool,
    pub ownership_type: String,
    pub nature_of_ownership: Option<String>,
    pub post_tx_shares: Option<f64>,
    pub rpt_owner_cik: Option<String>,
    pub is_amendment: bool,
    /// Shares held immediately before the transaction (`post_tx_shares` minus shares) when computable.
    pub pre_tx_shares: Option<f64>,
    /// Line is flagged as part of a Rule 10b5-1 pre-scheduled plan (any transaction code).
    pub is_plan_flagged: bool,
    /// Line explicitly links an affirmative Rule 10b5-1 footnote (stronger evidence than document-level).
    pub is_footnote_10b5_1: bool,
    /// Code F: shares withheld by the issuer to satisfy tax-withholding obligations (non-signal noise).
    pub is_tax_withholding: bool,
    /// Strict economic intent classification derived from transaction code and Rule 10b5-1 posture.
    #[serde(default)]
    pub tx_class: Form4TxClass,
}

impl InsiderTxRecord {
    #[must_use]
    pub fn effective_tx_class(&self) -> Form4TxClass {
        let code = self.tx_code.trim().to_ascii_uppercase();
        if code == "F" || self.is_tax_withholding {
            return Form4TxClass::TaxWithholding;
        }
        match code.as_str() {
            "P" | "S" => {
                if self.tx_class == Form4TxClass::DerivativeOrGrantMechanic {
                    Form4TxClass::classify(&code, self.is_10b5_1)
                } else {
                    self.tx_class
                }
            }
            _ => Form4TxClass::DerivativeOrGrantMechanic,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InsiderSyncMetaRecord {
    pub symbol: String,
    pub skipped_non_issuer_filings: i64,
    pub truncated_by_fetch_cap: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompanyValuationRecord {
    pub symbol: String,
    pub source: String,
    pub currency: Option<String>,
    pub finnhub_industry: Option<String>,
    pub market_cap_usd: Option<f64>,
    pub shares_outstanding: Option<f64>,
    pub pe_ttm: Option<f64>,
    pub forward_pe: Option<f64>,
    pub pb_annual: Option<f64>,
    /// Finnhub `pfcfShareTTM`: price divided by per-share FCF (equity basis),
    /// never enterprise value / FCF.
    pub equity_p_fcf_ttm: Option<f64>,
    pub ev_to_ebitda_ttm: Option<f64>,
    pub operating_margin_ttm_pct: Option<f64>,
    pub week_52_high: Option<f64>,
    pub week_52_low: Option<f64>,
    pub series_json: Option<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpsEstimateSnapshotRecord {
    pub symbol: String,
    pub target_period: String,
    pub captured_date: String,
    pub eps_estimate: f64,
    pub revenue_est: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetailChatterRecord {
    pub symbol: String,
    pub trade_date: String,
    pub source: String,
    pub rank: Option<i64>,
    pub rank_24h_ago: Option<i64>,
    pub mentions_24h: Option<i64>,
    pub mentions_24h_ago: Option<i64>,
    pub upvotes_24h: Option<i64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "flat DB/JSON DTO preserving Wikipedia spike audit flags"
)]
pub struct WikiSpikeAuditRecord {
    pub symbol: String,
    pub slug: String,
    pub is_obituary_or_bio: bool,
    pub is_non_company_page: bool,
    pub has_cultural_edits: bool,
    pub has_financial_edits: bool,
    pub edits_7d: i64,
    pub detail: Option<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PredictionSnapshotRecord {
    pub id: i64,
    pub link_id: i64,
    pub captured_at: i64,
    pub yes_prob: f64,
    pub volume_usd: Option<f64>,
    pub spread: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub liquidity_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_interest_usd: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextEvidenceRecord {
    pub id: String,
    pub symbol: String,
    pub source: String,
    pub published_at: i64,
    pub title_or_text: String,
    pub url: Option<String>,
}

/// One row of `edgar_filing_text_diffs`: a section-level `YoY` filing text diff,
/// a DEF 14A section excerpt, or an 8-K priority-item watcher event.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FilingTextDiffRecord {
    pub symbol: String,
    pub form: String,
    pub period_key: String,
    pub item_code: String,
    pub accession_no: String,
    pub prev_accession: Option<String>,
    pub filing_date: String,
    pub added_paragraphs: i64,
    pub removed_paragraphs: i64,
    pub jaccard_churn: Option<f64>,
    pub risk_keywords: Option<String>,
    pub excerpt: Option<String>,
    pub extraction_confidence: String,
    pub provenance_json: String,
    #[serde(default)]
    pub modal_hardening_count: i64,
    #[serde(default)]
    pub priority_score: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thesis_drift_excerpt: Option<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EquityDailyPriceRecord {
    pub symbol: String,
    pub trade_date: String,
    pub close_usd: f64,
    pub adj_close_usd: Option<f64>,
    #[serde(default = "default_split_factor")]
    pub split_factor: f64,
    pub source: String,
    pub updated_at: i64,
}

fn default_split_factor() -> f64 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TickerSnapshotRecord {
    pub id: i64,
    pub symbol: String,
    pub snapshot_date: String,
    pub captured_at: String,
    pub schema_version: i64,
    pub active_flags_json: String,
    pub metrics_json: String,
    pub fingerprint: String,
}

#[cfg(test)]
mod tests {
    use super::SecAcuteEventKind;

    #[test]
    fn sec_acute_event_kind_serde_matches_db_strings() {
        let all = [
            SecAcuteEventKind::Item101MaterialAgreement,
            SecAcuteEventKind::Item102TerminationAgreement,
            SecAcuteEventKind::Item103BankruptcyReceivership,
            SecAcuteEventKind::Item105CybersecurityIncident,
            SecAcuteEventKind::Item203DirectFinancialObligation,
            SecAcuteEventKind::Item204TriggeringEventAcceleration,
            SecAcuteEventKind::Item206MaterialImpairments,
            SecAcuteEventKind::Item401AuditorChange,
            SecAcuteEventKind::Item402NonRelianceRestatement,
            SecAcuteEventKind::Item502OfficerDirectorChange,
            SecAcuteEventKind::LateFilingNt10k,
            SecAcuteEventKind::LateFilingNt10q,
            SecAcuteEventKind::Form144PlannedSale,
            SecAcuteEventKind::OwnershipSc13d,
            SecAcuteEventKind::OwnershipSc13g,
        ];
        for kind in all {
            let val = serde_json::to_value(kind).unwrap();
            assert_eq!(val, serde_json::json!(kind.as_str()));
            let round: SecAcuteEventKind = serde_json::from_value(val).unwrap();
            assert_eq!(round, kind);
            assert_eq!(SecAcuteEventKind::from_db_str(kind.as_str()), Some(kind));
        }
        assert!(SecAcuteEventKind::Item103BankruptcyReceivership.is_distress_shock());
        assert!(!SecAcuteEventKind::Item105CybersecurityIncident.is_distress_shock());
        assert!(!SecAcuteEventKind::Item206MaterialImpairments.is_distress_shock());
    }
}
