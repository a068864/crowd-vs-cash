use std::collections::BTreeSet;

use chrono::Utc;
use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig, Tool},
    tool, tool_handler, tool_router,
    transport::stdio,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::db::repo::{
    InsiderTxRecord, edgar_filing_index_url, fred_series_url, prediction_market_url,
};
use crate::error::SourceErrorRecord;
use crate::service::{
    CvcService, DegradedSource, MacroRegimeOptions, MacroRegimeReport, MacroSection, TickerDossier,
    UNTRUSTED_TEXT_BOUNDARY, UntrustedTextBlock, normalize_symbol,
};
use crate::stats::{
    AcuteSecEventSummary, CompactTable, IssuerClass, MacroCatalystDate, MacroDiffWindow,
    MacroHistoricalDiff, MacroRegimeSynthesis, MetricValue, SahmLaborDecomposition, round1, round2,
};

const MAX_SUMMARY_PAYLOAD_BYTES: usize = 5_800;

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct ScanWatchlistArgs {
    /// Sort key: flag_count, wiki_pct_desc, news_vel_desc, short_pct_desc, insider_buys_desc, odds_move_desc, analyst_buy_desc, analyst_buy_asc, pe_asc, fcf_yield_desc
    #[serde(default = "default_sort")]
    pub sort_by: String,
    /// Max rows (default 25, max 50)
    #[serde(default = "default_scan_limit")]
    pub limit: usize,
    /// Allow stale/empty cache (default false)
    #[serde(default)]
    pub allow_stale: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct GetDossierArgs {
    /// US ticker symbol (e.g. AAPL, NVDA)
    #[serde(alias = "symbol")]
    pub ticker: String,
    /// View filter: summary (default), valuation, forensics, positioning, attention, diff, or all
    #[serde(default)]
    pub section: Option<String>,
    /// Allow stale/missing cache (default false)
    #[serde(default)]
    pub allow_stale: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct GetFilingDiffArgs {
    /// US ticker symbol (e.g. AAPL, NVDA)
    #[serde(alias = "symbol")]
    pub ticker: String,
    /// Optional section/form filter (e.g. risk_factors, mda, critical_accounting, 10-K, 8-K)
    #[serde(default)]
    pub section: Option<String>,
    /// Max diff rows (default 5, max 20)
    #[serde(default = "default_diff_limit")]
    pub limit: usize,
    /// Allow stale/missing cache (default false)
    #[serde(default)]
    pub allow_stale: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct GetMacroRegimeArgs {
    /// View filter: summary (default), fred, cot, odds, news, flags, or all
    #[serde(default)]
    pub section: Option<String>,
    /// Optional historical diff window: 7d or 30d
    #[serde(default)]
    pub diff: Option<String>,
    /// Allow stale/missing cache (default false)
    #[serde(default)]
    pub allow_stale: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct SyncTickerArgs {
    /// Ticker to add/sync (omit with include_macro=false to sync watchlist)
    #[serde(default, alias = "symbol")]
    pub ticker: Option<String>,
    /// Also sync US macro series, COT, odds, and headlines (default false)
    #[serde(default)]
    pub include_macro: Option<bool>,
    /// Bypass local HTTP TTL cache (default false)
    #[serde(default)]
    pub force_refresh: Option<bool>,
}

fn default_sort() -> String {
    "flag_count".to_string()
}
fn default_scan_limit() -> usize {
    25
}
fn default_diff_limit() -> usize {
    5
}

#[derive(Debug, Serialize)]
struct McpWatchlistScan {
    as_of_utc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_age_hours: Option<f64>,
    is_stale: bool,
    tracked_count: usize,
    returned_count: usize,
    #[serde(skip_serializing_if = "is_false")]
    truncated: bool,
    rows: CompactTable,
}

#[derive(Debug, Serialize)]
struct McpTickerDossier {
    symbol: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    cik: Option<String>,
    issuer_class: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    archetype_tags: Vec<String>,
    as_of_utc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_age_hours: Option<f64>,
    is_stale: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_synced_accession: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_synced_edgar_url: Option<String>,
    triage_bucket: String,
    confidence_cap: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    cap_reasons: Vec<String>,
    empirical_flags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    contrarian_regime: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    not_applicable: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    valuation: Option<McpValuation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    forensics: Option<McpForensics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    positioning: Option<McpPositioning>,
    #[serde(skip_serializing_if = "Option::is_none")]
    attention: Option<McpAttention>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    filing_diffs_preview: Vec<McpFilingDiffPreview>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    recent_filings: Vec<McpRecentFiling>,
    #[serde(skip_serializing_if = "Option::is_none")]
    changes_since_last_scan: Option<McpSnapshotDiffCompact>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    degraded_sources: Vec<DegradedSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    untrusted_text: Option<UntrustedTextBlock>,
}

#[derive(Debug, Serialize)]
struct McpValuation {
    #[serde(skip_serializing_if = "Option::is_none")]
    price_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    market_cap_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    enterprise_value_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    net_debt_mrq_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    net_cash_pct_mcap: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    operating_lease_mrq_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pe_ttm_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pe_5y_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    forward_pe_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pb_mrq_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pb_5y_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ev_ebitda_ttm_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ev_ebitda_5y_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ev_ebit_ttm_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fcf_yield_ttm_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fcf_yield_basis: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    operating_margin_ttm_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gross_buyback_yield_ttm_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    analyst_buy_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    analyst_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    eps_rev_30d_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_earnings_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rev_latest_q_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rev_yoy_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    eps_diluted_latest_q_usd: Option<f64>,
}

#[derive(Debug, Serialize)]
struct McpForensics {
    value_trap_gate_active: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    value_trap_signals: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    filing_diff_risk_keywords: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_filing_jaccard_churn: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ocf_ttm_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    capex_ttm_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fcf_ttm_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sbc_ttm_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sbc_adj_fcf_ttm_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sbc_pct_rev: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sbc_pct_ocf: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    share_cagr_5y_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    net_share_chg_5y_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    buybacks_5y_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sloan_accruals_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    piotroski_score_9: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    beneish_m_score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ar_vs_rev_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inv_vs_rev_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    roic_5y_median_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    roiic_3y_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    implied_fcf_cagr_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    realized_fcf_cagr_5y_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expectations_gap_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    net_shareholder_yield_ttm_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    buyback_mirage: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    uncovered_payout: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    refinancing_tier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    interest_cov_ttm_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hy_oas_bps: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    st_debt_pct_total_debt: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    xbrl_edgar_url: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    acute_events_90d: Vec<McpAcuteEvent>,
}

#[derive(Debug, Serialize)]
struct McpAcuteEvent {
    form: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    item_code: Option<String>,
    filing_date: String,
    accession_no: String,
    is_distress_shock: bool,
    label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    edgar_url: Option<String>,
}

#[derive(Debug, Serialize)]
struct McpPositioning {
    #[serde(skip_serializing_if = "Option::is_none")]
    short_10d_avg_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    short_90d_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    short_as_of: Option<String>,
    ins_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    ins_disc_buys_90d_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ins_disc_buys_30d_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ins_disc_sells_90d_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ins_10b5_1_sells_90d_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ins_ex_fin_sells_90d_usd: Option<f64>,
    ins_regime: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    ins_latest_accession: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ins_latest_edgar_url: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    ins_notable: Vec<McpNotableInsider>,
    pm_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pm_max_delta_7d_pp: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pm_contracts: Vec<McpContractSummary>,
}

#[derive(Debug, Serialize)]
struct McpNotableInsider {
    date: String,
    insider: String,
    title: String,
    code: String,
    usd: f64,
    is_10b5_1: bool,
    accession_no: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    edgar_url: Option<String>,
}

#[derive(Debug, Serialize)]
struct McpContractSummary {
    venue: String,
    contract_id: String,
    title: String,
    relation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    yes_prob_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delta_7d_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
}

#[derive(Debug, Serialize)]
struct McpAttention {
    wiki_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    wiki_90d_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wiki_7d_vs_90d_x: Option<f64>,
    news_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    news_vel_90d_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    news_3d_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    apewisdom_rank: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    apewisdom_mentions_24h: Option<i64>,
}

#[derive(Debug, Serialize)]
struct McpFilingDiffPreview {
    form: String,
    item_code: String,
    filing_date: String,
    accession_no: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    jaccard_churn: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    risk_keywords: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    edgar_url: Option<String>,
}

#[derive(Debug, Serialize)]
struct McpRecentFiling {
    date: String,
    summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    edgar_url: Option<String>,
}

#[derive(Debug, Serialize)]
struct McpSnapshotDiffCompact {
    baseline_date: String,
    current_date: String,
    severity: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    added_flags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    removed_flags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    top_moves: Vec<Value>,
}

#[derive(Debug, Serialize)]
struct McpFilingDiffResponse {
    symbol: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    cik: Option<String>,
    as_of_utc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_age_hours: Option<f64>,
    is_stale: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_synced_accession: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    section_filter: Option<String>,
    total_matching: usize,
    diffs: Vec<McpFilingDiffRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    acute_events_90d: Vec<McpAcuteEvent>,
}

#[derive(Debug, Serialize)]
struct McpFilingDiffRow {
    form: String,
    period_key: String,
    item_code: String,
    filing_date: String,
    accession_no: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    prev_accession: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    edgar_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    prev_edgar_url: Option<String>,
    added_paragraphs: i64,
    removed_paragraphs: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    jaccard_churn: Option<f64>,
    modal_hardening_count: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    risk_keywords: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    excerpt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thesis_drift_excerpt: Option<String>,
}

#[derive(Debug, Serialize)]
struct McpMacroRegime {
    as_of_utc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_age_hours: Option<f64>,
    is_stale: bool,
    confidence_cap: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    cap_reasons: Vec<String>,
    view_filtered: bool,
    synthesis: MacroRegimeSynthesis,
    #[serde(skip_serializing_if = "Option::is_none")]
    labor_decomposition: Option<SahmLaborDecomposition>,
    #[serde(skip_serializing_if = "Option::is_none")]
    transmission_states: Option<McpTransmissionStates>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    cot_structural_caveats: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    fred_series: Vec<McpFredRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    cot_positioning: Vec<McpCotRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    odds: Option<McpMacroOdds>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    upcoming_catalysts: Vec<MacroCatalystDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    historical_diff: Option<MacroHistoricalDiff>,
    #[serde(skip_serializing_if = "Option::is_none")]
    trust_boundary: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    macro_headlines: Vec<crate::service::EvidenceItem>,
}

#[derive(Debug, Serialize)]
struct McpTransmissionStates {
    policy_and_rates: String,
    credit_and_plumbing: String,
    labor_demand: String,
    market_pricing_vs_data: String,
}

#[derive(Debug, Serialize)]
struct McpFredRow {
    series_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    fred_url: Option<String>,
    obs_date: String,
    value: f64,
    unit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    chg_4w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pctl_52w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    level_band: Option<String>,
}

#[derive(Debug, Serialize)]
struct McpCotRow {
    contract_code: String,
    market_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    net_pct_oi: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pctl_52w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fast_vs_slow_pp: Option<f64>,
}

#[derive(Debug, Serialize)]
struct McpMacroOdds {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    implied_fed_path: Vec<McpFedPathRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    cross_venue_markets: Vec<McpCrossVenueRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    contracts: Vec<McpMacroContractId>,
}

#[derive(Debug, Serialize)]
struct McpFedPathRow {
    meeting: String,
    cut_pct: f64,
    hold_pct: f64,
    hike_pct: f64,
}

#[derive(Debug, Serialize)]
struct McpCrossVenueRow {
    category: String,
    title: String,
    consensus_prob_pct: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    spread_pp: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    urls: Vec<String>,
}

#[derive(Debug, Serialize)]
struct McpMacroContractId {
    venue: String,
    contract_id: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    yes_prob_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
}

#[derive(Debug, Serialize)]
struct McpSyncResult {
    as_of_utc: String,
    synced_symbols: Vec<String>,
    macro_synced: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_synced_accession: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_synced_edgar_url: Option<String>,
    tracked_tickers: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    source_errors: Vec<SourceErrorRecord>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    degraded_sources: Vec<DegradedSource>,
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn ok_json<T: Serialize>(value: &T) -> CallToolResult {
    match serde_json::to_string(value) {
        Ok(json) => CallToolResult::success(vec![ContentBlock::text(json)]),
        Err(e) => err_text(&e.to_string()),
    }
}

fn err_text(msg: &str) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(msg.to_string())])
}

fn enum_snake<T: Serialize>(val: &T) -> String {
    serde_json::to_value(val)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let prefix: String = s.chars().take(max_chars.saturating_sub(3)).collect();
    format!("{prefix}...")
}

fn display_venue(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("polymarket") {
        "Polymarket".to_string()
    } else if trimmed.eq_ignore_ascii_case("kalshi") {
        "Kalshi".to_string()
    } else {
        trimmed.to_string()
    }
}

fn stale_ticker_error(symbol: &str, age_hours: Option<f64>) -> CallToolResult {
    let msg = match age_hours {
        Some(age) => format!(
            "Local cache for {symbol} is {age:.1}h old. Call sync_ticker(ticker='{symbol}') for fresh filings, or retry with allow_stale=true."
        ),
        None => format!(
            "Local cache for {symbol} is missing. Call sync_ticker(ticker='{symbol}') for fresh filings, or retry with allow_stale=true."
        ),
    };
    err_text(&msg)
}

#[derive(Clone)]
pub(crate) struct CvcMcpServer {
    service: CvcService,
    tool_router: ToolRouter<Self>,
}

impl CvcMcpServer {
    pub(crate) fn new(service: CvcService) -> Self {
        Self {
            service,
            tool_router: Self::tool_router(),
        }
    }
}

#[doc(hidden)]
pub fn list_tools_for_test() -> Vec<Tool> {
    CvcMcpServer::tool_router().list_all()
}

#[doc(hidden)]
pub async fn invoke_scan_watchlist_for_test(
    service: CvcService,
    sort_by: &str,
    limit: usize,
    allow_stale: Option<bool>,
) -> CallToolResult {
    CvcMcpServer::new(service)
        .scan_watchlist(Parameters(ScanWatchlistArgs {
            sort_by: sort_by.to_string(),
            limit,
            allow_stale,
        }))
        .await
}

#[doc(hidden)]
pub async fn invoke_get_dossier_for_test(
    service: CvcService,
    ticker: &str,
    section: Option<&str>,
    allow_stale: Option<bool>,
) -> CallToolResult {
    CvcMcpServer::new(service)
        .get_dossier(Parameters(GetDossierArgs {
            ticker: ticker.to_string(),
            section: section.map(String::from),
            allow_stale,
        }))
        .await
}

#[doc(hidden)]
pub async fn invoke_get_filing_diff_for_test(
    service: CvcService,
    ticker: &str,
    section: Option<&str>,
    limit: Option<usize>,
    allow_stale: Option<bool>,
) -> CallToolResult {
    CvcMcpServer::new(service)
        .get_filing_diff(Parameters(GetFilingDiffArgs {
            ticker: ticker.to_string(),
            section: section.map(String::from),
            limit: limit.unwrap_or_else(default_diff_limit),
            allow_stale,
        }))
        .await
}

#[doc(hidden)]
pub async fn invoke_get_macro_regime_for_test(
    service: CvcService,
    section: Option<&str>,
    diff: Option<&str>,
    allow_stale: Option<bool>,
) -> CallToolResult {
    CvcMcpServer::new(service)
        .get_macro_regime(Parameters(GetMacroRegimeArgs {
            section: section.map(String::from),
            diff: diff.map(String::from),
            allow_stale,
        }))
        .await
}

#[doc(hidden)]
pub async fn invoke_analyze_ticker_json(
    service: CvcService,
    symbol: &str,
    _refresh: bool,
) -> std::result::Result<String, String> {
    let res = invoke_get_dossier_for_test(service, symbol, Some("summary"), Some(true)).await;
    if res.is_error == Some(true) {
        let msg = res
            .content
            .first()
            .and_then(|c| c.as_text())
            .map(|t| t.text.clone())
            .unwrap_or_else(|| "dossier error".to_string());
        return Err(msg);
    }
    res.content
        .first()
        .and_then(|c| c.as_text())
        .map(|t| t.text.clone())
        .ok_or_else(|| "empty tool result".to_string())
}

#[tool_router]
impl CvcMcpServer {
    #[tool(
        name = "scan_watchlist",
        description = "Offline SQLite watchlist scan ranked by empirical flags, percentiles, Form 4 insiders, or valuation. Never hits the network.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn scan_watchlist(
        &self,
        Parameters(args): Parameters<ScanWatchlistArgs>,
    ) -> CallToolResult {
        let freshness = match self.service.watchlist_cache_freshness().await {
            Ok(f) => f,
            Err(e) => return err_text(&e.to_string()),
        };

        let age_display = freshness.stalest_age_hours.or(freshness.freshest_age_hours);
        if freshness.is_stale && args.allow_stale != Some(true) {
            let msg = match age_display {
                Some(age) if freshness.tracked_count > 0 => format!(
                    "Local watchlist cache is {age:.1}h old (or has unsynced tickers). Call sync_ticker() for fresh data, or retry with allow_stale=true."
                ),
                _ => "Local watchlist cache is missing. Call sync_ticker(ticker='AAPL') to add and sync tickers, or retry with allow_stale=true.".to_string(),
            };
            return err_text(&msg);
        }

        let limit = args.limit.clamp(1, 50);
        let rows = match self.service.scan_watchlist(&args.sort_by, limit).await {
            Ok(r) => r,
            Err(e) => return err_text(&e.to_string()),
        };

        let table_rows: Vec<Vec<Value>> = rows
            .into_iter()
            .map(|r| {
                vec![
                    json!(r.symbol),
                    json!(r.flag_count),
                    json!(
                        r.contrarian_regime
                            .as_ref()
                            .map(enum_snake)
                            .unwrap_or_default()
                    ),
                    json!(enum_snake(&r.triage_bucket)),
                    json!(r.wiki_90d_pctl),
                    json!(r.finra_short_90d_pctl),
                    json!(r.finra_short_10d_avg_pct),
                    json!(r.insider_discretionary_buys_usd_90d),
                    json!(r.insider_other_sells_usd_90d),
                    json!(r.analyst_buy_pct),
                    json!(r.pe_ttm),
                    json!(r.fcf_yield_pct),
                ]
            })
            .collect();

        let mut payload = McpWatchlistScan {
            as_of_utc: Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            cache_age_hours: age_display,
            is_stale: freshness.is_stale,
            tracked_count: freshness.tracked_count,
            returned_count: table_rows.len(),
            truncated: false,
            rows: CompactTable::new(
                &[
                    "sym",
                    "flags",
                    "regime",
                    "triage",
                    "wiki_p90",
                    "finra_p90",
                    "short10_pct",
                    "ins_buy90_usd",
                    "ins_sell90_usd",
                    "buy_pct",
                    "pe_ttm_x",
                    "fcf_yld_pct",
                ],
                table_rows,
            ),
        };

        while payload.rows.rows.len() > 1 {
            match serde_json::to_string(&payload) {
                Ok(s) if s.len() <= MAX_SUMMARY_PAYLOAD_BYTES => break,
                Ok(_) => {
                    payload.rows.rows.pop();
                    payload.returned_count = payload.rows.rows.len();
                    payload.truncated = true;
                }
                Err(e) => return err_text(&e.to_string()),
            }
        }
        ok_json(&payload)
    }

    #[tool(
        name = "get_dossier",
        description = "Offline SQLite contrarian dossier for one ticker: valuation, XBRL forensics, Form 4, FINRA, attention, headlines, and EDGAR URLs. Never hits the network.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn get_dossier(&self, Parameters(args): Parameters<GetDossierArgs>) -> CallToolResult {
        let symbol = match normalize_symbol(&args.ticker) {
            Ok(s) => s,
            Err(e) => return err_text(&e.to_string()),
        };

        let section = match args
            .section
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
        {
            None => "summary".to_string(),
            Some(s)
                if matches!(
                    s.as_str(),
                    "summary"
                        | "valuation"
                        | "forensics"
                        | "positioning"
                        | "attention"
                        | "diff"
                        | "all"
                ) =>
            {
                s
            }
            Some(other) => {
                return err_text(&format!(
                    "unsupported section '{other}'; expected summary, valuation, forensics, positioning, attention, diff, or all"
                ));
            }
        };

        let freshness = match self.service.ticker_cache_freshness(&symbol).await {
            Ok(f) => f,
            Err(e) => return err_text(&e.to_string()),
        };

        if freshness.is_stale && args.allow_stale != Some(true) {
            return stale_ticker_error(&symbol, freshness.cache_age_hours);
        }

        if !freshness.exists {
            let empty = McpTickerDossier {
                symbol: symbol.clone(),
                name: symbol,
                cik: None,
                issuer_class: "general_corporate".to_string(),
                archetype_tags: Vec::new(),
                as_of_utc: Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
                cache_age_hours: None,
                is_stale: true,
                last_synced_accession: None,
                last_synced_edgar_url: None,
                triage_bucket: "quiet_thesis_intact".to_string(),
                confidence_cap: "low".to_string(),
                cap_reasons: vec!["ticker_not_cached".to_string()],
                empirical_flags: Vec::new(),
                contrarian_regime: None,
                not_applicable: Vec::new(),
                valuation: None,
                forensics: None,
                positioning: None,
                attention: None,
                filing_diffs_preview: Vec::new(),
                recent_filings: Vec::new(),
                changes_since_last_scan: None,
                degraded_sources: Vec::new(),
                untrusted_text: None,
            };
            return ok_json(&empty);
        }

        let (dossier, txs, ttm_ebit_usd) =
            match self.service.read_cached_ticker_dossier(&symbol).await {
                Ok(Some(res)) => res,
                Ok(None) => return stale_ticker_error(&symbol, None),
                Err(e) => return err_text(&e.to_string()),
            };

        let mut payload = project_mcp_dossier(
            dossier,
            &txs,
            ttm_ebit_usd,
            freshness.cache_age_hours,
            freshness.is_stale,
            freshness.last_synced_accession,
            &section,
        );

        if section != "all" {
            enforce_dossier_budget(&mut payload);
        }
        ok_json(&payload)
    }

    #[tool(
        name = "get_filing_diff",
        description = "Offline SQLite SEC filing diffs (10-K/10-Q/DEF 14A/8-K) and 90d acute events with section/limit filters and clickable EDGAR URLs.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn get_filing_diff(
        &self,
        Parameters(args): Parameters<GetFilingDiffArgs>,
    ) -> CallToolResult {
        let symbol = match normalize_symbol(&args.ticker) {
            Ok(s) => s,
            Err(e) => return err_text(&e.to_string()),
        };

        let freshness = match self.service.ticker_cache_freshness(&symbol).await {
            Ok(f) => f,
            Err(e) => return err_text(&e.to_string()),
        };

        if freshness.is_stale && args.allow_stale != Some(true) {
            return stale_ticker_error(&symbol, freshness.cache_age_hours);
        }

        let as_of_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        if !freshness.exists {
            return ok_json(&McpFilingDiffResponse {
                symbol,
                cik: None,
                as_of_utc,
                cache_age_hours: None,
                is_stale: true,
                last_synced_accession: None,
                section_filter: args.section,
                total_matching: 0,
                diffs: Vec::new(),
                acute_events_90d: Vec::new(),
            });
        }

        let (ticker, diffs, acute_events, total_matching) = match self
            .service
            .read_cached_filing_diffs(&symbol, args.section.as_deref(), args.limit)
            .await
        {
            Ok(Some(res)) => res,
            Ok(None) => return stale_ticker_error(&symbol, None),
            Err(e) => return err_text(&e.to_string()),
        };

        let diff_rows = diffs
            .into_iter()
            .map(|d| {
                let prev_edgar_url = d
                    .prev_accession
                    .as_deref()
                    .and_then(|acc| edgar_filing_index_url(ticker.cik.as_deref(), acc));
                McpFilingDiffRow {
                    form: d.form,
                    period_key: d.period_key,
                    item_code: d.item_code,
                    filing_date: d.filing_date,
                    accession_no: d.accession_no,
                    prev_accession: d.prev_accession,
                    edgar_url: d.edgar_url,
                    prev_edgar_url,
                    added_paragraphs: d.added_paragraphs,
                    removed_paragraphs: d.removed_paragraphs,
                    jaccard_churn: d.jaccard_churn,
                    modal_hardening_count: d.modal_hardening_count,
                    risk_keywords: d.risk_keywords,
                    excerpt: d.excerpt.map(|s| truncate_chars(&s, 400)),
                    thesis_drift_excerpt: d.thesis_drift_excerpt.map(|s| truncate_chars(&s, 400)),
                }
            })
            .collect();

        let acute_rows = acute_events
            .into_iter()
            .take(10)
            .map(project_acute_event)
            .collect();

        ok_json(&McpFilingDiffResponse {
            symbol: ticker.symbol,
            cik: ticker.cik,
            as_of_utc,
            cache_age_hours: freshness.cache_age_hours,
            is_stale: freshness.is_stale,
            last_synced_accession: freshness.last_synced_accession,
            section_filter: args.section,
            total_matching,
            diffs: diff_rows,
            acute_events_90d: acute_rows,
        })
    }

    #[tool(
        name = "get_macro_regime",
        description = "Offline SQLite US macro regime: FRED series + URLs, CFTC COT, Kalshi/Polymarket odds, Sahm labor decomposition, and catalysts. Never hits the network.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn get_macro_regime(
        &self,
        Parameters(args): Parameters<GetMacroRegimeArgs>,
    ) -> CallToolResult {
        let diff = match args.diff.as_deref() {
            Some(raw) => match MacroDiffWindow::parse(raw) {
                Some(w) => Some(w),
                None => {
                    return err_text(&format!("unsupported diff '{raw}'; expected '7d' or '30d'"));
                }
            },
            None => None,
        };

        let raw_section = args
            .section
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        let (service_section, is_summary, is_all) = match raw_section.as_deref() {
            None | Some("summary") => (None, true, false),
            Some("all") => (None, false, true),
            Some(other) => match MacroSection::parse(other) {
                Some(sec) => (Some(sec), false, false),
                None => {
                    return err_text(&format!(
                        "unsupported section '{other}'; expected summary, fred, cot, odds, news, flags, or all"
                    ));
                }
            },
        };

        let freshness = match self.service.macro_cache_freshness().await {
            Ok(f) => f,
            Err(e) => return err_text(&e.to_string()),
        };

        if freshness.is_stale && args.allow_stale != Some(true) {
            let msg = match freshness.cache_age_hours {
                Some(age) => format!(
                    "Local cache for MACRO is {age:.1}h old. Call sync_ticker(include_macro=true) for fresh macro data, or retry with allow_stale=true."
                ),
                None => "Local cache for MACRO is missing. Call sync_ticker(include_macro=true) for fresh macro data, or retry with allow_stale=true.".to_string(),
            };
            return err_text(&msg);
        }

        let report = match self
            .service
            .read_cached_macro_regime(MacroRegimeOptions {
                force_refresh: false,
                diff,
                section: service_section,
                compact: false,
            })
            .await
        {
            Ok(r) => r,
            Err(e) => return err_text(&e.to_string()),
        };

        let mut payload = project_mcp_macro(
            report,
            freshness.cache_age_hours,
            freshness.is_stale,
            service_section,
            is_summary,
            is_all,
        );
        if is_summary {
            enforce_macro_budget(&mut payload);
        }
        ok_json(&payload)
    }

    #[tool(
        name = "sync_ticker",
        description = "Fetch fresh SEC EDGAR, FINRA, Wikipedia, news, and optional US macro data into local SQLite. The only tool that performs network I/O.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn sync_ticker(&self, Parameters(args): Parameters<SyncTickerArgs>) -> CallToolResult {
        let force_refresh = args.force_refresh.unwrap_or(false);
        let include_macro = args.include_macro.unwrap_or(false);
        let as_of_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();

        let mut synced_symbols = Vec::new();
        let mut source_errors = Vec::new();
        let mut last_synced_accession = None;
        let mut last_synced_edgar_url = None;

        if let Some(raw_ticker) = args.ticker.as_deref().filter(|s| !s.trim().is_empty()) {
            match self
                .service
                .sync_single_ticker(raw_ticker, force_refresh)
                .await
            {
                Ok((ticker_rec, errs)) => {
                    synced_symbols.push(ticker_rec.symbol.clone());
                    source_errors.extend(errs);
                    if let Ok(fresh) = self
                        .service
                        .ticker_cache_freshness(&ticker_rec.symbol)
                        .await
                    {
                        last_synced_accession = fresh.last_synced_accession;
                        last_synced_edgar_url = last_synced_accession
                            .as_deref()
                            .and_then(|acc| edgar_filing_index_url(ticker_rec.cik.as_deref(), acc));
                    }
                }
                Err(e) => return err_text(&e.to_string()),
            }
        } else if !include_macro {
            match self.service.sync_watchlist(force_refresh).await {
                Ok(status) => {
                    synced_symbols = status.synced_symbols;
                    source_errors.extend(status.source_errors);
                }
                Err(e) => return err_text(&e.to_string()),
            }
        }

        if include_macro {
            match self
                .service
                .macro_regime_with_options(MacroRegimeOptions {
                    force_refresh,
                    ..Default::default()
                })
                .await
            {
                Ok(report) => source_errors.extend(report.source_errors),
                Err(e) => return err_text(&e.to_string()),
            }
        }

        let status = match self.service.sync_and_status(None, true).await {
            Ok(s) => s,
            Err(e) => return err_text(&e.to_string()),
        };

        ok_json(&McpSyncResult {
            as_of_utc,
            synced_symbols,
            macro_synced: include_macro,
            last_synced_accession,
            last_synced_edgar_url,
            tracked_tickers: status.tracked_tickers,
            source_errors,
            degraded_sources: status.degraded_sources,
        })
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for CvcMcpServer {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::default();
        info.server_info = Implementation::new("crowd-vs-cash", env!("CARGO_PKG_VERSION"));
        info.capabilities = ServerCapabilities::builder().enable_tools().build();
        info.instructions = Some(
            "Crowd vs. Cash (cvc) offline-first contrarian data engine. Read tools query local SQLite only and return isError=true when cache is missing/stale; call sync_ticker or pass allow_stale=true."
                .to_string(),
        );
        info
    }
}

