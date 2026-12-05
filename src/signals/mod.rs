mod eps_revisions;
mod flags;
mod news_velocity;
mod retail_chatter;
mod valuation;
mod wiki_filter;

pub use eps_revisions::{EpsRevisionStats, compute_eps_revision_stats};
pub use flags::append_empirical_flags;
pub use news_velocity::{
    EventBreakdown3d, NewsVelocityStats, classify_headline_event_type, compute_news_velocity_stats,
    poisson_upper_tail,
};
pub use retail_chatter::{RetailChatterStats, compute_retail_chatter_stats};
pub use valuation::{ValuationStats, compute_valuation_stats};
pub use wiki_filter::apply_wiki_spike_filter;

pub const NEWS_VELOCITY_MIN_SAMPLE_DAYS: usize = 30;
pub const RETAIL_CHATTER_MIN_SAMPLE_DAYS: usize = 30;
pub const EPS_REVISION_MIN_SPAN_DAYS: usize = 23;
pub const VALUATION_MIN_HISTORY_POINTS: usize = 4;
