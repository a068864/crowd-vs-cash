use std::collections::{BTreeMap, BTreeSet, HashSet};

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::db::repo::{
    AnalystRecommendationRecord, CftcCotRecord, DailyMetricRow, EarningsRecord,
    InsiderSyncMetaRecord, InsiderTxRecord, MarketQuoteRecord, SecXbrlQuarterRecord,
};

pub const WIKI_MIN_SAMPLE_DAYS: usize = 30;
pub const GDELT_MIN_SAMPLE_DAYS: usize = 20;
pub const FINRA_MIN_SAMPLE_DAYS: usize = 20;
pub const CFTC_MIN_SAMPLE_WEEKS: usize = 26;
pub const ANALYST_MIN_COUNT: i64 = 5;
pub const PREDICTION_MIN_LIQUIDITY_USD: f64 = 10_000.0;
pub const PREDICTION_MAX_SPREAD_PP: f64 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Deterministic data-hygiene status for a metric section: ok (passes sample and validity guards), thin (insufficient sample depth; percentiles nulled), missing (no data or not applicable), or suspect (artifact detected such as unverified Wikipedia slug or IPO liquidity window).")]
pub enum MetricStatus {
    Ok,
    Thin,
    Missing,
    Suspect,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Token-efficient columnar table for homogeneous arrays; each row aligns positionally with `columns`.")]
pub struct CompactTable {
    #[schemars(description = "Ordered column names for each row in `rows`.")]
    pub columns: Vec<String>,
    #[schemars(description = "Data rows aligned positionally with `columns`.")]
    pub rows: Vec<Vec<Value>>,
}

impl CompactTable {
    pub fn new(columns: &[&str], rows: Vec<Vec<Value>>) -> Self {
        Self {
            columns: columns.iter().map(|s| (*s).to_string()).collect(),
            rows,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Deterministic spike-context classification for Wikipedia pageview surges.")]
pub enum WikiSpikeContext {
    Normal,
    ConfirmedFinancial,
    UnconfirmedCulturalOrBrand,
    ObituaryOrBiography,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "90-day English Wikipedia daily user pageviews attention summary with slug verification, cultural/obituary spike filter, and 30-day sample guard.")]
pub struct WikiStats {
    #[schemars(description = "Hygiene status: ok, thin (<30 sample days), missing (no data), or suspect (unverified/redirect/broken/non-company slug).")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok or spike flag was suppressed.")]
    pub reason: Option<String>,
    #[schemars(description = "Latest ISO date (YYYY-MM-DD) of Wikipedia pageview data.")]
    pub as_of: Option<String>,
    #[schemars(description = "Configured English Wikipedia article slug.")]
    pub slug: Option<String>,
    #[schemars(description = "True when the Wikipedia slug passes deterministic sanity checks (no percent-encoding, non-generic, matches ticker/name, non-zero baseline views).")]
    pub slug_verified: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Deterministic spike context after MediaWiki category/revision audit and financial co-movement gating.")]
    pub spike_context: Option<WikiSpikeContext>,
    #[schemars(description = "Trailing 7-day arithmetic mean of daily Wikipedia user views (views/day).")]
    pub avg_7d_views_per_day: Option<f64>,
    #[schemars(description = "90-day empirical median of daily Wikipedia user views (views/day).")]
    pub median_90d_views_per_day: Option<f64>,
    #[schemars(description = "Ratio of trailing 7-day average views to 90-day median views (dimensionless multiplier).")]
    pub ratio_7d_to_90d_median: Option<f64>,
    #[schemars(description = "Empirical 90-day mid-rank percentile (0..100 scale) of trailing 7-day average views; null when sample_days < 30 or slug_verified is false.")]
    pub percentile_90d: Option<f64>,
    #[schemars(description = "Number of daily Wikipedia observations in the 90-day window.")]
    pub sample_days: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "90-day GDELT global media coverage share and average tone summary with 20-day sample guard.")]
pub struct GdeltStats {
    #[schemars(description = "Hygiene status: ok, thin (<20 sample days), or missing (no GDELT timeline data).")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[schemars(description = "Latest ISO date (YYYY-MM-DD) of GDELT daily timeline data.")]
    pub as_of: Option<String>,
    #[schemars(description = "Trailing 7-day average GDELT article tone (GDELT tone scale; negative = bearish/negative, positive = upbeat).")]
    pub avg_7d_tone: Option<f64>,
    #[schemars(description = "Empirical 90-day mid-rank percentile (0..100 scale) of trailing 7-day tone; null when sample_days < 20.")]
    pub tone_percentile_90d: Option<f64>,
    #[schemars(description = "Trailing 7-day average share of global GDELT coverage volume (%).")]
    pub avg_7d_vol_share_pct: Option<f64>,
    #[schemars(description = "Empirical 90-day mid-rank percentile (0..100 scale) of trailing 7-day coverage share; null when sample_days < 20.")]
    pub vol_percentile_90d: Option<f64>,
    #[schemars(description = "Number of daily GDELT observations in the 90-day window.")]
    pub sample_days: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "90-day FINRA Reg SHO consolidated off-exchange daily short-sale volume summary with 20-day sample guard.")]
pub struct FinraShortStats {
    #[schemars(description = "Hygiene status: ok, thin (<20 trading days), or missing (no FINRA rows).")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[schemars(description = "Latest ISO trade date (YYYY-MM-DD) reported by FINRA Reg SHO.")]
    pub as_of: Option<String>,
    #[schemars(description = "Trailing 10-trading-day mean daily short-sale volume share of total volume (0..100%).")]
    pub avg_10d_short_pct: Option<f64>,
    #[schemars(description = "90-day empirical median daily short-sale volume share of total volume (0..100%).")]
    pub median_90d_short_pct: Option<f64>,
    #[schemars(description = "Latest single trading day short-sale volume share (latest_short_vol_shares / latest_total_vol_shares * 100, 0..100%).")]
    pub latest_short_pct: Option<f64>,
    #[schemars(description = "Divergence between latest single-day short % and trailing 10-day average short % (percentage points).")]
    pub latest_vs_10d_avg_pp: Option<f64>,
    #[schemars(description = "Latest trading day consolidated off-exchange short volume (shares).")]
    pub latest_short_vol_shares: Option<f64>,
    #[schemars(description = "Latest trading day consolidated off-exchange total volume (shares).")]
    pub latest_total_vol_shares: Option<f64>,
    #[schemars(description = "Empirical 90-day mid-rank percentile (0..100 scale) of trailing 10-day average short %; null when sample_days < 20.")]
    pub percentile_90d: Option<f64>,
    #[schemars(description = "Number of FINRA Reg SHO trading days in the 90-day window.")]
    pub sample_days: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Pre-aggregated SEC Form 4 open-market transaction bucket over the 90-day window.")]
pub struct InsiderBucket {
    #[schemars(description = "Number of open-market Form 4 transaction lines in this bucket.")]
    pub tx_count: usize,
    #[schemars(description = "Aggregate dollar value of transactions in this bucket (USD).")]
    pub total_usd: f64,
    #[schemars(description = "Number of distinct reporting insiders in this bucket.")]
    pub distinct_insiders: usize,
    #[schemars(description = "Number of non-overlapping 14-calendar-day clusters involving at least 2 distinct insiders in this bucket.")]
    pub cluster_count_14d: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Summary of outside 10%-owner-only open-market Form 4 transactions separated from corporate officer/director buckets.")]
pub struct TenPctOwnerSummary {
    #[schemars(description = "Aggregate 90-day open-market purchases by non-officer/non-director 10% owners (USD).")]
    pub buys_usd: f64,
    #[schemars(description = "Aggregate 90-day open-market sales by non-officer/non-director 10% owners (USD).")]
    pub sells_usd: f64,
    #[schemars(description = "Count of distinct outside 10%-owner entities trading in the 90-day window.")]
    pub distinct_owners: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "90-day SEC EDGAR Form 4 issuer-verified open-market insider positioning pre-aggregated into corporate discretionary buys, 10b5-1 plan sales, other sales, and separated outside 10%-owner activity.")]
pub struct InsiderStats {
    #[schemars(description = "Hygiene status: ok, thin (truncated by fetch cap), missing (ETF or unresolved CIK), or suspect (sales concentrated in thin post-IPO window).")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok or when no open-market Form 4 trades occurred.")]
    pub reason: Option<String>,
    #[schemars(description = "Latest ISO trade date (YYYY-MM-DD) among cached Form 4 open-market transactions, if any.")]
    pub as_of: Option<String>,
    #[schemars(description = "Lookback window in calendar days (90).")]
    pub window_days: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Categorical hygiene flag ('issuer_cik_verified', 'fetch_cap_truncated', 'post_ipo_window').")]
    pub confidence_flag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Count of Form 4 XML filings skipped because `<issuerCik>` did not match this issuer (e.g., holding-company portfolio trades).")]
    pub skipped_non_issuer_filings: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "True if the Form 4 XML fetch cap was reached before exhausting the 90-day window.")]
    pub truncated_by_fetch_cap: Option<bool>,
    #[schemars(description = "Corporate officer/director discretionary open-market purchases (code P, is_10b5_1=false).")]
    pub discretionary_buys: InsiderBucket,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Pre-scheduled 10b5-1 open-market purchases (code P, is_10b5_1=true); omitted when empty.")]
    pub plan_10b5_1_buys: Option<InsiderBucket>,
    #[schemars(description = "Corporate officer/director pre-scheduled Rule 10b5-1 plan open-market sales (code S, is_10b5_1=true).")]
    pub plan_10b5_1_sells: InsiderBucket,
    #[schemars(description = "Corporate officer/director other (non-10b5-1 / discretionary) open-market sales (code S, is_10b5_1=false).")]
    pub other_sells: InsiderBucket,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Separated summary of outside 10%-owner-only open-market Form 4 trades (excluded from officer/director cluster flags); omitted when empty.")]
    pub ten_pct_owner_summary: Option<TenPctOwnerSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Compact table of up to 5 notable corporate Form 4 rows prioritizing discretionary buys, then distinct-insider non-10b5-1 sales, then largest 10b5-1 sales.")]
    pub notable_rows: Option<CompactTable>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Normalized linked prediction-market contract snapshot using a 0..100% probability scale and percentage-point deltas.")]
pub struct LinkedMarketStats {
    #[schemars(description = "Prediction market venue ('polymarket' or 'kalshi').")]
    pub venue: String,
    #[schemars(description = "Venue-native contract identifier or CLOB token ID.")]
    pub external_id: String,
    #[schemars(description = "Human-readable prediction contract question or title.")]
    pub title: String,
    #[schemars(description = "Directional relation of a YES resolution to the ticker ('bullish', 'bearish', or 'macro').")]
    pub relation: String,
    #[schemars(description = "Current implied YES probability (0..100%).")]
    pub yes_prob_pct: Option<f64>,
    #[schemars(description = "24-hour change in YES probability (percentage points).")]
    pub delta_24h_pp: Option<f64>,
    #[schemars(description = "7-day change in YES probability (percentage points).")]
    pub delta_7d_pp: Option<f64>,
    #[schemars(description = "14-day change in YES probability (percentage points).")]
    pub delta_14d_pp: Option<f64>,
    #[schemars(description = "Reported contract volume (USD).")]
    pub volume_usd: Option<f64>,
    #[schemars(description = "Current bid-ask spread (percentage points).")]
    pub spread_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "ISO-8601 UTC timestamp when this market quote was captured.")]
    pub as_of_utc: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Linked Polymarket and Kalshi real-money prediction-market positioning summary.")]