pub async fn run_stdio_server(service: CvcService) -> crate::error::Result<()> {
    let server = CvcMcpServer::new(service);
    let running = server
        .serve(stdio())
        .await
        .map_err(|e| crate::error::CvcError::Mcp(e.to_string()))?;
    running
        .waiting()
        .await
        .map_err(|e| crate::error::CvcError::Mcp(e.to_string()))?;
    Ok(())
}

fn metric_provenance_url<T>(mv: &MetricValue<T>) -> Option<String> {
    match mv {
        MetricValue::Computed {
            provenance: Some(p),
            ..
        } if !p.edgar_url.is_empty() => Some(p.edgar_url.clone()),
        _ => None,
    }
}

fn project_acute_event(e: AcuteSecEventSummary) -> McpAcuteEvent {
    McpAcuteEvent {
        form: e.form,
        item_code: e.item_code,
        filing_date: e.filing_date,
        accession_no: e.accession_no,
        is_distress_shock: e.is_distress_shock,
        label: e.label,
        edgar_url: e.edgar_url,
    }
}

fn pick_notable_insiders(
    txs: &[InsiderTxRecord],
    cik: Option<&str>,
    limit: usize,
) -> Vec<McpNotableInsider> {
    let mut ranked: Vec<(u8, &InsiderTxRecord)> = txs
        .iter()
        .filter(|t| t.is_corporate_insider && (t.tx_code == "P" || t.tx_code == "S"))
        .map(|t| {
            let tier = match (t.tx_code.as_str(), t.is_10b5_1) {
                ("P", false) => 0,
                ("S", false) => 1,
                ("S", true) => 2,
                _ => 3,
            };
            (tier, t)
        })
        .collect();
    ranked.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.usd_value.total_cmp(&a.1.usd_value))
            .then_with(|| b.1.trade_date.cmp(&a.1.trade_date))
    });
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, t)| McpNotableInsider {
            date: t.trade_date.clone(),
            insider: t.insider_name.clone(),
            title: t.insider_title.clone(),
            code: t.tx_code.clone(),
            usd: round2(t.usd_value),
            is_10b5_1: t.is_10b5_1,
            accession_no: t.accession_no.clone(),
            edgar_url: edgar_filing_index_url(cik, &t.accession_no),
        })
        .collect()
}

