use chrono::{DateTime, NaiveDate};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::db::repo::{DailyMetricRow, MarketQuoteRecord, WikiSpikeAuditRecord};

use super::{
    MetricStatus, NEWS_CORROBORATION_PCTL, NEWS_HARD_CATALYST_MIN_SHARE_PCT, NewsVelocityStats,
    PercentileBand, WIKI_MIN_SAMPLE_DAYS, classify_percentile_band, empirical_percentile,
    log_mad_z, mean, median, rolling_dated_means, round2, standard_log_z,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Deterministic spike-context classification for Wikipedia pageview surges."
)]
pub enum WikiSpikeContext {
    Normal,
    ConfirmedFinancial,
    UnconfirmedCulturalOrBrand,
    ObituaryOrBiography,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "90-day English Wikipedia daily user pageviews attention summary with slug verification, cultural/obituary spike filter, and 30-day sample guard."
)]
pub struct WikiStats {
    #[schemars(
        description = "Hygiene status: ok, thin (<30 sample days or a gapped latest 7-day window), missing (no data), or suspect (unverified/redirect/broken/non-company slug)."
    )]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Human-readable explanation when status is not ok or spike flag was suppressed."
    )]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest ISO date (YYYY-MM-DD) of Wikipedia pageview data.")]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Configured English Wikipedia article slug.")]
    pub slug: Option<String>,
    #[schemars(
        description = "True when the Wikipedia slug passes deterministic sanity checks (no percent-encoding, non-generic, matches ticker/name, non-zero baseline views)."
    )]
    pub slug_verified: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Deterministic spike context after MediaWiki category/revision audit and financial co-movement gating."
    )]
    pub spike_context: Option<WikiSpikeContext>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Trailing 7-day arithmetic mean of daily Wikipedia user views (views/day)."
    )]
    pub avg_7d_views_per_day: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "90-day empirical median of trailing 7-day average Wikipedia user views (views/day; falls back to daily views if < 10 windows)."
    )]
    pub median_90d_views_per_day: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Ratio of trailing 7-day average views to 90-day median views (dimensionless multiplier); null when sample_days < 30 or slug_verified is false."
    )]
    pub ratio_7d_to_90d_median: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Empirical 90-day mid-rank percentile (0..100 scale) of trailing 7-day average views; null when sample_days < 30 or slug_verified is false."
    )]
    pub percentile_90d: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Standard ddof=1 log(1+views) z-score of the latest 7-day average against trailing 90-day 7-day rolling windows (Cantelli-consistent with percentile_90d)."
    )]
    pub log_z_score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Robust log1p median-absolute-deviation z-score of the latest 7-day average against trailing 90-day 7-day rolling windows."
    )]
    pub log_mad_z: Option<f64>,
    #[schemars(description = "Number of daily Wikipedia observations in the 90-day window.")]
    pub sample_days: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "90-day empirical percentile band of trailing 7-day Wikipedia views."
    )]
    pub percentile_band: Option<PercentileBand>,
    #[serde(default)]
    #[schemars(description = "True when low views suggest a redirect or wrong Wikipedia article.")]
    pub is_possible_redirect: bool,
}

