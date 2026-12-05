mod attention;
mod eps_revisions;
mod flags;
mod fundamentals;
mod markets;
mod math;
mod news_velocity;
mod positioning;
mod retail_chatter;
mod valuation;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use attention::{
    WikiSpikeContext, WikiStats, apply_wiki_spike_filter, compute_wiki_stats,
    detect_financial_co_movement, verify_wiki_slug,
};
pub use eps_revisions::{EpsRevisionStats, compute_eps_revision_stats};
pub use flags::{
    DossierSnapshot, EmpiricalFlagInputs, ScanChanges, compute_scan_changes,
    evaluate_empirical_flags,
};
pub use fundamentals::{
    AnalystRatingStats, EarningsStats, MarketQuoteStats, RecentFilingsStats, SecFundamentalsStats,
    UpcomingEarningsSummary, compute_analyst_rating_stats, compute_earnings_stats,
    compute_quote_stats, compute_sec_fundamentals_stats, find_prior_year_period,
};
pub use markets::{
    LinkedMarketStats, PredictionMarketsStats, attach_candidate_markets,
    compute_prediction_markets_stats,
};
pub use math::{
    empirical_percentile, mean, median, rolling_dated_means, rolling_means, round2, round4,
};
pub use news_velocity::{
    EventBreakdown3d, NewsVelocityStats, classify_headline_event_type, compute_news_velocity_stats,
    poisson_upper_tail,
};
pub use positioning::{
    CftcCotStats, FinraShortStats, InsiderBucket, InsiderStats, TenPctOwnerSummary,
    apply_insider_sync_meta, compute_cftc_cot_stats, compute_finra_short_stats,
    compute_insider_stats, count_14d_clusters,
};
pub use retail_chatter::{RetailChatterStats, compute_retail_chatter_stats};
pub use valuation::{ValuationStats, compute_valuation_stats};

pub const WIKI_MIN_SAMPLE_DAYS: usize = 30;
pub const FINRA_MIN_SAMPLE_DAYS: usize = 20;
pub const CFTC_MIN_SAMPLE_WEEKS: usize = 26;
pub const ANALYST_MIN_COUNT: i64 = 5;
pub const PREDICTION_MIN_LIQUIDITY_USD: f64 = 10_000.0;
pub const PREDICTION_MAX_SPREAD_PP: f64 = 10.0;
pub const NEWS_VELOCITY_MIN_SAMPLE_DAYS: usize = 30;
pub const RETAIL_CHATTER_MIN_SAMPLE_DAYS: usize = 30;
pub const EPS_REVISION_MIN_SPAN_DAYS: usize = 23;
pub const VALUATION_MIN_HISTORY_POINTS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Deterministic data-hygiene status for a metric section: ok (passes sample and validity guards), thin (insufficient sample depth; percentiles nulled), missing (no data or not applicable), or suspect (artifact detected such as unverified Wikipedia slug or IPO liquidity window)."
)]
pub enum MetricStatus {
    Ok,
    Thin,
    Missing,
    Suspect,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Token-efficient columnar table for homogeneous arrays; each row aligns positionally with `columns`."
)]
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

    pub fn cell<'a>(&self, row: &'a [Value], column: &str) -> Option<&'a Value> {
        self.columns
            .iter()
            .position(|name| name == column)
            .and_then(|index| row.get(index))
    }
}
