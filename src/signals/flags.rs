use crate::stats::MetricStatus;

use super::{EpsRevisionStats, NewsVelocityStats, RetailChatterStats, ValuationStats};

/// Appends purely factual, sample-guarded empirical flags for news velocity,
/// retail chatter, valuation percentiles, and expectation-vs-fundamental divergence.
pub fn append_empirical_flags(
    flags: &mut Vec<String>,
    news_vel: &NewsVelocityStats,
    chatter: &RetailChatterStats,
    valuation: Option<&ValuationStats>,
    eps_rev: Option<&EpsRevisionStats>,
) {
    // 1. News Volume Spike (+ non-catalyst sub-flag)
    if news_vel.status == MetricStatus::Ok {
        let clusters = news_vel.unique_clusters_3d.unwrap_or(0);
        let pubs = news_vel.distinct_publishers_3d.unwrap_or(0);
        let pctl = news_vel.percentile_90d.unwrap_or(0.0);
        let z = news_vel.log_mad_z.unwrap_or(0.0);
        let pois = news_vel.poisson_tail_p.unwrap_or(1.0);
        if clusters >= 4 && pubs >= 2 && pctl >= 95.0 && (z >= 2.5 || pois <= 0.005) {
            flags.push("news_volume_spike".to_string());
            if news_vel.catalyst_share_pct.unwrap_or(100.0) < 40.0 {
                flags.push("news_narrative_spike_no_catalyst".to_string());
            }
        }
    }

    // 2. Retail Chatter Spike (ApeWisdom)
    if chatter.status == MetricStatus::Ok {
        let pctl_spike = chatter.percentile_90d.map(|p| p >= 90.0).unwrap_or(false);
        let rank_surge = match (chatter.rank, chatter.mentions_24h, chatter.mentions_24h_ago) {
            (Some(r), Some(m), Some(prev)) => r <= 25 && m >= (prev.max(10) * 2),
            _ => false,
        };
        if pctl_spike || rank_surge {
            flags.push("retail_chatter_spike".to_string());
        }
    }

    // 3. Valuation 5Y Quintiles + Expectation Divergence
    if let Some(val) = valuation
        && val.status == MetricStatus::Ok
    {
        let cheap_multiple = val.pe_ttm_5y_pctl.map(|p| p <= 20.0).unwrap_or(false)
            || val.pb_5y_pctl.map(|p| p <= 20.0).unwrap_or(false)
            || val.ev_ebitda_5y_pctl.map(|p| p <= 20.0).unwrap_or(false);
        let rich_multiple = val.pe_ttm_5y_pctl.map(|p| p >= 80.0).unwrap_or(false)
            || val.pb_5y_pctl.map(|p| p >= 80.0).unwrap_or(false)
            || val.ev_ebitda_5y_pctl.map(|p| p >= 80.0).unwrap_or(false);

        if cheap_multiple {
            flags.push("valuation_bottom_quintile_5y".to_string());
        }
        if rich_multiple {
            flags.push("valuation_top_quintile_5y".to_string());
        }

        if let Some(rev) = eps_rev
            && rev.status == MetricStatus::Ok
        {
            let rising = rev.rev_30d_pct.map(|r| r >= 2.0).unwrap_or(false);
            let falling = rev.rev_30d_pct.map(|r| r <= -3.0).unwrap_or(false)
                || rev.rev_90d_pct.map(|r| r <= -5.0).unwrap_or(false);
            if cheap_multiple && rising {
                flags.push("valuation_dislocation_positive_revisions".to_string());
            } else if cheap_multiple && falling {
                flags.push("valuation_cheap_falling_estimates".to_string());
            }
            if rich_multiple && falling {
                flags.push("valuation_rich_falling_estimates".to_string());
            }
        }
    }
}