/// Deterministic sanity verification for a ticker's Wikipedia article slug.
/// Catches percent-encoding bugs, generic fallbacks, near-zero legal-entity redirects,
/// and slug-to-company token mismatches without requiring extra API calls.
pub fn verify_wiki_slug(
    slug: Option<&str>,
    symbol: &str,
    name: &str,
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
                "slug '{raw}' contains percent-encoding artifact; re-link the article with `cvc watch add <SYMBOL> --wiki-slug <SLUG>`"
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
                "generic fallback slug '{raw}' does not represent {symbol}; re-link the article with `cvc watch add <SYMBOL> --wiki-slug <SLUG>`"
            )),
        );
    }

    if median_90d_views < 5.0 && avg_7d_views < 10.0 {
        return (
            false,
            Some(format!(
                "possible redirect or wrong article for slug '{raw}'; re-link the article with `cvc watch add <SYMBOL> --wiki-slug <SLUG>`"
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
                "legal-entity slug '{raw}' with low traffic (median {}/day) suggests redirect; re-link the article with `cvc watch add <SYMBOL> --wiki-slug <SLUG>`",
                round2(median_90d_views)
            )),
        );
    }

    // Token overlap check against symbol and cleaned company name
    let slug_tokens = normalized_match_tokens(raw);
    let expected_text = format!("{symbol} {name}");
    let expected_tokens = normalized_match_tokens(&expected_text);
    if !slug_tokens.is_empty() && !expected_tokens.is_empty() {
        let overlap = slug_tokens.iter().any(|st| {
            expected_tokens.iter().any(|et| {
                st == et
                    || (st.len() >= 4 && et.contains(st.as_str()))
                    || (et.len() >= 4 && st.contains(et.as_str()))
            })
        });
        if !overlap {
            return (
                false,
                Some(format!(
                    "slug '{raw}' tokens do not match ticker '{symbol}' / '{name}'; re-link the article with `cvc watch add <SYMBOL> --wiki-slug <SLUG>`"
                )),
            );
        }
    }

    (true, None)
}

fn normalized_match_tokens(text: &str) -> Vec<String> {
    const STOP: &[&str] = &[
        "the",
        "of",
        "and",
        "for",
        "inc",
        "corp",
        "corporation",
        "incorporated",
        "ltd",
        "plc",
        "llc",
        "pbc",
        "co",
        "company",
        "holdings",
        "group",
        "etf",
        "fund",
        "trust",
        "ishares",
        "spdr",
        "vanguard",
        "invesco",
        "select",
        "sector",
        "united",
        "states",
        "american",
    ];
    text.replace(['_', '&'], " ")
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|tok| tok.len() >= 2 && !STOP.contains(tok))
        .map(std::string::ToString::to_string)
        .collect()
}

pub fn compute_wiki_stats(
    rows: &[DailyMetricRow],
    slug: Option<String>,
    symbol: &str,
    name: &str,
) -> WikiStats {
    let mut raw_series: Vec<(NaiveDate, &str, f64)> = rows
        .iter()
        .filter_map(|r| {
            let views = r.wiki_views.filter(|v| *v >= 0)?;
            let date = NaiveDate::parse_from_str(r.trade_date.as_str(), "%Y-%m-%d").ok()?;
            Some((date, r.trade_date.as_str(), views as f64))
        })
        .collect();
    raw_series.sort_by_key(|(d, _, _)| *d);
    let Some(latest_date) = raw_series.last().map(|(d, _, _)| *d) else {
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
            log_z_score: None,
            log_mad_z: None,
            sample_days: 0,
            percentile_band: None,
            is_possible_redirect: false,
        };
    };

    // Trim strictly to the trailing 90 calendar days so sample_days, median, ratio,
    // percentile, standard log z-score, and robust log-MAD z-score share the exact same window.
    let window_start = latest_date - chrono::Duration::days(89);
    let series: Vec<(&str, f64)> = raw_series
        .iter()
        .filter(|(d, _, _)| *d >= window_start && *d <= latest_date)
        .map(|(_, s, v)| (*s, *v))
        .collect();

    let vals: Vec<f64> = series.iter().map(|(_, v)| *v).collect();
    let rolling_7d = rolling_dated_means(&series, 7, 1);
    let latest_7d_avg = if vals.len() < 7 {
        mean(&vals)
    } else {
        rolling_dated_means(&series[series.len() - 7..], 7, 1)
            .last()
            .copied()
    };
    // Use the same rolling-7d smoothed distribution for median, ratio, percentile, and z-score
    // whenever the 10-window sample guard holds, falling back to daily values only on thin samples.
    let baseline_90d_median = if rolling_7d.len() >= 10 {
        median(&rolling_7d)
    } else {
        median(&vals)
    }
    // zero-fill: unreachable by construction (vals/rolling_7d non-empty, sample guard above)
    .unwrap_or(0.0);
    let ratio = match (latest_7d_avg, baseline_90d_median > 0.0) {
        (Some(avg), true) => Some(round2(avg / baseline_90d_median)),
        _ => None,
    };

    let (slug_verified, slug_reason) = verify_wiki_slug(
        slug.as_deref(),
        symbol,
        name,
        baseline_90d_median,
        latest_7d_avg
            .or_else(|| mean(&vals[vals.len().saturating_sub(7)..]))
            // zero-fill: display/verification fallback for an empty 7d window
            .unwrap_or(0.0),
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
    } else if latest_7d_avg.is_none() {
        (
            MetricStatus::Thin,
            Some("latest 7-day Wikipedia window has missing or invalid dates".into()),
        )
    } else if rolling_7d.len() < 10 {
        (
            MetricStatus::Thin,
            Some(format!(
                "valid 7-day Wikipedia windows ({}) below 10-window guard",
                rolling_7d.len()
            )),
        )
    } else {
        (MetricStatus::Ok, None)
    };

    let (ratio_7d_to_90d_median, percentile_90d, log_z_score, log_mad_z) =
        match (status, latest_7d_avg) {
            (MetricStatus::Ok, Some(avg)) => (
                ratio,
                empirical_percentile(&rolling_7d, avg),
                standard_log_z(&rolling_7d, avg).map(round2),
                log_mad_z(&rolling_7d, avg).map(round2),
            ),
            _ => (None, None, None, None),
        };

    let is_possible_redirect = reason
        .as_deref()
        .is_some_and(|r| r.starts_with("possible redirect"));
    let percentile_band = classify_percentile_band(percentile_90d);

    WikiStats {
        status,
        reason,
        as_of: series.last().map(|(d, _)| (*d).to_string()),
        slug,
        slug_verified,
        spike_context: None,
        avg_7d_views_per_day: latest_7d_avg.map(round2),
        median_90d_views_per_day: Some(round2(baseline_90d_median)),
        ratio_7d_to_90d_median,
        percentile_90d,
        log_z_score,
        log_mad_z,
        sample_days,
        percentile_band,
        is_possible_redirect,
    }
}