pub struct PredictionMarketsStats {
    #[schemars(description = "Hygiene status: ok, thin (all linked contracts have <$10k volume, >10pp spread, or missing quote), or missing (no contracts linked).")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[schemars(description = "ISO-8601 UTC timestamp of the latest prediction-market quote, if any.")]
    pub as_of: Option<String>,
    #[schemars(description = "Count of active linked prediction-market contracts.")]
    pub linked_count: usize,
    #[schemars(description = "Largest absolute 7-day YES probability move across linked contracts (percentage points).")]
    pub max_abs_delta_7d_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Compact table of linked contracts; omitted when linked_count is 0.")]
    pub contracts: Option<CompactTable>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Latest cached market price quote.")]
pub struct MarketQuoteStats {
    #[schemars(description = "Hygiene status: ok or missing.")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[schemars(description = "ISO-8601 UTC timestamp of the market quote.")]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Quote provider identifier (e.g. 'finnhub').")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Last traded price (USD).")]
    pub price_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Session price change vs. previous close (USD).")]
    pub change_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Session percentage price change vs. previous close (%).")]
    pub change_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Session intraday high price (USD).")]
    pub high_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Session intraday low price (USD).")]
    pub low_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Session opening price (USD).")]
    pub open_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Previous trading session closing price (USD).")]
    pub prev_close_usd: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Sell-side Wall Street recommendation consensus (professional consensus, not skin-in-the-game).")]
pub struct AnalystRatingStats {
    #[schemars(description = "Hygiene status: ok, thin (<5 analysts), or missing.")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[schemars(description = "Latest ISO month/date (YYYY-MM-DD) of sell-side recommendation distribution.")]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Number of Strong Buy recommendations.")]
    pub strong_buy: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Number of Buy recommendations.")]
    pub buy: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Number of Hold recommendations.")]
    pub hold: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Number of Sell recommendations.")]
    pub sell: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Number of Strong Sell recommendations.")]
    pub strong_sell: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Total covering sell-side analysts.")]
    pub total_analysts: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Share of covering analysts rating Strong Buy or Buy (0..100%).")]
    pub buy_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Share of covering analysts rating Sell or Strong Sell (0..100%).")]
    pub sell_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Month-over-month change in buy_pct (percentage points).")]
    pub buy_pct_delta_1m_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Number of monthly consensus snapshots stored.")]
    pub history_months: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Next scheduled earnings release date and consensus estimates.")]
pub struct UpcomingEarningsSummary {
    #[schemars(description = "Scheduled ISO release date (YYYY-MM-DD).")]
    pub date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Release session timing ('bmo', 'amc', or 'dmh').")]
    pub hour: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Fiscal quarter number (1..4).")]
    pub quarter: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Fiscal year.")]
    pub year: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Consensus EPS estimate (USD/share).")]
    pub eps_estimate_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Consensus revenue estimate (USD).")]
    pub revenue_estimate_usd: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Upcoming earnings expectations and recent quarterly EPS surprise track record.")]
pub struct EarningsStats {
    #[schemars(description = "Hygiene status: ok or missing.")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[schemars(description = "ISO date (YYYY-MM-DD) when cached earnings expectations/surprises were last updated.")]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Next upcoming scheduled earnings release and consensus estimates.")]
    pub upcoming: Option<UpcomingEarningsSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Count of EPS beats across the last up to 4 reported quarters.")]
    pub beats_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Count of EPS misses across the last up to 4 reported quarters.")]
    pub misses_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Compact table of up to 4 recent EPS surprises.")]
    pub recent_surprises: Option<CompactTable>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Primary SEC EDGAR XBRL reported GAAP/IFRS quarterly and annual revenue and diluted EPS actuals.")]
pub struct SecFundamentalsStats {
    #[schemars(description = "Hygiene status: ok or missing.")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[schemars(description = "ISO period-end date (YYYY-MM-DD) of the most recent reported quarterly filing.")]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Most recent reported single-quarter GAAP/IFRS revenue (USD).")]
    pub latest_quarterly_revenue_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Most recent reported single-quarter GAAP/IFRS diluted EPS (USD/share).")]
    pub latest_quarterly_eps_diluted_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Year-over-year single-quarter revenue growth vs. same fiscal quarter one year prior (%).")]
    pub yoy_revenue_growth_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Compact table of up to 4 recent quarterly periods plus latest annual 10-K/20-F period.")]
    pub recent_periods: Option<CompactTable>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Recent material SEC EDGAR filings (8-K decoded item codes, SC 13D/13G, 10-Q/10-K).")]
pub struct RecentFilingsStats {
    #[schemars(description = "Hygiene status: ok or missing.")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[schemars(description = "ISO filing date (YYYY-MM-DD) of the most recent material SEC filing.")]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Compact table of recent material SEC filings (`date`, `summary`).")]
    pub items: Option<CompactTable>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "CFTC Commitments of Traders Legacy Combined speculative (non-commercial) futures positioning with 26-week sample guard.")]
pub struct CftcCotStats {
    #[schemars(description = "Hygiene status: ok, thin (<26 weekly reports), or missing.")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[schemars(description = "Latest ISO CFTC report date (YYYY-MM-DD).")]
    pub as_of: Option<String>,
    #[schemars(description = "CFTC contract market code (e.g. '13874A' for E-mini S&P 500).")]
    pub contract_code: String,
    #[schemars(description = "CFTC contract market name.")]
    pub market_name: String,
    #[schemars(description = "Total reportable futures+options open interest (contracts).")]
    pub open_interest_contracts: Option<f64>,
    #[schemars(description = "Non-commercial (speculative) long positioning (contracts).")]
    pub noncomm_long_contracts: Option<f64>,
    #[schemars(description = "Non-commercial (speculative) short positioning (contracts).")]
    pub noncomm_short_contracts: Option<f64>,
    #[schemars(description = "Non-commercial (speculative) net positioning: long minus short (contracts).")]
    pub noncomm_net_contracts: Option<f64>,
    #[schemars(description = "Non-commercial net position as a percentage of total open interest (-100..100%).")]
    pub noncomm_net_pct_oi: Option<f64>,
    #[schemars(description = "4-week change in non-commercial net contracts (contracts).")]
    pub noncomm_net_4w_change_contracts: Option<f64>,
    #[schemars(description = "Empirical 52-week mid-rank percentile (0..100 scale) of noncomm_net_pct_oi; null when sample_weeks < 26.")]
    pub percentile_52w: Option<f64>,
    #[schemars(description = "Number of weekly CFTC COT reports in the lookback window.")]
    pub sample_weeks: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DossierSnapshot {
    pub scanned_at_utc: String,
    pub empirical_flags: Vec<String>,
    pub quote_price_usd: Option<f64>,
    pub wiki_percentile_90d: Option<f64>,
    pub wiki_ratio_7d_to_90d_median: Option<f64>,
    pub gdelt_vol_percentile_90d: Option<f64>,
    pub gdelt_tone_percentile_90d: Option<f64>,
    pub finra_short_percentile_90d: Option<f64>,
    pub finra_short_10d_avg_pct: Option<f64>,
    pub insider_discretionary_buys_usd: Option<f64>,
    pub insider_discretionary_buyers: Option<usize>,
    pub insider_other_sells_usd: Option<f64>,
    pub insider_plan_10b5_1_sells_usd: Option<f64>,
    pub analyst_buy_pct: Option<f64>,
    pub cftc_cot_percentile_52w: Option<f64>,
    #[serde(default)]
    pub news_velocity_pctl_90d: Option<f64>,
    #[serde(default)]
    pub pe_ttm: Option<f64>,
    #[serde(default)]
    pub fcf_yield_pct: Option<f64>,
    #[serde(default)]
    pub retail_chatter_rank: Option<i64>,
    pub linked_market_yes_prob_pct: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Deterministic longitudinal diff comparing the current dossier against the previous snapshot stored in local SQLite.")]
pub struct ScanChanges {
    #[schemars(description = "ISO-8601 UTC timestamp of the prior snapshot used as the comparison baseline.")]
    pub previous_scan_utc: String,
    #[schemars(description = "True when no flags, numeric metrics, or linked prediction-market probabilities changed since the previous scan.")]
    pub unchanged: bool,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    #[schemars(description = "Empirical flags newly triggered since the previous scan.")]
    pub flags_added: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    #[schemars(description = "Empirical flags that cleared since the previous scan.")]
    pub flags_removed: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty", default)]
    #[schemars(description = "Non-zero scalar metric deltas (current minus previous) keyed by metric name with unit suffix.")]
    pub metric_deltas: BTreeMap<String, f64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty", default)]
    #[schemars(description = "Non-zero linked prediction-market YES probability shifts in percentage points keyed by 'venue:external_id'.")]
    pub market_odds_deltas_pp: BTreeMap<String, f64>,
}

/// Computes empirical median of a non-empty slice of finite f64 values.
pub fn median(values: &[f64]) -> Option<f64> {
    let mut clean: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if clean.is_empty() {
        return None;
    }
    clean.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = clean.len();
    if n % 2 == 1 {
        Some(clean[n / 2])
    } else {
        Some((clean[n / 2 - 1] + clean[n / 2]) / 2.0)
    }
}

/// Computes empirical percentile rank (`0.0..=100.0`) of `target` within `series`
/// using the mid-rank formula: `(count_less + 0.5 * count_equal) / n * 100`.
pub fn empirical_percentile(series: &[f64], target: f64) -> Option<f64> {
    let clean: Vec<f64> = series.iter().copied().filter(|v| v.is_finite()).collect();
    if clean.is_empty() || !target.is_finite() {
        return None;
    }
    let mut less = 0usize;
    let mut equal = 0usize;
    for v in &clean {
        if *v < target {
            less += 1;
        } else if (*v - target).abs() <= 1e-12 {
            equal += 1;
        }
    }
    let rank = (less as f64 + 0.5 * equal as f64) / (clean.len() as f64) * 100.0;
    Some(round2(rank.clamp(0.0, 100.0)))
}

pub fn mean(values: &[f64]) -> Option<f64> {
    let clean: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if clean.is_empty() {
        return None;
    }
    Some(clean.iter().sum::<f64>() / clean.len() as f64)
}

/// Deterministic sanity verification for a ticker's Wikipedia article slug.
/// Catches percent-encoding bugs, generic fallbacks, near-zero legal-entity redirects,
/// and slug-to-company token mismatches without requiring extra API calls.
pub fn verify_wiki_slug(
    slug: Option<&str>,
    symbol: &str,
    name: &str,
    is_macro_etf: bool,
    median_90d_views: f64,
    avg_7d_views: f64,
) -> (bool, Option<String>) {
    let Some(raw) = slug.map(str::trim).filter(|s| !s.is_empty()) else {
        return (false, Some("no Wikipedia slug configured".to_string()));
    };

    if raw.contains('%') {
        return (
            false,
            Some(format!(
                "slug '{raw}' contains percent-encoding artifact; override via manage_watchlist --wiki-slug"
            )),
        );
    }

    let low = raw.to_lowercase();
    let generic_fallbacks = [
        "stock_market",
        "exchange-traded_fund",
        "public_company",
        "corporation",
        "stock",
    ];
    if generic_fallbacks.contains(&low.as_str()) {
        return (
            false,
            Some(format!(
                "generic fallback slug '{raw}' does not represent {symbol}; override via manage_watchlist --wiki-slug"
            )),
        );
    }

    if median_90d_views < 5.0 && avg_7d_views < 10.0 {
        return (
            false,
            Some(format!(
                "near-zero pageviews (median {}/day, 7d avg {}/day) suggest redirect or wrong article for slug '{raw}'; override via manage_watchlist --wiki-slug",
                round2(median_90d_views),
                round2(avg_7d_views)
            )),
        );
    }

    let has_legal_clutter = raw.contains(',')
        || low.ends_with("_pbc")
        || low.ends_with("_llc")
        || low.ends_with("_lp")
        || low.ends_with("_nv")
        || low.ends_with("_plc");
    if has_legal_clutter && median_90d_views < 50.0 {
        return (
            false,
            Some(format!(
                "legal-entity slug '{raw}' with low traffic (median {}/day) suggests redirect; override via manage_watchlist --wiki-slug",
                round2(median_90d_views)
            )),
        );
    }

    // Token overlap check against symbol, cleaned name, and known ETF topic
    let slug_tokens = normalized_match_tokens(raw);
    let mut expected_text = format!("{symbol} {name}");
    if is_macro_etf
        && let Some(topic) = known_etf_topic_alias(symbol)
    {
        expected_text.push(' ');
        expected_text.push_str(topic);
    }
    let expected_tokens = normalized_match_tokens(&expected_text);
    if !slug_tokens.is_empty() && !expected_tokens.is_empty() {
        let overlap = slug_tokens.iter().any(|st| {
            expected_tokens
                .iter()
                .any(|et| st == et || (st.len() >= 4 && et.contains(st.as_str())) || (et.len() >= 4 && st.contains(et.as_str())))
        });
        if !overlap {
            return (
                false,
                Some(format!(
                    "slug '{raw}' tokens do not match ticker '{symbol}' / '{name}'; override via manage_watchlist --wiki-slug"
                )),
            );
        }
    }

    (true, None)
}

fn known_etf_topic_alias(symbol: &str) -> Option<&'static str> {
    match symbol.trim().to_uppercase().as_str() {
        "SPY" | "VOO" | "VTI" => Some("S&P 500 SP500"),
        "QQQ" => Some("Nasdaq 100"),
        "IWM" => Some("Russell 2000"),
        "DIA" => Some("Dow Jones Industrial Average"),
        "TLT" | "IEF" | "SHY" => Some("United States Treasury security bond"),
        "GLD" => Some("Gold"),
        "SLV" => Some("Silver"),
        "USO" => Some("Petroleum oil crude"),
        "UNG" => Some("Natural gas"),
        "HYG" | "JNK" => Some("High-yield debt junk bond"),
        "LQD" => Some("Corporate bond"),
        "IBIT" => Some("Bitcoin"),
        "SMH" | "SOXX" => Some("Semiconductor"),
        _ => None,
    }
}

fn normalized_match_tokens(text: &str) -> Vec<String> {
    const STOP: &[&str] = &[
        "the", "of", "and", "for", "inc", "corp", "corporation", "incorporated", "ltd", "plc",
        "llc", "pbc", "co", "company", "holdings", "group", "etf", "fund", "trust", "ishares",
        "spdr", "vanguard", "invesco", "select", "sector", "united", "states", "american",
    ];
    text.replace(['_', '&'], " ")
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|tok| tok.len() >= 2 && !STOP.contains(tok))
        .map(|s| s.to_string())
        .collect()
}

pub fn compute_wiki_stats(
    rows: &[DailyMetricRow],
    slug: Option<String>,
    symbol: &str,
    name: &str,
    is_macro_etf: bool,
) -> WikiStats {
    let series: Vec<(&str, f64)> = rows
        .iter()
        .filter_map(|r| r.wiki_views.map(|v| (r.trade_date.as_str(), v as f64)))
        .collect();
    if series.is_empty() {
        return WikiStats {
            status: MetricStatus::Missing,
            reason: Some("no Wikipedia pageviews cached".to_string()),
            as_of: None,
            slug,
            slug_verified: false,
            spike_context: None,
            avg_7d_views_per_day: None,
            median_90d_views_per_day: None,
            ratio_7d_to_90d_median: None,
            percentile_90d: None,
            sample_days: 0,
        };
    }

    let vals: Vec<f64> = series.iter().map(|(_, v)| *v).collect();
    let tail_n = vals.len().min(7);
    let latest_7d_avg = mean(&vals[vals.len() - tail_n..]).unwrap_or(0.0);
    let baseline_90d_median = median(&vals).unwrap_or(0.0);
    let ratio = if baseline_90d_median > 0.0 {
        Some(round2(latest_7d_avg / baseline_90d_median))
    } else {
        None
    };

    let (slug_verified, slug_reason) = verify_wiki_slug(
        slug.as_deref(),
        symbol,
        name,
        is_macro_etf,
        baseline_90d_median,
        latest_7d_avg,
    );

    let sample_days = vals.len();
    let (status, reason) = if !slug_verified {
        (MetricStatus::Suspect, slug_reason)
    } else if sample_days < WIKI_MIN_SAMPLE_DAYS {
        (
            MetricStatus::Thin,
            Some(format!(
                "sample_days ({sample_days}) below {WIKI_MIN_SAMPLE_DAYS}-day guard"
            )),
        )
    } else {
        (MetricStatus::Ok, None)
    };

    let percentile_90d = if status == MetricStatus::Ok {
        empirical_percentile(&vals, latest_7d_avg)
    } else {
        None
    };

    WikiStats {
        status,
        reason,
        as_of: series.last().map(|(d, _)| (*d).to_string()),
        slug,
        slug_verified,
        spike_context: None,
        avg_7d_views_per_day: Some(round2(latest_7d_avg)),
        median_90d_views_per_day: Some(round2(baseline_90d_median)),
        ratio_7d_to_90d_median: ratio,
        percentile_90d,
        sample_days,
    }
}

pub fn compute_gdelt_stats(rows: &[DailyMetricRow]) -> GdeltStats {
    let tone_series: Vec<(&str, f64)> = rows
        .iter()
        .filter_map(|r| r.gdelt_tone.map(|v| (r.trade_date.as_str(), v)))
        .collect();
    let vol_series: Vec<(&str, f64)> = rows
        .iter()
        .filter_map(|r| r.gdelt_vol_share.map(|v| (r.trade_date.as_str(), v)))
        .collect();

    if tone_series.is_empty() && vol_series.is_empty() {
        return GdeltStats {
            status: MetricStatus::Missing,
            reason: Some("no GDELT timeline data (see source_errors)".to_string()),
            as_of: None,
            avg_7d_tone: None,
            tone_percentile_90d: None,
            avg_7d_vol_share_pct: None,
            vol_percentile_90d: None,
            sample_days: 0,
        };
    }

    let as_of = tone_series
        .last()
        .map(|(d, _)| (*d).to_string())
        .or_else(|| vol_series.last().map(|(d, _)| (*d).to_string()));

    let sample_days = tone_series.len().max(vol_series.len());
    let meets_guard = sample_days >= GDELT_MIN_SAMPLE_DAYS;
    let (status, reason) = if meets_guard {
        (MetricStatus::Ok, None)
    } else {
        (
            MetricStatus::Thin,
            Some(format!(
                "sample_days ({sample_days}) below {GDELT_MIN_SAMPLE_DAYS}-day guard"
            )),
        )
    };

    let (avg_7d_tone, tone_percentile_90d) = if !tone_series.is_empty() {
        let vals: Vec<f64> = tone_series.iter().map(|(_, v)| *v).collect();
        let tail_n = vals.len().min(7);
        let avg = mean(&vals[vals.len() - tail_n..]);
        let pct = if tone_series.len() >= GDELT_MIN_SAMPLE_DAYS {
            avg.and_then(|a| empirical_percentile(&vals, a))
        } else {
            None
        };
        (avg.map(round3), pct)
    } else {
        (None, None)
    };

    let (avg_7d_vol_share_pct, vol_percentile_90d) = if !vol_series.is_empty() {
        let vals: Vec<f64> = vol_series.iter().map(|(_, v)| *v).collect();
        let tail_n = vals.len().min(7);
        let avg = mean(&vals[vals.len() - tail_n..]);
        let pct = if vol_series.len() >= GDELT_MIN_SAMPLE_DAYS {
            avg.and_then(|a| empirical_percentile(&vals, a))
        } else {
            None
        };
        (avg.map(round4), pct)
    } else {
        (None, None)
    };

    GdeltStats {
        status,
        reason,
        as_of,
        avg_7d_tone,
        tone_percentile_90d,
        avg_7d_vol_share_pct,
        vol_percentile_90d,
        sample_days,
    }
}

pub fn compute_finra_short_stats(rows: &[DailyMetricRow]) -> FinraShortStats {
    let series: Vec<&DailyMetricRow> = rows
        .iter()
        .filter(|r| r.finra_short_ratio.is_some())
        .collect();
    if series.is_empty() {
        return FinraShortStats {
            status: MetricStatus::Missing,
            reason: Some("no FINRA Reg SHO short-volume rows cached".to_string()),
            as_of: None,
            avg_10d_short_pct: None,
            median_90d_short_pct: None,
            latest_short_pct: None,
            latest_vs_10d_avg_pp: None,
            latest_short_vol_shares: None,
            latest_total_vol_shares: None,
            percentile_90d: None,
            sample_days: 0,
        };
    }

    let ratios: Vec<f64> = series.iter().filter_map(|r| r.finra_short_ratio).collect();
    let tail_n = ratios.len().min(10);
    let avg_10d = mean(&ratios[ratios.len() - tail_n..]).unwrap_or(0.0);
    let med_90d = median(&ratios).unwrap_or(0.0);
    let Some(last) = series.last() else {
        return FinraShortStats {
            status: MetricStatus::Missing,
            reason: Some("no FINRA Reg SHO daily volume rows cached".to_string()),
            as_of: None,
            latest_short_pct: None,
            avg_10d_short_pct: None,
            median_90d_short_pct: None,
            latest_vs_10d_avg_pp: None,
            latest_short_vol_shares: None,
            latest_total_vol_shares: None,
            percentile_90d: None,
            sample_days: 0,
        };
    };

    let avg_10d_pct = round2(avg_10d * 100.0);
    let med_90d_pct = round2(med_90d * 100.0);
    let latest_short_pct = match (last.finra_short_vol, last.finra_total_vol) {
        (Some(sv), Some(tv)) if tv > 0.0 => Some(round2((sv / tv).clamp(0.0, 1.0) * 100.0)),
        _ => last.finra_short_ratio.map(|r| round2(r * 100.0)),
    };
    let latest_vs_10d_avg_pp = latest_short_pct.map(|lp| round2(lp - avg_10d_pct));

    let sample_days = ratios.len();
    let meets_guard = sample_days >= FINRA_MIN_SAMPLE_DAYS;
    let (status, reason) = if meets_guard {
        (MetricStatus::Ok, None)
    } else {
        (
            MetricStatus::Thin,
            Some(format!(
                "sample_days ({sample_days}) below {FINRA_MIN_SAMPLE_DAYS}-day guard"
            )),
        )
    };
    let percentile_90d = if meets_guard {
        empirical_percentile(&ratios, avg_10d)
    } else {
        None
    };

    FinraShortStats {
        status,
        reason,
        as_of: Some(last.trade_date.clone()),
        avg_10d_short_pct: Some(avg_10d_pct),
        median_90d_short_pct: Some(med_90d_pct),
        latest_short_pct,
        latest_vs_10d_avg_pp,
        latest_short_vol_shares: last.finra_short_vol.map(round2),
        latest_total_vol_shares: last.finra_total_vol.map(round2),
        percentile_90d,
        sample_days,
    }
}

/// Counts non-overlapping 14-calendar-day clusters involving `>= 2` distinct insiders.
pub fn count_14d_clusters(txs: &[&InsiderTxRecord]) -> usize {
    let mut dated: Vec<(i32, String)> = txs
        .iter()
        .filter_map(|t| {
            NaiveDate::parse_from_str(t.trade_date.trim(), "%Y-%m-%d")
                .ok()
                .map(|d| (d.num_days_from_ce(), t.insider_name.trim().to_uppercase()))
        })
        .collect();
    if dated.len() < 2 {
        return 0;
    }
    dated.sort_by_key(|(day, _)| *day);

    let mut clusters = 0usize;
    let mut win_end = dated[0].0;
    let mut insiders: HashSet<&str> = HashSet::new();
    insiders.insert(dated[0].1.as_str());

    for (day, name) in dated.iter().skip(1) {
        if *day - win_end <= 14 {
            win_end = *day;
            insiders.insert(name.as_str());
        } else {
            if insiders.len() >= 2 {
                clusters += 1;
            }
            win_end = *day;
            insiders.clear();
            insiders.insert(name.as_str());
        }
    }
    if insiders.len() >= 2 {
        clusters += 1;
    }
    clusters
}

fn build_insider_bucket(txs: &[&InsiderTxRecord]) -> InsiderBucket {
    let mut total_usd = 0.0f64;
    let mut names: HashSet<String> = HashSet::new();
    for t in txs {
        total_usd += t.usd_value;
        names.insert(t.insider_name.trim().to_uppercase());
    }
    InsiderBucket {
        tx_count: txs.len(),
        total_usd: round2(total_usd),
        distinct_insiders: names.len(),
        cluster_count_14d: count_14d_clusters(txs),
    }
}

pub fn compute_insider_stats(
    txs: &[InsiderTxRecord],
    is_macro_etf: bool,
    has_cik: bool,
    finra_sample_days: usize,
) -> InsiderStats {
    if is_macro_etf {
        return InsiderStats {
            status: MetricStatus::Missing,
            reason: Some("not applicable to macro ETFs".to_string()),
            as_of: None,
            window_days: 90,
            confidence_flag: None,
            skipped_non_issuer_filings: None,
            truncated_by_fetch_cap: None,
            discretionary_buys: InsiderBucket::default(),
            plan_10b5_1_buys: None,
            plan_10b5_1_sells: InsiderBucket::default(),
            other_sells: InsiderBucket::default(),
            ten_pct_owner_summary: None,
            notable_rows: None,
        };
    }

    if !has_cik && txs.is_empty() {
        return InsiderStats {
            status: MetricStatus::Missing,
            reason: Some("SEC CIK unresolved".to_string()),
            as_of: None,
            window_days: 90,
            confidence_flag: None,
            skipped_non_issuer_filings: None,
            truncated_by_fetch_cap: None,
            discretionary_buys: InsiderBucket::default(),
            plan_10b5_1_buys: None,
            plan_10b5_1_sells: InsiderBucket::default(),
            other_sells: InsiderBucket::default(),
            ten_pct_owner_summary: None,
            notable_rows: None,
        };
    }

    // Separate corporate officers/directors from outside 10%-owner-only blockholders
    let corp_txs: Vec<&InsiderTxRecord> = txs
        .iter()
        .filter(|t| t.is_corporate_insider || !t.is_ten_pct_owner)
        .collect();
    let ten_pct_only_txs: Vec<&InsiderTxRecord> = txs
        .iter()
        .filter(|t| !t.is_corporate_insider && t.is_ten_pct_owner)
        .collect();

    let ten_pct_owner_summary = if ten_pct_only_txs.is_empty() {
        None
    } else {
        let mut buys_usd = 0.0;
        let mut sells_usd = 0.0;
        let mut owners: HashSet<String> = HashSet::new();
        for t in &ten_pct_only_txs {
            owners.insert(t.insider_name.trim().to_uppercase());
            if t.tx_code == "P" {
                buys_usd += t.usd_value;
            } else if t.tx_code == "S" {
                sells_usd += t.usd_value;
            }
        }
        Some(TenPctOwnerSummary {
            buys_usd: round2(buys_usd),
            sells_usd: round2(sells_usd),
            distinct_owners: owners.len(),
        })
    };

    let disc_buys: Vec<&InsiderTxRecord> = corp_txs
        .iter()
        .copied()
        .filter(|t| t.tx_code == "P" && !t.is_10b5_1)
        .collect();
    let plan_buys: Vec<&InsiderTxRecord> = corp_txs
        .iter()
        .copied()
        .filter(|t| t.tx_code == "P" && t.is_10b5_1)
        .collect();
    let plan_sells: Vec<&InsiderTxRecord> = corp_txs
        .iter()
        .copied()
        .filter(|t| t.tx_code == "S" && t.is_10b5_1)
        .collect();
    let other_sells: Vec<&InsiderTxRecord> = corp_txs
        .iter()
        .copied()
        .filter(|t| t.tx_code == "S" && !t.is_10b5_1)
        .collect();

    let discretionary_buys = build_insider_bucket(&disc_buys);
    let plan_10b5_1_buys = if plan_buys.is_empty() {
        None
    } else {
        Some(build_insider_bucket(&plan_buys))
    };
    let plan_10b5_1_sells = build_insider_bucket(&plan_sells);
    let other_sells_bucket = build_insider_bucket(&other_sells);

    let mut notable: Vec<&InsiderTxRecord> = Vec::with_capacity(5);
    let mut picked_ids: HashSet<(&str, i64)> = HashSet::new();

    pick_notable_from_group(&disc_buys, 2, &mut notable, &mut picked_ids);
    pick_notable_from_group(&other_sells, 3, &mut notable, &mut picked_ids);
    if notable.len() < 5 {
        let rem = 5 - notable.len();
        pick_notable_from_group(&plan_sells, rem, &mut notable, &mut picked_ids);
    }
    if notable.len() < 5 && !plan_buys.is_empty() {
        let rem = 5 - notable.len();
        pick_notable_from_group(&plan_buys, rem, &mut notable, &mut picked_ids);
    }
    notable.truncate(5);

    let notable_rows = if notable.is_empty() {
        None
    } else {
        let rows = notable
            .into_iter()
            .map(|t| {
                let stake_chg_pct = compute_stake_change_pct(t);
                vec![
                    json!(t.trade_date),
                    json!(t.insider_name),
                    json!(t.insider_title),
                    json!(t.tx_code),
                    json!(round2(t.shares)),
                    json!(round2(t.price)),
                    json!(round2(t.usd_value)),
                    json!(stake_chg_pct),
                    json!(t.is_10b5_1),
                ]
            })
            .collect();
        Some(CompactTable::new(
            &[
                "trade_date",
                "insider",
                "title",
                "side",
                "shares",
                "price_usd",
                "value_usd",
                "stake_chg_pct",
                "is_10b5_1",
            ],
            rows,
        ))
    };

    let as_of = txs.iter().map(|t| t.trade_date.as_str()).max().map(String::from);

    let (status, reason, confidence_flag) = if corp_txs.is_empty() && ten_pct_only_txs.is_empty() {
        (
            MetricStatus::Ok,
            Some("no open-market Form 4 P/S trades in 90d".to_string()),
            Some("issuer_cik_verified".to_string()),
        )
    } else if corp_txs.is_empty() {
        (
            MetricStatus::Ok,
            Some("no corporate officer/director open-market Form 4 trades in 90d (outside 10%-owner trades separated)".to_string()),
            Some("issuer_cik_verified".to_string()),
        )
    } else if finra_sample_days > 0
        && finra_sample_days < FINRA_MIN_SAMPLE_DAYS
        && other_sells_bucket.tx_count > 0
    {
        (
            MetricStatus::Suspect,
            Some(
                "sales occurred during thin post-IPO trading window; may reflect offering liquidity"
                    .to_string(),
            ),
            Some("post_ipo_window".to_string()),
        )
    } else {
        (MetricStatus::Ok, None, Some("issuer_cik_verified".to_string()))
    };

    InsiderStats {
        status,
        reason,
        as_of,
        window_days: 90,
        confidence_flag,
        skipped_non_issuer_filings: None,
        truncated_by_fetch_cap: None,
        discretionary_buys,
        plan_10b5_1_buys,
        plan_10b5_1_sells,
        other_sells: other_sells_bucket,
        ten_pct_owner_summary,
        notable_rows,
    }
}

fn compute_stake_change_pct(t: &InsiderTxRecord) -> Option<f64> {
    let post = t.post_tx_shares?;
    if !post.is_finite() || post < 0.0 || t.shares <= 0.0 {
        return None;
    }
    if t.tx_code == "P" {
        let pre = post - t.shares;
        if pre > 1e-6 {
            Some(round2((t.shares / pre) * 100.0))
        } else if post > 0.0 {
            Some(100.0)
        } else {
            None
        }
    } else if t.tx_code == "S" {
        let pre = post + t.shares;
        if pre > 1e-6 {
            Some(round2(-(t.shares / pre) * 100.0))
        } else {
            None
        }
    } else {
        None
    }
}

/// Attaches Form 4 sync hygiene metadata (non-issuer skips and fetch-cap truncation) to `InsiderStats`.
pub fn apply_insider_sync_meta(insiders: &mut InsiderStats, meta: Option<&InsiderSyncMetaRecord>) {
    let Some(m) = meta else { return };
    if m.skipped_non_issuer_filings > 0 {
        insiders.skipped_non_issuer_filings = Some(m.skipped_non_issuer_filings);
    }
    if m.truncated_by_fetch_cap {
        insiders.truncated_by_fetch_cap = Some(true);
        insiders.confidence_flag = Some("fetch_cap_truncated".to_string());
        if insiders.status == MetricStatus::Ok {
            insiders.status = MetricStatus::Thin;
            insiders.reason = Some(format!(
                "Form 4 XML fetch cap reached after skipping {} non-issuer filings; 90-day coverage may be incomplete",
                m.skipped_non_issuer_filings
            ));
        }
    }
}

fn pick_notable_from_group<'a>(
    group: &[&'a InsiderTxRecord],
    limit: usize,
    out: &mut Vec<&'a InsiderTxRecord>,
    picked_ids: &mut HashSet<(&'a str, i64)>,
) {
    if group.is_empty() || limit == 0 {
        return;
    }
    let mut sorted: Vec<&'a InsiderTxRecord> = group.to_vec();
    sorted.sort_by(|a, b| {
        b.usd_value
            .partial_cmp(&a.usd_value)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.trade_date.cmp(&a.trade_date))
            .then_with(|| a.accession_no.cmp(&b.accession_no))
            .then_with(|| a.line_idx.cmp(&b.line_idx))
    });

    let mut added = 0usize;
    let mut seen_insiders: HashSet<String> = HashSet::new();
    // Pass 1: one largest row per distinct insider
    for t in &sorted {
        if added >= limit {
            break;
        }
        let key = (t.accession_no.as_str(), t.line_idx);
        let name = t.insider_name.trim().to_uppercase();
        if !picked_ids.contains(&key) && seen_insiders.insert(name) {
            picked_ids.insert(key);
            out.push(*t);
            added += 1;
        }
    }
    // Pass 2: backfill largest remaining rows within the group
    if added < limit {
        for t in &sorted {
            if added >= limit {
                break;
            }
            let key = (t.accession_no.as_str(), t.line_idx);
            if picked_ids.insert(key) {
                out.push(*t);
                added += 1;
            }
        }
    }
}

pub fn compute_prediction_markets_stats(markets: &[LinkedMarketStats]) -> PredictionMarketsStats {
    if markets.is_empty() {
        return PredictionMarketsStats {
            status: MetricStatus::Missing,
            reason: Some(
                "no prediction markets linked; call search_prediction_markets + link_prediction_market"
                    .to_string(),
            ),
            as_of: None,
            linked_count: 0,
            max_abs_delta_7d_pp: None,
            contracts: None,
        };
    }

    let as_of = markets
        .iter()
        .filter_map(|m| m.as_of_utc.as_deref())
        .max()
        .map(String::from);

    let max_abs_delta_7d_pp = markets
        .iter()
        .filter_map(|m| m.delta_7d_pp.map(f64::abs))
        .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
        .map(round2);

    let has_liquid_quote = markets.iter().any(|m| {
        let quoted = m.yes_prob_pct.is_some();
        let liquid = m
            .volume_usd
            .map(|v| v >= PREDICTION_MIN_LIQUIDITY_USD)
            .unwrap_or(true);
        let tight = m
            .spread_pp
            .map(|s| s <= PREDICTION_MAX_SPREAD_PP)
            .unwrap_or(true);
        quoted && liquid && tight
    });

    let (status, reason) = if has_liquid_quote {
        (MetricStatus::Ok, None)
    } else {
        (
            MetricStatus::Thin,
            Some(
                "linked contracts have thin liquidity (<$10k volume), wide spread (>10pp), or missing quotes"
                    .to_string(),
            ),
        )
    };

    let rows = markets
        .iter()
        .map(|m| {
            vec![
                json!(m.venue),
                json!(m.external_id),
                json!(m.title),
                json!(m.relation),
                json!(m.yes_prob_pct),
                json!(m.delta_24h_pp),
                json!(m.delta_7d_pp),
                json!(m.delta_14d_pp),
                json!(m.volume_usd),
                json!(m.spread_pp),
            ]
        })
        .collect();

    PredictionMarketsStats {
        status,
        reason,
        as_of,
        linked_count: markets.len(),
        max_abs_delta_7d_pp,
        contracts: Some(CompactTable::new(
            &[
                "venue",
                "external_id",
                "title",
                "relation",
                "yes_prob_pct",
                "delta_24h_pp",
                "delta_7d_pp",
                "delta_14d_pp",
                "volume_usd",
                "spread_pp",
            ],
            rows,
        )),
    }
}

/// Emits purely factual, non-parametric empirical flags from each source's own distribution.
/// Zero cross-signal weights or synthetic composite scores. Respects sample/hygiene guards.
pub fn compute_empirical_flags(
    wiki: &WikiStats,
    gdelt: &GdeltStats,
    finra: &FinraShortStats,
    insiders: &InsiderStats,
    prediction_markets: &PredictionMarketsStats,
) -> Vec<String> {
    let mut flags = Vec::new();

    if wiki.status == MetricStatus::Ok {
        let suppressed = matches!(
            wiki.spike_context,
            Some(
                WikiSpikeContext::ObituaryOrBiography
                    | WikiSpikeContext::UnconfirmedCulturalOrBrand
            )
        );
        if !suppressed
            && let Some(p) = wiki.percentile_90d
            && p >= 90.0
        {
            flags.push("wiki_attention_spike".to_string());
        }
    }

    if gdelt.status == MetricStatus::Ok {
        if let Some(vp) = gdelt.vol_percentile_90d
            && vp >= 90.0
        {
            flags.push("gdelt_coverage_spike".to_string());
        }
        if let Some(tp) = gdelt.tone_percentile_90d {
            if tp >= 90.0 {
                flags.push("gdelt_tone_top_decile".to_string());
            } else if tp <= 10.0 {
                flags.push("gdelt_tone_bottom_decile".to_string());
            }
        }
    }

    if finra.status == MetricStatus::Ok
        && let Some(p) = finra.percentile_90d
    {
        if p >= 90.0 {
            flags.push("finra_short_top_decile".to_string());
        } else if p <= 10.0 {
            flags.push("finra_short_bottom_decile".to_string());
        }
    }

    if insiders.status == MetricStatus::Ok {
        if insiders.discretionary_buys.distinct_insiders >= 2 {
            flags.push("insider_cluster_buying".to_string());
        }
        if insiders.other_sells.tx_count >= 3 && insiders.discretionary_buys.tx_count == 0 {
            flags.push("insider_heavy_selling".to_string());
        }
    }

    if prediction_markets.status == MetricStatus::Ok
        && let Some(d) = prediction_markets.max_abs_delta_7d_pp
        && d >= 10.0
    {
        flags.push("odds_sharp_move".to_string());
    }

    flags
}

/// Appends sample-guarded empirical flags for extended positioning/consensus sources
/// (sell-side recommendation consensus and CFTC speculative futures positioning).
pub fn append_extended_empirical_flags(
    flags: &mut Vec<String>,
    ratings: Option<&AnalystRatingStats>,
    cot: Option<&CftcCotStats>,
) {
    if let Some(r) = ratings
        && r.status == MetricStatus::Ok
        && let Some(buy_pct) = r.buy_pct
    {
        if buy_pct >= 85.0 {
            flags.push("analyst_crowded_buy".to_string());
        } else if buy_pct <= 25.0 {
            flags.push("analyst_crowded_sell_or_hold".to_string());
        }
    }

    if let Some(c) = cot
        && c.status == MetricStatus::Ok
        && let Some(p) = c.percentile_52w
    {
        if p >= 90.0 {
            flags.push("cftc_spec_net_top_decile".to_string());
        } else if p <= 10.0 {
            flags.push("cftc_spec_net_bottom_decile".to_string());
        }
    }
}

pub fn compute_quote_stats(rec: Option<&MarketQuoteRecord>) -> MarketQuoteStats {
    let Some(rec) = rec else {
        return MarketQuoteStats {
            status: MetricStatus::Missing,
            reason: Some("no cached market quote (configure FINNHUB_API_KEY)".to_string()),
            as_of: None,
            source: None,
            price_usd: None,
            change_usd: None,
            change_pct: None,
            high_usd: None,
            low_usd: None,
            open_usd: None,
            prev_close_usd: None,
        };
    };

    let as_of = rec
        .quote_ts
        .or(Some(rec.updated_at))
        .and_then(|ts| DateTime::from_timestamp(ts, 0))
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string());