fn project_mcp_dossier(
    dossier: TickerDossier,
    txs: &[InsiderTxRecord],
    ttm_ebit_usd: Option<f64>,
    cache_age_hours: Option<f64>,
    is_stale: bool,
    last_synced_accession: Option<String>,
    section: &str,
) -> McpTickerDossier {
    let cik = dossier.cik.clone();
    let issuer_class = dossier.fundamental_context.issuer_class;
    let last_synced_edgar_url = last_synced_accession
        .as_deref()
        .and_then(|acc| edgar_filing_index_url(cik.as_deref(), acc));

    let mut not_applicable_set = BTreeSet::new();
    let mut not_applicable = Vec::new();
    for sm in &dossier
        .fundamental_context
        .forensic_summary
        .suppressed_metrics
    {
        let entry = format!("{}: {}", sm.metric, sm.reason);
        if not_applicable_set.insert(entry.clone()) {
            not_applicable.push(entry);
        }
    }

    let val = &dossier.market_context.valuation;
    let net_debt_mrq_usd = if val.enterprise_value_usd.is_none() {
        if issuer_class == IssuerClass::BankOrInsurer {
            let entry = format!(
                "valuation.net_debt_mrq_usd: not meaningful for {} issuers",
                issuer_class.as_str()
            );
            if not_applicable_set.insert(entry.clone()) {
                not_applicable.push(entry);
            }
        }
        None
    } else {
        val.ev_components
            .as_ref()
            .and_then(|ev| match (ev.total_debt_usd, ev.cash_st_inv_usd) {
                (Some(debt), Some(cash)) if debt.is_finite() && cash.is_finite() => {
                    Some(round2(debt - cash))
                }
                _ => None,
            })
    };
    let operating_lease_mrq_usd = val
        .ev_components
        .as_ref()
        .and_then(|ev| ev.operating_lease_liability_usd);

    let ev_ebitda_suppressed = val
        .suppressed_multiples
        .iter()
        .find(|m| m.metric == "ev_ebitda");
    let ev_ebit_ttm_x = if issuer_class != IssuerClass::GeneralCorporate {
        let entry = format!(
            "valuation.ev_ebit_ttm_x: not meaningful for {} issuers",
            issuer_class.as_str()
        );
        if not_applicable_set.insert(entry.clone()) {
            not_applicable.push(entry);
        }
        None
    } else if let Some(sm) = ev_ebitda_suppressed {
        if sm.reason.contains("financial/REIT") {
            let entry = "valuation.ev_ebit_ttm_x: financial/REIT sector excluded from EV multiples"
                .to_string();
            if not_applicable_set.insert(entry.clone()) {
                not_applicable.push(entry);
            }
        }
        None
    } else {
        match (val.enterprise_value_usd, ttm_ebit_usd) {
            (Some(ev), Some(ebit))
                if ev.is_finite() && ebit.is_finite() && ev > 0.0 && ebit > 0.0 =>
            {
                Some(round2(ev / ebit))
            }
            _ => None,
        }
    };

    let want_all = section == "all";
    let want_summary = section == "summary";
    let want_val = want_all || want_summary || section == "valuation";
    let want_for = want_all || want_summary || section == "forensics";
    let want_pos = want_all || want_summary || section == "positioning";
    let want_att = want_all || want_summary || section == "attention";
    let want_diff = want_all || want_summary || section == "diff";

    let valuation = want_val.then(|| McpValuation {
        price_usd: dossier.market_context.quote.price_usd,
        market_cap_usd: val.market_cap_usd,
        enterprise_value_usd: val.enterprise_value_usd,
        net_debt_mrq_usd,
        net_cash_pct_mcap: val.net_cash_pct_mcap,
        operating_lease_mrq_usd,
        pe_ttm_x: val.pe_ttm,
        pe_5y_pctl: val.pe_ttm_5y_pctl,
        forward_pe_x: val.forward_pe,
        pb_mrq_x: val.pb,
        pb_5y_pctl: val.pb_5y_pctl,
        ev_ebitda_ttm_x: val.ev_ebitda,
        ev_ebitda_5y_pctl: val.ev_ebitda_5y_pctl,
        ev_ebit_ttm_x,
        fcf_yield_ttm_pct: val.fcf_yield_pct,
        fcf_yield_basis: val.fcf_yield_basis.clone(),
        operating_margin_ttm_pct: val.operating_margin_ttm_pct,
        gross_buyback_yield_ttm_pct: val.gross_buyback_yield_pct,
        analyst_buy_pct: dossier.market_context.analyst_ratings.buy_pct,
        analyst_count: dossier.market_context.analyst_ratings.total_analysts,
        eps_rev_30d_pct: dossier.market_context.eps_revisions.rev_30d_pct,
        next_earnings_date: dossier
            .market_context
            .earnings
            .upcoming
            .as_ref()
            .map(|u| u.date.clone()),
        rev_latest_q_usd: dossier
            .market_context
            .sec_fundamentals
            .latest_quarterly_revenue_usd,
        rev_yoy_pct: dossier
            .market_context
            .sec_fundamentals
            .yoy_revenue_growth_pct,
        eps_diluted_latest_q_usd: dossier
            .market_context
            .sec_fundamentals
            .latest_quarterly_eps_diluted_usd,
    });

    let f_ctx = &dossier.fundamental_context;
    let forensics = want_for.then(|| {
        let sbc = f_ctx.forensics.sbc_fcf.as_value();
        let dil = f_ctx.forensics.dilution.as_value();
        let sloan = f_ctx.forensics.sloan_accruals.as_value();
        let pio = f_ctx.forensics.piotroski.as_value();
        let ben = f_ctx.forensics.beneish.as_value();
        let wc = f_ctx.forensics.working_capital_divergence.as_value();
        let roic = f_ctx.forensics.roic.as_value();
        let exp = f_ctx.expectations.as_value();
        let sy = f_ctx.capital.shareholder_yield.as_value();
        let refi = f_ctx.capital.refinancing.as_value();
        let cliff = f_ctx.forensics.refinancing_cliff.as_value();
        let xbrl_edgar_url = metric_provenance_url(&f_ctx.forensics.sbc_fcf)
            .or_else(|| metric_provenance_url(&f_ctx.forensics.dilution));

        McpForensics {
            value_trap_gate_active: f_ctx.forensic_summary.value_trap_gate_active,
            value_trap_signals: f_ctx.forensic_summary.value_trap_signals.clone(),
            filing_diff_risk_keywords: f_ctx.forensic_summary.filing_diff_risk_keywords.clone(),
            max_filing_jaccard_churn: f_ctx.forensic_summary.max_filing_jaccard_churn,
            ocf_ttm_usd: sbc.map(|s| s.ocf_ttm_usd),
            capex_ttm_usd: sbc.map(|s| s.capex_ttm_usd),
            fcf_ttm_usd: sbc.map(|s| s.fcf_ttm_usd),
            sbc_ttm_usd: sbc.map(|s| s.sbc_ttm_usd),
            sbc_adj_fcf_ttm_usd: sbc.map(|s| s.sbc_adjusted_fcf_ttm_usd),
            sbc_pct_rev: sbc.map(|s| s.sbc_pct_revenue),
            sbc_pct_ocf: sbc.and_then(|s| s.sbc_pct_ocf),
            share_cagr_5y_pct: dil.and_then(|d| d.diluted_share_cagr_5y_pct),
            net_share_chg_5y_pct: dil.and_then(|d| d.net_share_change_5y_pct),
            buybacks_5y_usd: dil.and_then(|d| d.gross_buybacks_5y_usd),
            sloan_accruals_pct: sloan.map(|s| s.ratio_pct),
            piotroski_score_9: pio.map(|p| p.score),
            beneish_m_score: ben.and_then(|b| b.m_score),
            ar_vs_rev_pp: wc.map(|w| w.ar_growth_minus_revenue_pp),
            inv_vs_rev_pp: wc.and_then(|w| w.inventory_growth_minus_revenue_pp),
            roic_5y_median_pct: roic.and_then(|r| r.roic_5y_median_pct),
            roiic_3y_pct: roic.and_then(|r| r.roiic_3y_pct),
            implied_fcf_cagr_pct: exp.and_then(|e| e.base_implied_fcf_cagr_pct),
            realized_fcf_cagr_5y_pct: exp.and_then(|e| e.historical_fcf_cagr_5y_pct),
            expectations_gap_pp: exp.and_then(|e| e.expectations_gap_pp),
            net_shareholder_yield_ttm_pct: sy.and_then(|s| s.net_shareholder_yield_pct),
            buyback_mirage: sy.map(|s| s.buyback_mirage),
            uncovered_payout: sy.map(|s| s.uncovered_payout),
            refinancing_tier: refi.map(|r| enum_snake(&r.tier)),
            interest_cov_ttm_x: refi.and_then(|r| r.interest_coverage),
            hy_oas_bps: refi
                .and_then(|r| r.hy_oas_pct)
                .map(|pct| round1(pct * 100.0)),
            st_debt_pct_total_debt: cliff.map(|c| c.near_term_debt_share_pct),
            xbrl_edgar_url,
            acute_events_90d: f_ctx
                .forensics
                .acute_sec_events_90d
                .iter()
                .take(5)
                .cloned()
                .map(project_acute_event)
                .collect(),
        }
    });

    let positioning = want_pos.then(|| {
        let pm_contracts = dossier
            .prediction_markets
            .contracts
            .as_ref()
            .map(|tbl| {
                tbl.rows
                    .iter()
                    .take(3)
                    .map(|row| {
                        let raw_venue = tbl
                            .cell(row, "venue")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let contract_id = tbl
                            .cell(row, "external_id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let title = tbl
                            .cell(row, "title")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let relation = tbl
                            .cell(row, "relation")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let yes_prob_pct = tbl.cell(row, "yes_prob_pct").and_then(Value::as_f64);
                        let delta_7d_pp = tbl.cell(row, "delta_7d_pp").and_then(Value::as_f64);
                        let raw_url = tbl.cell(row, "url").and_then(Value::as_str);
                        let url = prediction_market_url(raw_venue, &contract_id, raw_url);
                        McpContractSummary {
                            venue: display_venue(raw_venue),
                            contract_id,
                            title,
                            relation,
                            yes_prob_pct,
                            delta_7d_pp,
                            url,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        let ins_available = dossier.insiders.status != crate::stats::MetricStatus::Missing;
        McpPositioning {
            short_10d_avg_pct: dossier.short_volume.avg_10d_short_pct,
            short_90d_pctl: dossier.short_volume.percentile_90d,
            short_as_of: dossier.short_volume.as_of.clone(),
            ins_status: enum_snake(&dossier.insiders.status),
            ins_disc_buys_90d_usd: ins_available
                .then_some(dossier.insiders.discretionary_buys.total_usd),
            ins_disc_buys_30d_usd: dossier
                .insiders
                .discretionary_cluster_buy_30d
                .as_ref()
                .map(|c| c.total_usd),
            ins_disc_sells_90d_usd: ins_available.then_some(dossier.insiders.other_sells.total_usd),
            ins_10b5_1_sells_90d_usd: ins_available
                .then_some(dossier.insiders.plan_10b5_1_sells.total_usd),
            ins_ex_fin_sells_90d_usd: dossier.insiders.exercise_financed_sells_90d_usd,
            ins_regime: enum_snake(&dossier.insiders.signal_regime),
            ins_latest_accession: dossier.insiders.latest_accession_no.clone(),
            ins_latest_edgar_url: dossier.insiders.latest_edgar_url.clone(),
            ins_notable: pick_notable_insiders(txs, cik.as_deref(), 3),
            pm_status: enum_snake(&dossier.prediction_markets.status),
            pm_max_delta_7d_pp: dossier.prediction_markets.max_abs_delta_7d_pp,
            pm_contracts,
        }
    });

    let attention = want_att.then(|| McpAttention {
        wiki_status: enum_snake(&dossier.attention.wikipedia.status),
        wiki_90d_pctl: dossier.attention.wikipedia.percentile_90d,
        wiki_7d_vs_90d_x: dossier.attention.wikipedia.ratio_7d_to_90d_median,
        news_status: enum_snake(&dossier.attention.news_velocity.status),
        news_vel_90d_pctl: dossier.attention.news_velocity.percentile_90d,
        news_3d_count: dossier.attention.news_velocity.unique_clusters_3d,
        apewisdom_rank: dossier.attention.retail_chatter.rank,
        apewisdom_mentions_24h: dossier.attention.retail_chatter.mentions_24h,
    });

    let filing_diffs_preview = if want_for || want_diff {
        f_ctx
            .filing_text_diffs
            .iter()
            .take(2)
            .map(|d| McpFilingDiffPreview {
                form: d.form.clone(),
                item_code: d.item_code.clone(),
                filing_date: d.filing_date.clone(),
                accession_no: d.accession_no.clone(),
                jaccard_churn: d.jaccard_churn,
                risk_keywords: d.risk_keywords.clone(),
                edgar_url: d.edgar_url.clone(),
            })
            .collect()
    } else {
        Vec::new()
    };

    let recent_filings = if want_val || want_for {
        dossier
            .market_context
            .recent_filings
            .items
            .as_ref()
            .map(|tbl| {
                tbl.rows
                    .iter()
                    .take(4)
                    .map(|row| McpRecentFiling {
                        date: tbl
                            .cell(row, "date")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        summary: tbl
                            .cell(row, "summary")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        edgar_url: tbl
                            .cell(row, "url")
                            .and_then(Value::as_str)
                            .map(String::from),
                    })
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let changes_since_last_scan = if want_diff {
        dossier
            .changes_since_last_scan
            .map(|d| McpSnapshotDiffCompact {
                baseline_date: d.previous_snapshot_date,
                current_date: d.current_snapshot_date,
                severity: enum_snake(&d.severity),
                added_flags: d.added_flags,
                removed_flags: d.removed_flags,
                top_moves: d
                    .material_metric_moves
                    .into_iter()
                    .take(5)
                    .map(|m| {
                        json!({
                            "metric": m.metric,
                            "prev": m.previous_value,
                            "curr": m.current_value,
                            "delta": m.delta,
                        })
                    })
                    .collect(),
            })
    } else {
        None
    };

    let untrusted_text = if want_att {
        let mut ut = dossier.untrusted_text;
        ut.headlines.rows.truncate(5);
        (!ut.headlines.rows.is_empty()).then_some(ut)
    } else {
        None
    };

    McpTickerDossier {
        symbol: dossier.symbol,
        name: dossier.name,
        cik,
        issuer_class: enum_snake(&issuer_class),
        archetype_tags: f_ctx.forensic_summary.archetype_tags.clone(),
        as_of_utc: dossier.as_of_utc,
        cache_age_hours,
        is_stale,
        last_synced_accession,
        last_synced_edgar_url,
        triage_bucket: enum_snake(&dossier.triage_bucket),
        confidence_cap: dossier.data_completeness.confidence_cap,
        cap_reasons: dossier.data_completeness.cap_reasons,
        empirical_flags: dossier.empirical_flags,
        contrarian_regime: dossier
            .divergence_context
            .contrarian_regime
            .map(|r| enum_snake(&r.regime)),
        not_applicable,
        valuation,
        forensics,
        positioning,
        attention,
        filing_diffs_preview,
        recent_filings,
        changes_since_last_scan,
        degraded_sources: dossier.degraded_sources,
        untrusted_text,
    }
}

fn enforce_dossier_budget(payload: &mut McpTickerDossier) {
    let fits = |p: &McpTickerDossier| {
        serde_json::to_string(p).is_ok_and(|s| s.len() <= MAX_SUMMARY_PAYLOAD_BYTES)
    };
    if fits(payload) {
        return;
    }
    while payload
        .untrusted_text
        .as_ref()
        .is_some_and(|ut| !ut.headlines.rows.is_empty())
        && !fits(payload)
    {
        if let Some(ut) = payload.untrusted_text.as_mut() {
            ut.headlines.rows.pop();
        }
    }
    if !fits(payload) {
        payload.untrusted_text = None;
    }
    while !payload.recent_filings.is_empty() && !fits(payload) {
        payload.recent_filings.pop();
    }
    while !payload.filing_diffs_preview.is_empty() && !fits(payload) {
        payload.filing_diffs_preview.pop();
    }
    while payload
        .changes_since_last_scan
        .as_ref()
        .is_some_and(|c| !c.top_moves.is_empty())
        && !fits(payload)
    {
        if let Some(c) = payload.changes_since_last_scan.as_mut() {
            c.top_moves.pop();
        }
    }
    if !fits(payload) {
        payload.changes_since_last_scan = None;
    }
    while payload
        .positioning
        .as_ref()
        .is_some_and(|pos| !pos.ins_notable.is_empty())
        && !fits(payload)
    {
        if let Some(pos) = payload.positioning.as_mut() {
            pos.ins_notable.pop();
        }
    }
    while payload
        .positioning
        .as_ref()
        .is_some_and(|pos| !pos.pm_contracts.is_empty())
        && !fits(payload)
    {
        if let Some(pos) = payload.positioning.as_mut() {
            pos.pm_contracts.pop();
        }
    }
    while payload
        .forensics
        .as_ref()
        .is_some_and(|for_ctx| !for_ctx.acute_events_90d.is_empty())
        && !fits(payload)
    {
        if let Some(for_ctx) = payload.forensics.as_mut() {
            for_ctx.acute_events_90d.pop();
        }
    }
    while payload.degraded_sources.len() > 2 && !fits(payload) {
        payload.degraded_sources.pop();
    }
    while payload.cap_reasons.len() > 2 && !fits(payload) {
        payload.cap_reasons.pop();
    }
    while payload.not_applicable.len() > 4 && !fits(payload) {
        payload.not_applicable.pop();
    }
    while !payload.degraded_sources.is_empty() && !fits(payload) {
        payload.degraded_sources.pop();
    }
    while !payload.cap_reasons.is_empty() && !fits(payload) {
        payload.cap_reasons.pop();
    }
}

fn project_mcp_macro(
    report: MacroRegimeReport,
    cache_age_hours: Option<f64>,
    is_stale: bool,
    section: Option<MacroSection>,
    is_summary: bool,
    is_all: bool,
) -> McpMacroRegime {
    const KEY_SUMMARY_SERIES: &[&str] = &[
        "BAMLH0A0HYM2",
        "T10Y2Y",
        "T10Y3M",
        "DFII10",
        "T5YIFR",
        "NFCI",
        "SAHMREALTIME",
        "ICSA",
        "VIXCLS",
        "DERIVED_NET_LIQUIDITY",
    ];

    let want_fred = is_all || is_summary || section == Some(MacroSection::Fred);
    let want_cot = is_all || is_summary || section == Some(MacroSection::Cot);
    let want_odds = is_all || is_summary || section == Some(MacroSection::Odds);
    let want_news = is_all || is_summary || section == Some(MacroSection::News);

    let fred_series: Vec<McpFredRow> = if want_fred {
        report
            .fred_macro
            .into_iter()
            .filter(|s| !is_summary || KEY_SUMMARY_SERIES.contains(&s.series_id.as_str()))
            .map(|s| {
                let fred_url = fred_series_url(&s.series_id);
                McpFredRow {
                    series_id: s.series_id,
                    fred_url,
                    obs_date: s.observation_date,
                    value: s.latest_value,
                    unit: s.unit,
                    chg_4w: s.change_4w,
                    pctl_52w: s.percentile_52w,
                    level_band: s.level_band,
                }
            })
            .collect()
    } else {
        Vec::new()
    };

    let cot_positioning: Vec<McpCotRow> = if want_cot {
        let mut rows: Vec<McpCotRow> = report
            .cftc_macro_cot
            .into_iter()
            .map(|c| McpCotRow {
                contract_code: c.contract_code,
                market_name: c.market_name,
                as_of: c.as_of,
                net_pct_oi: c.noncomm_net_pct_oi,
                pctl_52w: c.percentile_52w,
                fast_vs_slow_pp: c.fast_vs_slow_divergence_pp,
            })
            .collect();
        if is_summary {
            rows.sort_by(|a, b| {
                let da = a.pctl_52w.map_or(0.0, |p| (p - 50.0).abs());
                let db = b.pctl_52w.map_or(0.0, |p| (p - 50.0).abs());
                db.total_cmp(&da)
            });
            rows.truncate(5);
        }
        rows
    } else {
        Vec::new()
    };

    let odds = want_odds.then(|| {
        let fed_limit = if is_summary { 4 } else { 12 };
        let cv_limit = if is_summary { 4 } else { 12 };
        let contract_limit = if is_summary { 4 } else { 12 };
        let contracts = report
            .polymarket_macro
            .into_iter()
            .chain(report.kalshi_macro)
            .take(contract_limit)
            .map(|m| {
                let url = prediction_market_url(&m.venue, &m.external_id, m.url.as_deref());
                McpMacroContractId {
                    venue: display_venue(&m.venue),
                    contract_id: m.external_id,
                    title: m.title,
                    yes_prob_pct: m.yes_prob.map(|p| round1(p * 100.0)),
                    url,
                }
            })
            .collect();

        McpMacroOdds {
            implied_fed_path: report
                .implied_fed_path
                .into_iter()
                .take(fed_limit)
                .map(|m| McpFedPathRow {
                    meeting: m.meeting,
                    cut_pct: m.cut_prob_pct,
                    hold_pct: m.hold_prob_pct,
                    hike_pct: m.hike_prob_pct,
                })
                .collect(),
            cross_venue_markets: report
                .cross_venue_markets
                .into_iter()
                .take(cv_limit)
                .map(|m| McpCrossVenueRow {
                    category: m.category,
                    title: m.title,
                    consensus_prob_pct: m.consensus_prob_pct,
                    spread_pp: m.spread_pp,
                    urls: m.urls,
                })
                .collect(),
            contracts,
        }
    });

    let mut macro_headlines = if want_news {
        report.macro_headlines
    } else {
        Vec::new()
    };
    if is_summary {
        macro_headlines.truncate(5);
    }

    let (labor_decomposition, transmission_states, cot_structural_caveats) =
        match report.macro_diagnostics {
            Some(diag) => (
                Some(diag.labor_decomposition),
                Some(McpTransmissionStates {
                    policy_and_rates: diag.transmission_chain.policy_and_rates.state,
                    credit_and_plumbing: diag.transmission_chain.credit_and_plumbing.state,
                    labor_demand: diag.transmission_chain.labor_demand.state,
                    market_pricing_vs_data: diag.transmission_chain.market_pricing_vs_data.state,
                }),
                diag.cot_structural_caveats,
            ),
            None => (None, None, Vec::new()),
        };

    McpMacroRegime {
        as_of_utc: report.as_of_utc,
        cache_age_hours,
        is_stale,
        confidence_cap: report.data_completeness.confidence_cap,
        cap_reasons: report.data_completeness.cap_reasons,
        view_filtered: report.data_completeness.view_filtered || is_summary,
        synthesis: report.synthesis,
        labor_decomposition,
        transmission_states,
        cot_structural_caveats,
        fred_series,
        cot_positioning,
        odds,
        upcoming_catalysts: report.upcoming_catalysts.into_iter().take(4).collect(),
        historical_diff: report.historical_diff,
        trust_boundary: (!macro_headlines.is_empty()).then(|| UNTRUSTED_TEXT_BOUNDARY.to_string()),
        macro_headlines,
    }
}

fn enforce_macro_budget(payload: &mut McpMacroRegime) {
    let fits = |p: &McpMacroRegime| {
        serde_json::to_string(p).is_ok_and(|s| s.len() <= MAX_SUMMARY_PAYLOAD_BYTES)
    };
    if fits(payload) {
        return;
    }
    while !payload.macro_headlines.is_empty() && !fits(payload) {
        payload.macro_headlines.pop();
    }
    if payload.macro_headlines.is_empty() && !fits(payload) {
        payload.trust_boundary = None;
    }
    while !payload.cot_positioning.is_empty() && !fits(payload) {
        payload.cot_positioning.pop();
    }
    while payload
        .odds
        .as_ref()
        .is_some_and(|odds| !odds.contracts.is_empty())
        && !fits(payload)
    {
        if let Some(odds) = payload.odds.as_mut() {
            odds.contracts.pop();
        }
    }
    while payload
        .odds
        .as_ref()
        .is_some_and(|odds| !odds.cross_venue_markets.is_empty())
        && !fits(payload)
    {
        if let Some(odds) = payload.odds.as_mut() {
            odds.cross_venue_markets.pop();
        }
    }
    while payload
        .odds
        .as_ref()
        .is_some_and(|odds| odds.implied_fed_path.len() > 2)
        && !fits(payload)
    {
        if let Some(odds) = payload.odds.as_mut() {
            odds.implied_fed_path.pop();
        }
    }
    while !payload.upcoming_catalysts.is_empty() && !fits(payload) {
        payload.upcoming_catalysts.pop();
    }
    while !payload.cot_structural_caveats.is_empty() && !fits(payload) {
        payload.cot_structural_caveats.pop();
    }
    if !fits(payload) {
        payload.historical_diff = None;
    }
    while payload.fred_series.len() > 4 && !fits(payload) {
        payload.fred_series.pop();
    }
    while !payload.cap_reasons.is_empty() && !fits(payload) {
        payload.cap_reasons.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::AppConfig, db::Db, sources::SourceClients};

    #[test]
    fn tool_surface_has_five_tools_strict_annotations_and_budget() {
        let tools = list_tools_for_test();
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
        assert_eq!(
            names,
            [
                "get_dossier",
                "get_filing_diff",
                "get_macro_regime",
                "scan_watchlist",
                "sync_ticker",
            ]
        );
        assert!(tools.len() <= 5);

        let list_payload = serde_json::to_string(&serde_json::json!({ "tools": &tools })).unwrap();
        assert!(
            list_payload.len() < 6_000,
            "tools/list payload {} bytes exceeds 6,000 byte cap",
            list_payload.len()
        );

        for t in &tools {
            let ann = t
                .annotations
                .as_ref()
                .unwrap_or_else(|| panic!("tool {} missing annotations", t.name));
            assert_eq!(ann.destructive_hint, Some(false), "{}", t.name);
            assert_eq!(ann.idempotent_hint, Some(true), "{}", t.name);
            if t.name == "sync_ticker" {
                assert_eq!(ann.read_only_hint, Some(false), "sync_ticker");
                assert_eq!(ann.open_world_hint, Some(true), "sync_ticker");
            } else {
                assert_eq!(ann.read_only_hint, Some(true), "{}", t.name);
                assert_eq!(ann.open_world_hint, Some(false), "{}", t.name);
            }
        }
    }

    #[tokio::test]
    async fn offline_read_tools_gate_missing_cache_and_validate_args() {
        let db = Db::open_in_memory().await.unwrap();
        let config = AppConfig::default();
        let clients = SourceClients::new(&config).unwrap();
        let svc = CvcService::from_parts(config, db, clients);

        // Missing watchlist cache -> isError: true with recovery hint
        let scan_err = invoke_scan_watchlist_for_test(svc.clone(), "flag_count", 25, None).await;
        assert_eq!(scan_err.is_error, Some(true));
        let scan_msg = &scan_err.content[0].as_text().unwrap().text;
        assert!(scan_msg.contains("sync_ticker"), "{scan_msg}");
        assert!(scan_msg.contains("allow_stale=true"), "{scan_msg}");

        // allow_stale=true returns empty watchlist with is_stale: true
        let scan_ok =
            invoke_scan_watchlist_for_test(svc.clone(), "flag_count", 25, Some(true)).await;
        assert_eq!(scan_ok.is_error, Some(false));
        let scan_val: Value =
            serde_json::from_str(&scan_ok.content[0].as_text().unwrap().text).unwrap();
        assert_eq!(scan_val["is_stale"], true);
        assert_eq!(scan_val["rows"]["rows"], json!([]));

        // Invalid sort_by returns isError: true
        let bad_sort = invoke_scan_watchlist_for_test(svc.clone(), "bogus", 10, Some(true)).await;
        assert_eq!(bad_sort.is_error, Some(true));
        assert!(
            bad_sort.content[0]
                .as_text()
                .unwrap()
                .text
                .contains("unsupported sort_by")
        );

        // Missing ticker dossier -> isError: true with sync_ticker recovery hint
        let dos_err = invoke_get_dossier_for_test(svc.clone(), "AAPL", None, Some(false)).await;
        assert_eq!(dos_err.is_error, Some(true));
        let dos_msg = &dos_err.content[0].as_text().unwrap().text;
        assert!(dos_msg.contains("sync_ticker(ticker='AAPL')"), "{dos_msg}");
        assert!(dos_msg.contains("allow_stale=true"), "{dos_msg}");

        // Invalid macro diff/section -> isError: true
        let bad_diff =
            invoke_get_macro_regime_for_test(svc.clone(), None, Some("14d"), Some(true)).await;
        assert_eq!(bad_diff.is_error, Some(true));
        assert!(
            bad_diff.content[0]
                .as_text()
                .unwrap()
                .text
                .contains("unsupported diff")
        );

        let bad_sec =
            invoke_get_macro_regime_for_test(svc, Some("invalid"), None, Some(true)).await;
        assert_eq!(bad_sec.is_error, Some(true));
        assert!(
            bad_sec.content[0]
                .as_text()
                .unwrap()
                .text
                .contains("unsupported section")
        );
    }
}