/// Checks whether a Wikipedia pageview spike coincides with financial co-movement
/// (FINRA volume surge, price volatility, catalyst-driven news spike, material 8-K, or imminent earnings)
/// within the spike's anchor date window.
///
/// This is a same-ticker co-movement filter over shared ticker feeds (not independent confirmation).
#[must_use]
pub fn detect_financial_co_movement(
    daily: &[DailyMetricRow],
    quote: Option<&MarketQuoteRecord>,
    news_vel: &NewsVelocityStats,
    filing_dates_items: &[(String, String)],
    upcoming_earnings_date: Option<&str>,
    wiki_as_of: Option<&str>,
) -> bool {
    let Some(anchor_date) = wiki_as_of.and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
    else {
        return false;
    };
    let near_anchor = |date: NaiveDate| (anchor_date - date).num_days().abs() <= 3;

    // 1. Trading volume surge: latest FINRA total volume >= 1.5x 90d median
    let vols: Vec<f64> = daily
        .iter()
        .filter_map(|r| r.finra_total_vol.filter(|v| v.is_finite() && *v > 0.0))
        .collect();
    let latest_vol = daily
        .iter()
        .rev()
        .find(|r| r.finra_total_vol.is_some_and(|v| v.is_finite() && v > 0.0));
    if let (Some(latest), Some(med_vol)) = (latest_vol, median(&vols))
        && NaiveDate::parse_from_str(&latest.trade_date, "%Y-%m-%d").is_ok_and(near_anchor)
        && med_vol > 0.0
        && latest.finra_total_vol.is_some_and(|v| v >= 1.5 * med_vol)
    {
        return true;
    }

    // 2. Price volatility move: |change_pct| >= 3.0%
    if quote.is_some_and(|q| {
        q.change_pct
            .is_some_and(|c| c.is_finite() && c.abs() >= 3.0)
            && q.quote_ts
                .and_then(|ts| DateTime::from_timestamp(ts, 0))
                .is_some_and(|ts| near_anchor(ts.date_naive()))
    }) {
        return true;
    }

    // 3. Elevated catalyst-driven financial news velocity (ignore pure obituary/cultural or non-catalyst chatter)
    if news_vel
        .percentile_90d
        .is_some_and(|p| p >= NEWS_CORROBORATION_PCTL)
        && news_vel.dominant_event_type.as_deref() != Some("executive_obituary_cultural")
        && news_vel
            .catalyst_share_pct
            .is_some_and(|s| s.is_finite() && s >= NEWS_HARD_CATALYST_MIN_SHARE_PCT)
        && news_vel
            .as_of
            .as_deref()
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
            .is_some_and(near_anchor)
    {
        return true;
    }

    // 4. Material 8-K filed within ±3 days
    for (f_date, text) in filing_dates_items {
        if text.starts_with("8-K")
            && let Ok(fd) = NaiveDate::parse_from_str(f_date, "%Y-%m-%d")
            && (anchor_date - fd).num_days().abs() <= 3
        {
            return true;
        }
    }

    // 5. Upcoming earnings release within 7 calendar days
    if let Some(ed_str) = upcoming_earnings_date
        && let Ok(ed) = NaiveDate::parse_from_str(ed_str, "%Y-%m-%d")
    {
        let diff = (ed - anchor_date).num_days();
        if (0..=7).contains(&diff) {
            return true;
        }
    }

    false
}