    MarketQuoteStats {
        status: MetricStatus::Ok,
        reason: None,
        as_of,
        source: Some(rec.source.clone()),
        price_usd: Some(round2(rec.price)),
        change_usd: rec.change.map(round2),
        change_pct: rec.change_pct.map(round2),
        high_usd: rec.high.map(round2),
        low_usd: rec.low.map(round2),
        open_usd: rec.open.map(round2),
        prev_close_usd: rec.prev_close.map(round2),
    }
}

pub fn compute_analyst_rating_stats(rows: &[AnalystRecommendationRecord]) -> AnalystRatingStats {
    let Some(latest) = rows.first() else {
        return AnalystRatingStats {
            status: MetricStatus::Missing,
            reason: Some("no Finnhub analyst recommendations cached".to_string()),
            as_of: None,
            strong_buy: None,
            buy: None,
            hold: None,
            sell: None,
            strong_sell: None,
            total_analysts: None,
            buy_pct: None,
            sell_pct: None,
            buy_pct_delta_1m_pp: None,
            history_months: None,
        };
    };

    let total = latest.strong_buy + latest.buy + latest.hold + latest.sell + latest.strong_sell;
    if total <= 0 {
        return AnalystRatingStats {
            status: MetricStatus::Missing,
            reason: Some("analyst recommendation counts are zero".to_string()),
            as_of: Some(latest.period.clone()),
            strong_buy: None,
            buy: None,
            hold: None,
            sell: None,
            strong_sell: None,
            total_analysts: Some(0),
            buy_pct: None,
            sell_pct: None,
            buy_pct_delta_1m_pp: None,
            history_months: Some(rows.len()),
        };
    }

    let buy_pct = ((latest.strong_buy + latest.buy) as f64 / total as f64) * 100.0;
    let sell_pct = ((latest.sell + latest.strong_sell) as f64 / total as f64) * 100.0;
    let buy_pct_delta_1m_pp = rows.get(1).and_then(|prev| {
        let pt = prev.strong_buy + prev.buy + prev.hold + prev.sell + prev.strong_sell;
        if pt > 0 {
            let prev_pct = ((prev.strong_buy + prev.buy) as f64 / pt as f64) * 100.0;
            Some(round2(buy_pct - prev_pct))
        } else {
            None
        }
    });

    let (status, reason) = if total < ANALYST_MIN_COUNT {
        (
            MetricStatus::Thin,
            Some(format!(
                "total_analysts ({total}) below {ANALYST_MIN_COUNT}-analyst guard"
            )),
        )
    } else {
        (MetricStatus::Ok, None)
    };

    AnalystRatingStats {
        status,
        reason,
        as_of: Some(latest.period.clone()),
        strong_buy: Some(latest.strong_buy),
        buy: Some(latest.buy),
        hold: Some(latest.hold),
        sell: Some(latest.sell),
        strong_sell: Some(latest.strong_sell),
        total_analysts: Some(total),
        buy_pct: Some(round2(buy_pct)),
        sell_pct: Some(round2(sell_pct)),
        buy_pct_delta_1m_pp,
        history_months: Some(rows.len()),
    }
}

pub fn compute_earnings_stats(rows: &[EarningsRecord]) -> EarningsStats {
    if rows.is_empty() {
        return EarningsStats {
            status: MetricStatus::Missing,
            reason: Some("no Finnhub earnings data cached".to_string()),
            as_of: None,
            upcoming: None,
            beats_count: None,
            misses_count: None,
            recent_surprises: None,
        };
    }

    let today = Utc::now().format("%Y-%m-%d").to_string();

    let upcoming = rows
        .iter()
        .filter(|r| r.record_type == "upcoming" && r.period.as_str() >= today.as_str())
        .min_by(|a, b| a.period.cmp(&b.period))
        .map(|r| UpcomingEarningsSummary {
            date: r.period.clone(),
            hour: r.hour.clone(),
            quarter: r.quarter,
            year: r.year,
            eps_estimate_usd: r.estimate_eps.map(round4),
            revenue_estimate_usd: r.revenue_estimate.map(round2),
        });

    let mut surprises: Vec<&EarningsRecord> = rows
        .iter()
        .filter(|r| r.record_type == "surprise")
        .collect();
    surprises.sort_by(|a, b| b.period.cmp(&a.period));
    surprises.truncate(4);

    let mut beats_count = 0usize;
    let mut misses_count = 0usize;
    let surprise_rows: Vec<Vec<Value>> = surprises
        .iter()
        .map(|r| {
            if let Some(s) = r.surprise {
                if s > 1e-6 {
                    beats_count += 1;
                } else if s < -1e-6 {
                    misses_count += 1;
                }
            }
            vec![
                json!(r.period),
                json!(r.quarter),
                json!(r.year),
                json!(r.actual_eps.map(round4)),
                json!(r.estimate_eps.map(round4)),
                json!(r.surprise.map(round4)),
                json!(r.surprise_pct.map(round2)),
            ]
        })
        .collect();

    if upcoming.is_none() && surprise_rows.is_empty() {
        return EarningsStats {
            status: MetricStatus::Missing,
            reason: Some("no upcoming or historical earnings rows".to_string()),
            as_of: None,
            upcoming: None,
            beats_count: None,
            misses_count: None,
            recent_surprises: None,
        };
    }

    // Use updated_at date if present (>0), avoiding future fiscal-quarter-end dates in Finnhub payloads
    let as_of = rows
        .iter()
        .map(|r| r.updated_at)
        .filter(|ts| *ts > 0)
        .max()
        .and_then(|ts| DateTime::from_timestamp(ts, 0))
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .or_else(|| {
            surprises
                .first()
                .map(|s| s.period.clone())
                .or_else(|| upcoming.as_ref().map(|u| u.date.clone()))
        });

    let recent_surprises = if surprise_rows.is_empty() {
        None
    } else {
        Some(CompactTable::new(
            &[
                "period",
                "quarter",
                "year",
                "actual_eps_usd",
                "estimate_eps_usd",
                "surprise_usd",
                "surprise_pct",
            ],
            surprise_rows,
        ))
    };

    EarningsStats {
        status: MetricStatus::Ok,
        reason: None,
        as_of,
        upcoming,
        beats_count: Some(beats_count),
        misses_count: Some(misses_count),
        recent_surprises,
    }
}

pub fn compute_sec_fundamentals_stats(rows: &[SecXbrlQuarterRecord]) -> SecFundamentalsStats {
    if rows.is_empty() {
        return SecFundamentalsStats {
            status: MetricStatus::Missing,
            reason: Some("no SEC XBRL quarterly facts cached".to_string()),
            as_of: None,
            latest_quarterly_revenue_usd: None,
            latest_quarterly_eps_diluted_usd: None,
            yoy_revenue_growth_pct: None,
            recent_periods: None,
        };
    }

    let quarterly: Vec<&SecXbrlQuarterRecord> =
        rows.iter().filter(|r| r.fiscal_period != "FY").collect();
    let annual: Vec<&SecXbrlQuarterRecord> =
        rows.iter().filter(|r| r.fiscal_period == "FY").collect();

    let latest_q = quarterly.first().copied();
    let latest_quarterly_revenue_usd = latest_q.and_then(|q| q.revenue_usd).map(round2);
    let latest_quarterly_eps_diluted_usd = latest_q.and_then(|q| q.eps_diluted).map(round4);

    let yoy_revenue_growth_pct = latest_q.and_then(|cur| {
        let cur_rev = cur.revenue_usd.filter(|v| *v > 0.0)?;
        let cur_year: i32 = cur.period_end.get(..4)?.parse().ok()?;
        let prior = quarterly.iter().skip(1).find(|p| {
            p.fiscal_period == cur.fiscal_period
                && p.period_end
                    .get(..4)
                    .and_then(|y| y.parse::<i32>().ok())
                    .map(|py| py == cur_year - 1)
                    .unwrap_or(false)
        })?;
        let prev_rev = prior.revenue_usd.filter(|v| *v > 0.0)?;
        Some(round2(((cur_rev - prev_rev) / prev_rev) * 100.0))
    });

    let mut period_rows: Vec<Vec<Value>> = quarterly
        .into_iter()
        .take(4)
        .map(|r| {
            vec![
                json!(r.period_end),
                json!(r.fiscal_period),
                json!(r.form),
                json!(r.revenue_usd.map(round2)),
                json!(r.eps_diluted.map(round4)),
                json!(r.filed_date),
            ]
        })
        .collect();

    if let Some(fy) = annual.first() {
        period_rows.push(vec![
            json!(fy.period_end),
            json!(fy.fiscal_period),
            json!(fy.form),
            json!(fy.revenue_usd.map(round2)),
            json!(fy.eps_diluted.map(round4)),
            json!(fy.filed_date),
        ]);
    }

    let as_of = latest_q
        .map(|q| q.period_end.clone())
        .or_else(|| annual.first().map(|a| a.period_end.clone()));

    let recent_periods = if period_rows.is_empty() {
        None
    } else {
        Some(CompactTable::new(
            &[
                "period_end",
                "fiscal_period",
                "form",
                "revenue_usd",
                "eps_diluted_usd",
                "filed_date",
            ],
            period_rows,
        ))
    };

    SecFundamentalsStats {
        status: MetricStatus::Ok,
        reason: None,
        as_of,
        latest_quarterly_revenue_usd,
        latest_quarterly_eps_diluted_usd,
        yoy_revenue_growth_pct,
        recent_periods,
    }
}

pub fn compute_cftc_cot_stats(
    rows: &[CftcCotRecord],
    fallback_code: &str,
    fallback_name: &str,
) -> CftcCotStats {
    let Some(last) = rows.last() else {
        return CftcCotStats {
            status: MetricStatus::Missing,
            reason: Some("no CFTC COT weekly reports cached".to_string()),
            as_of: None,
            contract_code: fallback_code.to_string(),
            market_name: fallback_name.to_string(),
            open_interest_contracts: None,
            noncomm_long_contracts: None,
            noncomm_short_contracts: None,
            noncomm_net_contracts: None,
            noncomm_net_pct_oi: None,
            noncomm_net_4w_change_contracts: None,
            percentile_52w: None,
            sample_weeks: 0,
        };
    };

    if last.open_interest <= 0.0 {
        return CftcCotStats {
            status: MetricStatus::Suspect,
            reason: Some("latest CFTC COT open interest is non-positive".to_string()),
            as_of: Some(last.report_date.clone()),
            contract_code: last.contract_code.clone(),
            market_name: last.market_name.clone(),
            open_interest_contracts: Some(round2(last.open_interest)),
            noncomm_long_contracts: Some(round2(last.noncomm_long)),
            noncomm_short_contracts: Some(round2(last.noncomm_short)),
            noncomm_net_contracts: Some(round2(last.noncomm_net)),
            noncomm_net_pct_oi: None,
            noncomm_net_4w_change_contracts: None,
            percentile_52w: None,
            sample_weeks: 0,
        };
    }

    let pct_series: Vec<f64> = rows
        .iter()
        .filter(|r| r.open_interest > 0.0)
        .map(|r| (r.noncomm_net / r.open_interest) * 100.0)
        .collect();

    let latest_pct = (last.noncomm_net / last.open_interest) * 100.0;
    let sample_weeks = pct_series.len();
    let meets_guard = sample_weeks >= CFTC_MIN_SAMPLE_WEEKS;
    let (status, reason) = if meets_guard {
        (MetricStatus::Ok, None)
    } else {
        (
            MetricStatus::Thin,
            Some(format!(
                "sample_weeks ({sample_weeks}) below {CFTC_MIN_SAMPLE_WEEKS}-week guard"
            )),
        )
    };

    let percentile_52w = if meets_guard {
        empirical_percentile(&pct_series, latest_pct)
    } else {
        None
    };

    let noncomm_net_4w_change_contracts = if rows.len() >= 5 {
        Some(round2(last.noncomm_net - rows[rows.len() - 5].noncomm_net))
    } else {
        None
    };

    CftcCotStats {
        status,
        reason,
        as_of: Some(last.report_date.clone()),
        contract_code: last.contract_code.clone(),
        market_name: last.market_name.clone(),
        open_interest_contracts: Some(round2(last.open_interest)),
        noncomm_long_contracts: Some(round2(last.noncomm_long)),
        noncomm_short_contracts: Some(round2(last.noncomm_short)),
        noncomm_net_contracts: Some(round2(last.noncomm_net)),
        noncomm_net_pct_oi: Some(round2(latest_pct)),
        noncomm_net_4w_change_contracts,
        percentile_52w,
        sample_weeks,
    }
}

/// Computes a deterministic diff between a previous `DossierSnapshot` and the current one.
pub fn compute_scan_changes(prev: &DossierSnapshot, curr: &DossierSnapshot) -> ScanChanges {
    let prev_flags: BTreeSet<&str> = prev.empirical_flags.iter().map(String::as_str).collect();
    let curr_flags: BTreeSet<&str> = curr.empirical_flags.iter().map(String::as_str).collect();

    let flags_added: Vec<String> = curr_flags
        .difference(&prev_flags)
        .map(|s| (*s).to_string())
        .collect();
    let flags_removed: Vec<String> = prev_flags
        .difference(&curr_flags)
        .map(|s| (*s).to_string())
        .collect();

    let mut metric_deltas: BTreeMap<String, f64> = BTreeMap::new();
    record_delta(&mut metric_deltas, "quote_price_usd", prev.quote_price_usd, curr.quote_price_usd);
    record_delta(&mut metric_deltas, "wiki_percentile_90d", prev.wiki_percentile_90d, curr.wiki_percentile_90d);
    record_delta(&mut metric_deltas, "wiki_ratio_7d_to_90d_median", prev.wiki_ratio_7d_to_90d_median, curr.wiki_ratio_7d_to_90d_median);
    record_delta(&mut metric_deltas, "gdelt_vol_percentile_90d", prev.gdelt_vol_percentile_90d, curr.gdelt_vol_percentile_90d);
    record_delta(&mut metric_deltas, "gdelt_tone_percentile_90d", prev.gdelt_tone_percentile_90d, curr.gdelt_tone_percentile_90d);
    record_delta(&mut metric_deltas, "finra_short_percentile_90d", prev.finra_short_percentile_90d, curr.finra_short_percentile_90d);
    record_delta(&mut metric_deltas, "finra_short_10d_avg_pct", prev.finra_short_10d_avg_pct, curr.finra_short_10d_avg_pct);
    record_delta(&mut metric_deltas, "insider_discretionary_buys_usd", prev.insider_discretionary_buys_usd, curr.insider_discretionary_buys_usd);
    record_delta(
        &mut metric_deltas,
        "insider_discretionary_buyers",
        prev.insider_discretionary_buyers.map(|v| v as f64),
        curr.insider_discretionary_buyers.map(|v| v as f64),
    );
    record_delta(&mut metric_deltas, "insider_other_sells_usd", prev.insider_other_sells_usd, curr.insider_other_sells_usd);
    record_delta(&mut metric_deltas, "insider_plan_10b5_1_sells_usd", prev.insider_plan_10b5_1_sells_usd, curr.insider_plan_10b5_1_sells_usd);
    record_delta(&mut metric_deltas, "analyst_buy_pct", prev.analyst_buy_pct, curr.analyst_buy_pct);
    record_delta(&mut metric_deltas, "cftc_cot_percentile_52w", prev.cftc_cot_percentile_52w, curr.cftc_cot_percentile_52w);
    record_delta(&mut metric_deltas, "news_velocity_pctl_90d", prev.news_velocity_pctl_90d, curr.news_velocity_pctl_90d);
    record_delta(&mut metric_deltas, "pe_ttm", prev.pe_ttm, curr.pe_ttm);
    record_delta(&mut metric_deltas, "fcf_yield_pct", prev.fcf_yield_pct, curr.fcf_yield_pct);
    record_delta(
        &mut metric_deltas,
        "retail_chatter_rank",
        prev.retail_chatter_rank.map(|v| v as f64),
        curr.retail_chatter_rank.map(|v| v as f64),
    );

    let mut market_odds_deltas_pp: BTreeMap<String, f64> = BTreeMap::new();
    for (k, curr_p) in &curr.linked_market_yes_prob_pct {
        if let Some(prev_p) = prev.linked_market_yes_prob_pct.get(k) {
            let d = round2(*curr_p - *prev_p);
            if d.abs() >= 1e-4 {
                market_odds_deltas_pp.insert(k.clone(), d);
            }
        }
    }

    let unchanged = flags_added.is_empty()
        && flags_removed.is_empty()
        && metric_deltas.is_empty()
        && market_odds_deltas_pp.is_empty();

    ScanChanges {
        previous_scan_utc: prev.scanned_at_utc.clone(),
        unchanged,
        flags_added,
        flags_removed,
        metric_deltas,
        market_odds_deltas_pp,
    }
}

fn record_delta(map: &mut BTreeMap<String, f64>, key: &str, prev: Option<f64>, curr: Option<f64>) {
    if let (Some(p), Some(c)) = (prev, curr) {
        let d = round2(c - p);
        if d.abs() >= 1e-4 {
            map.insert(key.to_string(), d);
        }
    }
}

pub fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

pub fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

pub fn round4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}
