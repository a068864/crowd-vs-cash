use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TickerRecord {
    pub symbol: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cik: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wiki_slug: Option<String>,
    pub added_at: i64,
}

impl TickerRecord {
    #[must_use]
    pub fn is_incomplete(&self) -> bool {
        self.cik.is_none() || self.wiki_slug.is_none()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventLinkRecord {
    pub id: i64,
    pub symbol: String,
    pub venue: String,
    pub external_id: String,
    pub title: String,
    pub relation: String,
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
    pub diluted_shares: Option<f64>,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    pub is_corporate_insider: bool,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PredictionSnapshotRecord {
    pub id: i64,
    pub link_id: i64,
    pub captured_at: i64,
    pub yes_prob: f64,
    pub volume_usd: Option<f64>,
    pub spread: Option<f64>,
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
#[derive(Debug, Clone, Serialize, Deserialize)]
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
    pub updated_at: i64,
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