/// Applies deterministic Wikipedia cultural/obituary filtering and cross-source financial
/// co-movement gating to a computed `WikiStats` struct.
pub fn apply_wiki_spike_filter(
    wiki: &mut WikiStats,
    audit: Option<&WikiSpikeAuditRecord>,
    has_financial_co_movement: bool,
) {
    if wiki.status != MetricStatus::Ok {
        return;
    }
    if !super::is_wiki_spiking(wiki) {
        wiki.spike_context = Some(WikiSpikeContext::Normal);
        return;
    }

    let audit = audit.filter(|a| wiki.slug.as_deref() == Some(a.slug.as_str()));

    if let Some(a) = audit {
        if a.is_non_company_page {
            wiki.slug_verified = false;
            wiki.status = MetricStatus::Suspect;
            wiki.ratio_7d_to_90d_median = None;
            wiki.percentile_90d = None;
            wiki.log_z_score = None;
            wiki.log_mad_z = None;
            wiki.percentile_band = None;
            wiki.spike_context = Some(WikiSpikeContext::UnconfirmedCulturalOrBrand);
            wiki.reason = Some(format!(
                "Wikipedia article '{}' categorized as non-company/media/disambiguation page; re-link the article with `cvc watch add <SYMBOL> --wiki-slug <SLUG>`",
                a.slug
            ));
            return;
        }
        if a.is_obituary_or_bio && !has_financial_co_movement {
            wiki.spike_context = Some(WikiSpikeContext::ObituaryOrBiography);
            wiki.reason = Some(format!(
                "Wikipedia views spiked ({}x median) alongside obituary/biography context ({}) with no volume/price/news co-movement; wiki_attention_spike suppressed",
                // zero-fill: display-only inside the suppression reason
                wiki.ratio_7d_to_90d_median.unwrap_or(0.0),
                a.detail.as_deref().unwrap_or("obituary/biography")
            ));
            return;
        }
        if a.has_cultural_edits && !a.has_financial_edits && !has_financial_co_movement {
            wiki.spike_context = Some(WikiSpikeContext::UnconfirmedCulturalOrBrand);
            wiki.reason = Some(format!(
                "Wikipedia views spiked ({}x median) alongside cultural/main-page edits with no financial co-movement; wiki_attention_spike suppressed",
                // zero-fill: display-only inside the suppression reason
                wiki.ratio_7d_to_90d_median.unwrap_or(0.0)
            ));
            return;
        }
    }

    if !has_financial_co_movement {
        let has_fin_edits = audit.is_some_and(|a| a.has_financial_edits);
        if !has_fin_edits {
            wiki.spike_context = Some(WikiSpikeContext::UnconfirmedCulturalOrBrand);
            wiki.reason = Some(format!(
                "Wikipedia views spiked ({}x median) without trading-volume, price-move, news-spike, 8-K, or earnings co-movement; wiki_attention_spike suppressed",
                // zero-fill: display-only inside the suppression reason
                wiki.ratio_7d_to_90d_median.unwrap_or(0.0)
            ));
            return;
        }
    }

    wiki.spike_context = Some(WikiSpikeContext::ConfirmedFinancial);
}

#[cfg(test)]
#[expect(
    clippy::too_many_lines,
    reason = "test fixtures and scenario assertions exceed production line budget"
)]
mod tests {
    use super::*;
    use crate::stats::is_wiki_spiking;

    fn daily_row(date: &str, finra_total_vol: Option<f64>) -> DailyMetricRow {
        DailyMetricRow {
            symbol: "ACME".to_string(),
            trade_date: date.to_string(),
            wiki_views: None,
            finra_short_vol: None,
            finra_total_vol,
            finra_short_ratio: None,
            updated_at: 0,
        }
    }

    fn base_news_velocity(as_of: Option<&str>) -> NewsVelocityStats {
        NewsVelocityStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: as_of.map(str::to_string),
            baseline_source: Some("finnhub".to_string()),
            sample_days: 45,
            confidence_flag: Some("high".to_string()),
            unique_clusters_3d: Some(5),
            raw_articles_3d: Some(8),
            syndication_ratio_3d: Some(1.6),
            distinct_publishers_3d: Some(3),
            median_90d_3d_clusters: Some(1.0),
            ratio_3d_to_90d_median: Some(5.0),
            percentile_90d: None,
            log_mad_z: None,
            poisson_tail_p: None,
            dominant_event_type: None,
            catalyst_share_pct: None,
            event_breakdown_3d: None,
            percentile_band: None,
            baseline_windows: None,
        }
    }

    fn base_wiki(pctl: Option<f64>, ratio: Option<f64>) -> WikiStats {
        WikiStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-12-10".to_string()),
            slug: Some("Acme_Corp".to_string()),
            slug_verified: true,
            spike_context: None,
            avg_7d_views_per_day: Some(1000.0),
            median_90d_views_per_day: Some(500.0),
            ratio_7d_to_90d_median: ratio,
            percentile_90d: pctl,
            log_z_score: None,
            log_mad_z: None,
            sample_days: 60,
            percentile_band: None,
            is_possible_redirect: false,
        }
    }

    fn ts_for(date: &str) -> i64 {
        NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .expect("valid date")
            .and_hms_opt(12, 0, 0)
            .expect("valid time")
            .and_utc()
            .timestamp()
    }

    #[test]
    fn is_wiki_spiking_respects_exact_pctl_and_ratio_boundaries() {
        assert!(!is_wiki_spiking(&base_wiki(None, None)));
        assert!(!is_wiki_spiking(&base_wiki(Some(89.9), Some(1.74))));
        assert!(is_wiki_spiking(&base_wiki(Some(90.0), None)));
        assert!(is_wiki_spiking(&base_wiki(None, Some(1.75))));
        assert!(is_wiki_spiking(&base_wiki(Some(89.9), Some(1.75))));
        assert!(is_wiki_spiking(&base_wiki(Some(90.0), Some(1.74))));
    }

    #[test]
    fn detect_financial_co_movement_covers_each_slot_and_boundary() {
        let anchor = "2026-12-10";
        let empty_news = base_news_velocity(Some(anchor));

        // Missing or invalid wiki_as_of -> false.
        assert!(!detect_financial_co_movement(
            &[daily_row(anchor, Some(1_000.0))],
            None,
            &empty_news,
            &[],
            None,
            None,
        ));
        assert!(!detect_financial_co_movement(
            &[],
            None,
            &empty_news,
            &[],
            None,
            Some("not-a-date"),
        ));

        // Slot 1: FINRA volume surge >= 1.5x median within ±3d.
        let mut finra_below = vec![
            daily_row("2026-12-01", Some(100.0)),
            daily_row("2026-12-02", Some(100.0)),
            daily_row(anchor, Some(149.0)),
        ];
        assert!(!detect_financial_co_movement(
            &finra_below,
            None,
            &empty_news,
            &[],
            None,
            Some(anchor),
        ));
        finra_below[2].finra_total_vol = Some(150.0);
        assert!(detect_financial_co_movement(
            &finra_below,
            None,
            &empty_news,
            &[],
            None,
            Some(anchor),
        ));
        // Stale FINRA row (>3d from anchor) does not corroborate.
        finra_below[2].trade_date = "2026-12-06".to_string();
        assert!(!detect_financial_co_movement(
            &finra_below,
            None,
            &empty_news,
            &[],
            None,
            Some(anchor),
        ));

        // Slot 2: Price move |change_pct| >= 3.0% within ±3d.
        let mut quote = MarketQuoteRecord {
            symbol: "ACME".to_string(),
            source: "finnhub".to_string(),
            price: 100.0,
            change: Some(-2.99),
            change_pct: Some(-2.99),
            high: None,
            low: None,
            open: None,
            prev_close: None,
            quote_ts: Some(ts_for("2026-12-07")),
            updated_at: 0,
        };
        assert!(!detect_financial_co_movement(
            &[],
            Some(&quote),
            &empty_news,
            &[],
            None,
            Some(anchor),
        ));
        quote.change_pct = Some(-3.0);
        assert!(detect_financial_co_movement(
            &[],
            Some(&quote),
            &empty_news,
            &[],
            None,
            Some(anchor),
        ));
        quote.quote_ts = Some(ts_for("2026-12-06")); // 4d away -> stale
        assert!(!detect_financial_co_movement(
            &[],
            Some(&quote),
            &empty_news,
            &[],
            None,
            Some(anchor),
        ));

        // Slot 3: News velocity >= 85.0 pctl, catalyst >= 40.0%, non-obituary, within ±3d.
        let mut news = base_news_velocity(Some("2026-12-08"));
        news.percentile_90d = Some(84.9);
        news.catalyst_share_pct = Some(40.0);
        assert!(!detect_financial_co_movement(
            &[],
            None,
            &news,
            &[],
            None,
            Some(anchor),
        ));
        news.percentile_90d = Some(85.0);
        news.catalyst_share_pct = Some(39.9);
        assert!(!detect_financial_co_movement(
            &[],
            None,
            &news,
            &[],
            None,
            Some(anchor),
        ));
        news.catalyst_share_pct = Some(40.0);
        news.dominant_event_type = Some("executive_obituary_cultural".to_string());
        assert!(!detect_financial_co_movement(
            &[],
            None,
            &news,
            &[],
            None,
            Some(anchor),
        ));
        news.dominant_event_type = Some("earnings_guidance".to_string());
        assert!(detect_financial_co_movement(
            &[],
            None,
            &news,
            &[],
            None,
            Some(anchor),
        ));

        // Slot 4: Material 8-K within ±3d (10-Q ignored, 4d away ignored).
        assert!(!detect_financial_co_movement(
            &[],
            None,
            &empty_news,
            &[
                ("2026-12-10".to_string(), "10-Q quarterly".to_string()),
                ("2026-12-06".to_string(), "8-K Item 2.02".to_string()),
            ],
            None,
            Some(anchor),
        ));
        assert!(detect_financial_co_movement(
            &[],
            None,
            &empty_news,
            &[("2026-12-13".to_string(), "8-K Item 2.02".to_string())],
            None,
            Some(anchor),
        ));

        // Slot 5: Upcoming earnings within 0..=7d.
        assert!(!detect_financial_co_movement(
            &[],
            None,
            &empty_news,
            &[],
            Some("2026-12-09"),
            Some(anchor),
        ));
        assert!(!detect_financial_co_movement(
            &[],
            None,
            &empty_news,
            &[],
            Some("2026-12-18"),
            Some(anchor),
        ));
        assert!(detect_financial_co_movement(
            &[],
            None,
            &empty_news,
            &[],
            Some("2026-12-17"),
            Some(anchor),
        ));

        // Multi-slot combination still returns true.
        assert!(detect_financial_co_movement(
            &[
                daily_row("2026-12-01", Some(100.0)),
                daily_row(anchor, Some(200.0)),
            ],
            None,
            &news,
            &[("2026-12-10".to_string(), "8-K".to_string())],
            Some("2026-12-12"),
            Some(anchor),
        ));
    }
}
