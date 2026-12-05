use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Duration, NaiveDate, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::db::repo::{
    CompanyValuationRecord, EpsEstimateSnapshotRecord, MarketQuoteRecord, RetailChatterRecord,
    SecXbrlQuarterRecord, TextEvidenceRecord, WikiSpikeAuditRecord,
};
use crate::sources::finnhub::FinnhubMetricSeries;
use crate::stats::{
    empirical_percentile, median, round2, round4, MetricStatus, WikiSpikeContext, WikiStats,
};

pub const NEWS_VELOCITY_MIN_SAMPLE_DAYS: usize = 30;
pub const RETAIL_CHATTER_MIN_SAMPLE_DAYS: usize = 30;
pub const EPS_REVISION_MIN_SPAN_DAYS: usize = 23;
pub const VALUATION_MIN_HISTORY_POINTS: usize = 4;

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Deterministic 6-class catalyst breakdown of deduplicated story clusters over the trailing 3-day window.")]
pub struct EventBreakdown3d {
    #[schemars(description = "Clusters classified as earnings, revenue prints, or guidance updates.")]
    pub earnings_guidance: usize,
    #[schemars(description = "Clusters classified as M&A, buybacks, splits, offerings, or restructuring.")]
    pub ma_corporate_action: usize,
    #[schemars(description = "Clusters classified as SEC/FTC/DOJ/FDA, litigation, tariffs, or restatements.")]
    pub regulatory_legal: usize,
    #[schemars(description = "Clusters classified as executive turnover, obituaries, layoffs, outages, or cultural scandals.")]
    pub executive_obituary_cultural: usize,
    #[schemars(description = "Clusters classified as sell-side analyst upgrades/downgrades, price targets, or activist short reports.")]
    pub analyst_action: usize,
    #[schemars(description = "Clusters with no hard corporate/regulatory catalyst (pure narrative, wrap-ups, or crowd commentary).")]
    pub unclassified_narrative: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Deduplicated multi-source news velocity and anomaly statistics over a homogeneous 90-day baseline with 6-class catalyst classification.")]
pub struct NewsVelocityStats {
    #[schemars(description = "Hygiene status: ok (>=30 baseline days), thin (<30 days; anomaly stats nulled), or missing (no news items cached).")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest ISO date (YYYY-MM-DD) across baseline news articles.")]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Homogeneous baseline source used for velocity math (e.g. 'finnhub' or 'rss_local').")]
    pub baseline_source: Option<String>,
    #[schemars(description = "Observed calendar-day span of the homogeneous baseline window.")]
    pub sample_days: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Categorical confidence/hygiene flag ('high', 'thin_baseline', 'low_volume_floor').")]
    pub confidence_flag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Deduplicated canonical story clusters in the trailing 3-calendar-day window.")]
    pub unique_clusters_3d: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Raw article count before deduplication in the trailing 3-calendar-day window.")]
    pub raw_articles_3d: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Syndication amplification ratio (raw_articles_3d / max(unique_clusters_3d, 1)).")]
    pub syndication_ratio_3d: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Number of distinct publishers represented in the trailing 3-day window.")]
    pub distinct_publishers_3d: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "90-day empirical median of rolling 3-day deduplicated cluster counts.")]
    pub median_90d_3d_clusters: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Smoothed velocity multiplier: unique_clusters_3d / max(median_90d_3d_clusters, 1.0).")]
    pub ratio_3d_to_90d_median: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Guarded 90-day empirical mid-rank percentile (0..100) of rolling 3-day cluster count; null when sample_days < 30.")]
    pub percentile_90d: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Variance-stabilized log(1+count) modified MAD z-score; null when sample_days < 30.")]
    pub log_mad_z: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Exact Poisson upper-tail p-value P(X >= unique_clusters_3d | lambda_trimmed); null when sample_days < 30.")]
    pub poisson_tail_p: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Dominant catalyst category across trailing 3-day story clusters.")]
    pub dominant_event_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Percentage (0..100%) of trailing 3-day story clusters matching a hard corporate/regulatory/analyst catalyst.")]
    pub catalyst_share_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Per-category cluster counts over the trailing 3-day window.")]
    pub event_breakdown_3d: Option<EventBreakdown3d>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Zero-key finance-native retail discussion rank and mention velocity from ApeWisdom (Reddit + 4chan /biz).")]
pub struct RetailChatterStats {
    #[schemars(description = "Hygiene status: ok, thin, or missing (if upstream failed). Absence from top-200 is ok with explicit reason.")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when quiet/absent or degraded.")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest ISO date (YYYY-MM-DD) of ApeWisdom retail chatter observation.")]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Upstream source identifier ('apewisdom').")]
    pub source: Option<String>,
    #[schemars(description = "Number of daily observations stored in SQLite over the 90-day window.")]
    pub sample_days: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Current ApeWisdom mention rank across all discussed stocks (1 = most discussed).")]
    pub rank: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "ApeWisdom rank 24 hours prior.")]
    pub rank_24h_ago: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Mentions counted over the trailing 24 hours.")]
    pub mentions_24h: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Mentions counted in the prior 24-hour window.")]
    pub mentions_24h_ago: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Aggregate upvotes over the trailing 24 hours.")]
    pub upvotes_24h: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Guarded 90-day empirical percentile (0..100) of mentions_24h; null when sample_days < 30.")]
    pub percentile_90d: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Valuation multiples, 5-year historical medians/percentiles, and capital-return metrics grounded in SEC EDGAR XBRL and Finnhub free endpoints.")]
pub struct ValuationStats {
    #[schemars(description = "Hygiene status: ok, thin (partial coverage), missing (no quote/XBRL/Finnhub metrics), or suspect (currency/share-class anomaly).")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok or specific multiples are excluded.")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest ISO date (YYYY-MM-DD) of underlying market or XBRL valuation inputs.")]
    pub as_of: Option<String>,
    #[schemars(description = "Upstream sources contributing to valuation figures (e.g. 'sec_xbrl', 'finnhub_metric', 'finnhub_profile2').")]
    pub sources: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Categorical hygiene flag ('high', 'share_class_or_adr_mismatch', 'currency_mismatch', 'negative_book_equity', 'financial_sector_ev_excluded').")]
    pub confidence_flag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Consolidated equity market capitalization (USD).")]
    pub market_cap_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Enterprise value: Market Cap + Total Debt - Unrestricted Cash & ST Investments (USD).")]
    pub enterprise_value_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Trailing 12-month Price / Earnings multiple (null when TTM earnings <= 0 or > 200x).")]
    pub pe_ttm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "5-year historical median P/E from Finnhub series (null when < 4 historical points).")]
    pub pe_ttm_5y_median: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Guarded 5-year empirical percentile (0..100) of current P/E vs historical series.")]
    pub pe_ttm_5y_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Forward P/E consensus multiple when populated by Finnhub free metrics; null otherwise.")]
    pub forward_pe: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Price / Book multiple (null when stockholders' equity <= 0).")]
    pub pb: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "5-year historical median P/B from Finnhub series.")]
    pub pb_5y_median: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Guarded 5-year empirical percentile (0..100) of current P/B vs historical series.")]
    pub pb_5y_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Enterprise Value / TTM GAAP EBITDA (null for financial/REIT sectors or non-positive EBITDA).")]
    pub ev_ebitda: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "5-year historical median EV/EBITDA when available.")]
    pub ev_ebitda_5y_median: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Guarded 5-year empirical percentile (0..100) of current EV/EBITDA.")]
    pub ev_ebitda_5y_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Trailing 12-month Free Cash Flow Yield: (TTM OCF - |TTM CapEx|) / Market Cap (%).")]
    pub fcf_yield_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Trailing 12-month GAAP operating margin (%).")]
    pub operating_margin_ttm_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Net cash (Cash & ST Investments minus Total Debt) as % of Market Cap (negative = net debt).")]
    pub net_cash_pct_mcap: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Trailing 12-month gross share repurchases as % of Market Cap (%).")]
    pub gross_buyback_yield_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Year-over-year percentage change in SEC XBRL diluted share count (negative = net share shrinkage).")]
    pub net_diluted_share_chg_yoy_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "52-week price high (USD) from Finnhub basic financials.")]
    pub week_52_high_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "52-week price low (USD) from Finnhub basic financials.")]
    pub week_52_low_usd: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Longitudinal consensus EPS estimate revision velocity derived from locally cached Finnhub calendar snapshots.")]
pub struct EpsRevisionStats {
    #[schemars(description = "Hygiene status: ok (>=23d snapshot span with matched 30d/90d prior), thin (<23d span or no prior snapshot in window), or missing.")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest ISO capture date (YYYY-MM-DD) of consensus EPS snapshot.")]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Target fiscal quarter/period being tracked (e.g. '2027Q1').")]
    pub target_period: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest consensus EPS estimate (USD/share).")]
    pub eps_current_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "30-day percentage change in consensus EPS estimate (null when |prior| < $0.10 or insufficient history).")]
    pub rev_30d_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "90-day percentage change in consensus EPS estimate (null when |prior| < $0.10 or insufficient history).")]
    pub rev_90d_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Categorical hygiene flag ('high', 'near_zero_eps_denominator', 'accumulating_history').")]
    pub confidence_flag: Option<String>,
    #[schemars(description = "Number of daily EPS snapshots stored for this target period.")]
    pub snapshot_days: usize,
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
    let is_spiking = wiki.percentile_90d.unwrap_or(0.0) >= 90.0
        || wiki.ratio_7d_to_90d_median.unwrap_or(0.0) >= 1.75;
    if !is_spiking {
        wiki.spike_context = Some(WikiSpikeContext::Normal);
        return;
    }

    if let Some(a) = audit {
        if a.is_non_company_page {
            wiki.slug_verified = false;
            wiki.status = MetricStatus::Suspect;
            wiki.percentile_90d = None;
            wiki.spike_context = Some(WikiSpikeContext::UnconfirmedCulturalOrBrand);
            wiki.reason = Some(format!(
                "Wikipedia article '{}' categorized as non-company/media/disambiguation page; override via manage_watchlist(action='update', wiki_slug=...) or `cvc watch add <SYMBOL> --wiki-slug <SLUG>`",
                a.slug
            ));
            return;
        }
        if a.is_obituary_or_bio && !has_financial_co_movement {
            wiki.spike_context = Some(WikiSpikeContext::ObituaryOrBiography);
            wiki.reason = Some(format!(
                "Wikipedia views spiked ({}x median) alongside obituary/biography context ({}) with no volume/price/news co-movement; wiki_attention_spike suppressed",
                wiki.ratio_7d_to_90d_median.unwrap_or(0.0),
                a.detail.as_deref().unwrap_or("obituary/biography")
            ));
            return;
        }
        if a.has_cultural_edits && !a.has_financial_edits && !has_financial_co_movement {
            wiki.spike_context = Some(WikiSpikeContext::UnconfirmedCulturalOrBrand);
            wiki.reason = Some(format!(
                "Wikipedia views spiked ({}x median) alongside cultural/main-page edits with no financial co-movement; wiki_attention_spike suppressed",
                wiki.ratio_7d_to_90d_median.unwrap_or(0.0)
            ));
            return;
        }
    }

    if !has_financial_co_movement {
        let has_fin_edits = audit.map(|a| a.has_financial_edits).unwrap_or(false);
        if !has_fin_edits {
            wiki.spike_context = Some(WikiSpikeContext::UnconfirmedCulturalOrBrand);
            wiki.reason = Some(format!(
                "Wikipedia views spiked ({}x median) without trading-volume, price-move, news-spike, 8-K, or earnings co-movement; wiki_attention_spike suppressed",
                wiki.ratio_7d_to_90d_median.unwrap_or(0.0)
            ));
            return;
        }
    }

    wiki.spike_context = Some(WikiSpikeContext::ConfirmedFinancial);
}

#[derive(Debug, Clone)]
struct StoryCluster {
    published_at: i64,
    latest_article_at: i64,
    day: String,
    canonical_url: Option<String>,
    norm_text: String,
    tokens: BTreeSet<String>,
    raw_text: String,
    publishers: BTreeSet<String>,
    raw_count: usize,
}

/// Computes deduplicated `news_volume_spike` velocity, Poisson upper-tail p-value,
/// log-MAD z-score, and 6-class catalyst breakdown over a homogeneous news baseline.
pub fn compute_news_velocity_stats(
    rows: &[TextEvidenceRecord],
    baseline_source: &str,
    symbol: &str,
    company_name: &str,
    recent_8k_dates_items: &[(String, String)],
    now_ts: i64,
) -> NewsVelocityStats {
    if rows.is_empty() {
        return NewsVelocityStats {
            status: MetricStatus::Missing,
            reason: Some("no news items cached for velocity baseline".to_string()),
            as_of: None,
            baseline_source: None,
            sample_days: 0,
            confidence_flag: None,
            unique_clusters_3d: None,
            raw_articles_3d: None,
            syndication_ratio_3d: None,
            distinct_publishers_3d: None,
            median_90d_3d_clusters: None,
            ratio_3d_to_90d_median: None,
            percentile_90d: None,
            log_mad_z: None,
            poisson_tail_p: None,
            dominant_event_type: None,
            catalyst_share_pct: None,
            event_breakdown_3d: None,
        };
    }

    let cutoff_90d = now_ts - 90 * 86_400;
    let mut filtered: Vec<&TextEvidenceRecord> = rows
        .iter()
        .filter(|r| r.published_at >= cutoff_90d && r.published_at <= now_ts + 86_400)
        .collect();
    if filtered.is_empty() {
        filtered = rows.iter().collect();
    }
    filtered.sort_by_key(|a| a.published_at);

    let sym_low = symbol.trim().to_lowercase();
    let company_tokens: BTreeSet<String> = company_name
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 3)
        .map(String::from)
        .collect();

    // Stage 1-4: ±48h story clustering with canonical URL + wire stripping + containment/Jaccard
    let mut clusters: Vec<StoryCluster> = Vec::new();
    for r in &filtered {
        let canon_url = r.url.as_deref().and_then(canonicalize_news_url);
        let pub_name = extract_publisher_name(&r.title_or_text, &r.source);
        let (norm_text, tokens) = crate::sources::normalize_headline_tokens(
            &r.title_or_text,
            Some(&sym_low),
            Some(&company_tokens),
            true,
        );
        if norm_text.is_empty() {
            continue;
        }
        let day = DateTime::from_timestamp(r.published_at, 0)
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| "unknown".to_string());

        let matched_idx = clusters.iter().rposition(|c| {
            if (r.published_at - c.latest_article_at).abs() > 48 * 3_600 {
                return false;
            }
            if let (Some(u1), Some(u2)) = (&canon_url, &c.canonical_url)
                && u1 == u2
            {
                return true;
            }
            crate::sources::is_duplicate_headline(
                &c.norm_text,
                &c.tokens,
                &norm_text,
                &tokens,
                0.60,
                3,
                Some(0.78),
            )
        });

        if let Some(idx) = matched_idx {
            let c = &mut clusters[idx];
            c.raw_count += 1;
            c.latest_article_at = r.published_at;
            c.publishers.insert(pub_name);
        } else {
            let mut pubs = BTreeSet::new();
            pubs.insert(pub_name);
            clusters.push(StoryCluster {
                published_at: r.published_at,
                latest_article_at: r.published_at,
                day,
                canonical_url: canon_url,
                norm_text,
                tokens,
                raw_text: r.title_or_text.clone(),
                publishers: pubs,
                raw_count: 1,
            });
        }
    }

    if clusters.is_empty() {
        return NewsVelocityStats {
            status: MetricStatus::Missing,
            reason: Some("no valid headlines after normalization".to_string()),
            as_of: None,
            baseline_source: Some(baseline_source.to_string()),
            sample_days: 0,
            confidence_flag: None,
            unique_clusters_3d: None,
            raw_articles_3d: None,
            syndication_ratio_3d: None,
            distinct_publishers_3d: None,
            median_90d_3d_clusters: None,
            ratio_3d_to_90d_median: None,
            percentile_90d: None,
            log_mad_z: None,
            poisson_tail_p: None,
            dominant_event_type: None,
            catalyst_share_pct: None,
            event_breakdown_3d: None,
        };
    }

    let earliest_ts = clusters.iter().map(|c| c.published_at).min().unwrap_or(now_ts);
    let latest_ts = clusters.iter().map(|c| c.published_at).max().unwrap_or(now_ts);
    let as_of = DateTime::from_timestamp(latest_ts, 0).map(|dt| dt.format("%Y-%m-%d").to_string());

    // For full-archive Finnhub sync (90d queried), sample_days is full 90 if span >= 30d or finnhub covers >= 30d;
    // for local RSS accumulation, sample_days is strictly the observed span in calendar days.
    let observed_span_days = ((now_ts - earliest_ts).max(0) / 86_400) as usize + 1;
    let sample_days = observed_span_days.min(90);

    // Non-overlapping 72h blocks aligned to now; the current block is excluded from baseline.
    let window_secs = 3 * 86_400;
    let window_len = sample_days.clamp(3, 90);
    let baseline_window_count = (window_len / 3).saturating_sub(1);
    let mut baseline_3d: Vec<f64> = Vec::with_capacity(baseline_window_count);
    for block in 1..=baseline_window_count {
        let end = now_ts - block as i64 * window_secs;
        let start = end - window_secs;
        let count = clusters
            .iter()
            .filter(|c| c.published_at >= start && c.published_at < end)
            .count();
        baseline_3d.push(count as f64);
    }

    // Trailing 72h exact cluster subset for publisher/syndication/catalyst metrics
    let cutoff_3d = now_ts - window_secs;
    let recent_clusters: Vec<&StoryCluster> = clusters
        .iter()
        .filter(|c| c.published_at >= cutoff_3d && c.published_at <= now_ts)
        .collect();
    let unique_clusters_3d = recent_clusters.len();
    let raw_articles_3d: usize = recent_clusters.iter().map(|c| c.raw_count).sum();
    let syndication_ratio_3d = round2(raw_articles_3d as f64 / unique_clusters_3d.max(1) as f64);
    let mut pubs_3d: BTreeSet<&str> = BTreeSet::new();
    let mut breakdown = EventBreakdown3d::default();
    for c in &recent_clusters {
        for p in &c.publishers {
            pubs_3d.insert(p.as_str());
        }
        match classify_headline_event_type(&c.raw_text, &c.day, recent_8k_dates_items) {
            "earnings_guidance" => breakdown.earnings_guidance += 1,
            "ma_corporate_action" => breakdown.ma_corporate_action += 1,
            "regulatory_legal" => breakdown.regulatory_legal += 1,
            "executive_obituary_cultural" => breakdown.executive_obituary_cultural += 1,
            "analyst_action" => breakdown.analyst_action += 1,
            _ => breakdown.unclassified_narrative += 1,
        }
    }
    let distinct_publishers_3d = pubs_3d.len();

    let (dominant_event_type, catalyst_share_pct) = if unique_clusters_3d > 0 {
        let cats = [
            ("earnings_guidance", breakdown.earnings_guidance),
            ("ma_corporate_action", breakdown.ma_corporate_action),
            ("regulatory_legal", breakdown.regulatory_legal),
            ("executive_obituary_cultural", breakdown.executive_obituary_cultural),
            ("analyst_action", breakdown.analyst_action),
            ("unclassified_narrative", breakdown.unclassified_narrative),
        ];
        let dom = cats
            .iter()
            .max_by_key(|(_, cnt)| *cnt)
            .map(|(name, _)| (*name).to_string());
        let non_unclass = unique_clusters_3d.saturating_sub(breakdown.unclassified_narrative);
        let share = round2((non_unclass as f64 / unique_clusters_3d as f64) * 100.0);
        (dom, Some(share))
    } else {
        (None, None)
    };

    let median_90d = median(&baseline_3d).unwrap_or(0.0);
    let ratio_3d = round2(unique_clusters_3d as f64 / median_90d.max(1.0));

    let meets_guard = sample_days >= NEWS_VELOCITY_MIN_SAMPLE_DAYS && baseline_3d.len() >= 10;
    let (status, reason, confidence_flag, percentile_90d, log_mad_z, poisson_tail_p) =
        if !meets_guard {
            (
                MetricStatus::Thin,
                Some(format!(
                    "sample_days ({sample_days}) below {NEWS_VELOCITY_MIN_SAMPLE_DAYS}-day guard"
                )),
                Some("thin_baseline".to_string()),
                None,
                None,
                None,
            )
        } else {
            let pctl = empirical_percentile(&baseline_3d, unique_clusters_3d as f64);

            // Variance-stabilized log-MAD z-score with Iglewicz-Hoaglin zero-MAD fallback
            let y: Vec<f64> = baseline_3d.iter().map(|v| (1.0 + v).ln()).collect();
            let med_y = median(&y).unwrap_or(0.0);
            let abs_devs: Vec<f64> = y.iter().map(|v| (v - med_y).abs()).collect();
            let mad_y = median(&abs_devs).unwrap_or(0.0);
            let scale = if mad_y > 1e-9 {
                1.4826 * mad_y
            } else {
                let mean_ad = abs_devs.iter().sum::<f64>() / abs_devs.len().max(1) as f64;
                (1.2533 * mean_ad).max(0.25)
            };
            let y_now = (1.0 + unique_clusters_3d as f64).ln();
            let z = round2((y_now - med_y) / scale);

            // Exact Poisson upper-tail p-value using 5%-upper-trimmed baseline lambda
            let lambda = upper_trimmed_mean(&baseline_3d, 0.05).max(0.15);
            let p_pois = round4(poisson_upper_tail(unique_clusters_3d, lambda));

            let conf = if unique_clusters_3d < 4 || distinct_publishers_3d < 2 {
                "low_volume_floor"
            } else {
                "high"
            };
            (
                MetricStatus::Ok,
                None,
                Some(conf.to_string()),
                pctl,
                Some(z),
                Some(p_pois),
            )
        };

    NewsVelocityStats {
        status,
        reason,
        as_of,
        baseline_source: Some(baseline_source.to_string()),
        sample_days,
        confidence_flag,
        unique_clusters_3d: Some(unique_clusters_3d),
        raw_articles_3d: Some(raw_articles_3d),
        syndication_ratio_3d: Some(syndication_ratio_3d),
        distinct_publishers_3d: Some(distinct_publishers_3d),
        median_90d_3d_clusters: Some(round2(median_90d)),
        ratio_3d_to_90d_median: Some(ratio_3d),
        percentile_90d,
        log_mad_z,
        poisson_tail_p,
        dominant_event_type,
        catalyst_share_pct,
        event_breakdown_3d: Some(breakdown),
    }
}

/// Deterministic 6-class catalyst event classifier with SEC 8-K item cross-check within ±2 days.
pub fn classify_headline_event_type(
    headline: &str,
    headline_day: &str,
    recent_8k_dates_items: &[(String, String)],
) -> &'static str {
    let low = headline.to_lowercase();

    // Cross-check SEC 8-K items within ±2 days when headline mentions filing/SEC/results/agreement
    let h_date = NaiveDate::parse_from_str(headline_day, "%Y-%m-%d").ok();
    let has_nearby_8k_item = |code: &str| -> bool {
        let Some(hd) = h_date else { return false };
        recent_8k_dates_items.iter().any(|(f_date, text)| {
            NaiveDate::parse_from_str(f_date, "%Y-%m-%d")
                .map(|fd| (hd - fd).num_days().abs() <= 2 && text.contains(code))
                .unwrap_or(false)
        })
    };

    // 1. Earnings / Guidance
    if contains_any_word(
        &low,
        &[
            "earnings",
            "eps",
            "quarterly results",
            "revenue beat",
            "revenue miss",
            "revenue tops",
            "guidance",
            "outlook",
            "forecast",
            "same-store sales",
            "comp sales",
            "preliminary results",
            "10-q",
            "10-k",
            "q1 ",
            "q2 ",
            "q3 ",
            "q4 ",
        ],
    ) || (has_nearby_8k_item("2.02") && (low.contains("quarter") || low.contains("revenue") || low.contains("profit")))
    {
        return "earnings_guidance";
    }

    // 2. M&A / Corporate Action
    if contains_any_word(
        &low,
        &[
            "acquire",
            "acquires",
            "acquired",
            "acquisition",
            "merger",
            "buyout",
            "takeover",
            "tender offer",
            "spin-off",
            "spinoff",
            "divest",
            "going private",
            "stock split",
            "reverse split",
            "buyback",
            "share repurchase",
            "special dividend",
            "dividend hike",
            "dividend cut",
            "secondary offering",
            "shelf offering",
            "convertible notes",
            "chapter 11",
            "bankruptcy",
            "restructuring",
        ],
    ) {
        return "ma_corporate_action";
    }

    // 3. Regulatory / Legal
    if contains_any_word(
        &low,
        &[
            "sec ",
            "ftc ",
            "doj ",
            "fda ",
            "cfpb",
            "antitrust",
            "subpoena",
            "investigation",
            "probe",
            "lawsuit",
            "litigation",
            "class action",
            "settlement",
            "fined",
            "penalty",
            "recall",
            "warning letter",
            "pdufa",
            "clinical trial",
            "phase 3",
            "phase 2",
            "fda approval",
            "tariff",
            "export control",
            "sanction",
            "whistleblower",
            "restatement",
            "accounting irregularity",
        ],
    ) || has_nearby_8k_item("4.02")
    {
        return "regulatory_legal";
    }

    // 4. Executive / Obituary / Cultural
    let has_exec = contains_any_word(
        &low,
        &[
            "ceo", "cfo", "cto", "coo", "chairman", "founder", "president", "director", "board",
        ],
    );
    let has_exec_event = contains_any_word(
        &low,
        &[
            "resign",
            "step down",
            "stepping down",
            "ousted",
            "fired",
            "retire",
            "appointed",
            "named ",
            "dies",
            "died",
            "death",
            "obituary",
            "passes away",
            "passed away",
            "passing away",
        ],
    );
    if (has_exec && has_exec_event)
        || contains_any_word(
            &low,
            &[
                "obituary",
                "passes away",
                "passed away",
                "passing away",
                "following his passing",
                "following her passing",
                "on his passing",
                "on her passing",
                "died at",
                "dies at",
                "pay tribute",
                "pays tribute",
                "in memoriam",
                "layoff",
                "job cuts",
                "workforce reduction",
                "strike",
                "unioniz",
                "boycott",
                "backlash",
                "scandal",
                "data breach",
                "cyberattack",
                "ransomware",
                "outage",
            ],
        )
    {
        return "executive_obituary_cultural";
    }

    // 5. Analyst Action / Short Report
    if contains_any_word(
        &low,
        &[
            "upgrade",
            "downgrade",
            "initiates coverage",
            "price target",
            "overweight",
            "underweight",
            "outperform",
            "underperform",
            "equal weight",
            "market perform",
            "reiterates buy",
            "reiterates sell",
            "short seller",
            "short-seller",
            "short report",
        ],
    ) {
        return "analyst_action";
    }

    "unclassified_narrative"
}

fn contains_any_word(haystack: &str, patterns: &[&str]) -> bool {
    patterns.iter().any(|p| haystack.contains(p))
}

fn canonicalize_news_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let no_frag = trimmed.split('#').next().unwrap_or(trimmed);
    let (base, query) = match no_frag.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (no_frag, None),
    };
    let clean_base = base
        .trim_end_matches('/')
        .replace("://www.", "://")
        .to_lowercase();
    if let Some(q) = query {
        let kept: Vec<&str> = q
            .split('&')
            .filter(|kv| {
                let k = kv.split('=').next().unwrap_or("").to_lowercase();
                !k.starts_with("utm_")
                    && !matches!(k.as_str(), "yptr" | "guccounter" | "ncid" | "cmpid" | "ref")
            })
            .collect();
        if kept.is_empty() {
            Some(clean_base)
        } else {
            Some(format!("{clean_base}?{}", kept.join("&")))
        }
    } else {
        Some(clean_base)
    }
}

fn extract_publisher_name(title_or_text: &str, fallback_source: &str) -> String {
    let s = title_or_text.trim();
    if s.starts_with('[')
        && let Some(end) = s.find("] ")
    {
        let p = s[1..end].trim();
        if !p.is_empty() {
            return p.to_lowercase();
        }
    }
    if let Some(idx) = s.rfind(" - ") {
        let suffix = s[idx + 3..].trim();
        if !suffix.is_empty() && suffix.len() <= 45 && !suffix.contains('?') {
            return suffix.to_lowercase();
        }
    }
    fallback_source.to_lowercase()
}

fn upper_trimmed_mean(values: &[f64], trim_frac: f64) -> f64 {
    let mut clean: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if clean.is_empty() {
        return 0.0;
    }
    clean.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let drop_top = ((clean.len() as f64) * trim_frac).floor() as usize;
    let keep = clean.len().saturating_sub(drop_top).max(1);
    clean[..keep].iter().sum::<f64>() / keep as f64
}

/// Computes exact Poisson upper-tail probability `P(X >= k | lambda)` safely without overflow.
pub fn poisson_upper_tail(k: usize, lambda: f64) -> f64 {
    if k == 0 {
        return 1.0;
    }
    if !lambda.is_finite() || lambda <= 0.0 {
        return 0.0;
    }
    let mut term = (-lambda).exp();
    let mut cdf = term;
    for i in 1..k {
        term *= lambda / (i as f64);
        cdf += term;
        if cdf >= 1.0 {
            return 0.0;
        }
    }
    (1.0 - cdf).clamp(0.0, 1.0)
}

/// Computes ApeWisdom retail chatter statistics with guarded 90-day empirical percentile.
/// Any date present in `global_sync_dates` without a row for this ticker is treated as
/// `mentions_24h = 0` (outside the top-200), preventing stalled `sample_days`, survivorship bias,
/// and stale spike flags once chatter subsides.
pub fn compute_retail_chatter_stats(
    rows: &[RetailChatterRecord],
    global_sync_dates: &[String],
    sync_succeeded: bool,
) -> RetailChatterStats {
    let mut all_dates: BTreeSet<&str> = BTreeSet::new();
    for d in global_sync_dates {
        if !d.is_empty() {
            all_dates.insert(d.as_str());
        }
    }
    let mut by_date: BTreeMap<&str, &RetailChatterRecord> = BTreeMap::new();
    for r in rows {
        if !r.trade_date.is_empty() {
            all_dates.insert(r.trade_date.as_str());
            by_date.insert(r.trade_date.as_str(), r);
        }
    }

    let Some(&latest_date) = all_dates.iter().next_back() else {
        return if sync_succeeded {
            RetailChatterStats {
                status: MetricStatus::Ok,
                reason: Some("not in ApeWisdom top-200 discussed stocks".to_string()),
                as_of: Some(Utc::now().format("%Y-%m-%d").to_string()),
                source: Some("apewisdom".to_string()),
                sample_days: 0,
                rank: None,
                rank_24h_ago: None,
                mentions_24h: Some(0),
                mentions_24h_ago: None,
                upvotes_24h: None,
                percentile_90d: None,
            }
        } else {
            RetailChatterStats {
                status: MetricStatus::Missing,
                reason: Some("no ApeWisdom retail chatter cached".to_string()),
                as_of: None,
                source: Some("apewisdom".to_string()),
                sample_days: 0,
                rank: None,
                rank_24h_ago: None,
                mentions_24h: None,
                mentions_24h_ago: None,
                upvotes_24h: None,
                percentile_90d: None,
            }
        };
    };

    let sample_days = all_dates.len();
    let mentions_series: Vec<f64> = all_dates
        .iter()
        .map(|d| {
            by_date
                .get(d)
                .and_then(|r| r.mentions_24h)
                .unwrap_or(0) as f64
        })
        .collect();

    if let Some(latest) = by_date.get(latest_date) {
        let percentile_90d = if sample_days >= RETAIL_CHATTER_MIN_SAMPLE_DAYS {
            latest
                .mentions_24h
                .and_then(|m| empirical_percentile(&mentions_series, m as f64))
        } else {
            None
        };

        let reason = if sample_days < RETAIL_CHATTER_MIN_SAMPLE_DAYS {
            Some(format!(
                "rank/mentions live; 90d percentile nulled until {RETAIL_CHATTER_MIN_SAMPLE_DAYS} daily snapshots accumulate ({sample_days}d)"
            ))
        } else {
            None
        };

        RetailChatterStats {
            status: MetricStatus::Ok,
            reason,
            as_of: Some(latest.trade_date.clone()),
            source: Some(latest.source.clone()),
            sample_days,
            rank: latest.rank,
            rank_24h_ago: latest.rank_24h_ago,
            mentions_24h: latest.mentions_24h,
            mentions_24h_ago: latest.mentions_24h_ago,
            upvotes_24h: latest.upvotes_24h,
            percentile_90d,
        }
    } else {
        let percentile_90d = if sample_days >= RETAIL_CHATTER_MIN_SAMPLE_DAYS {
            empirical_percentile(&mentions_series, 0.0)
        } else {
            None
        };
        let reason = if sample_days < RETAIL_CHATTER_MIN_SAMPLE_DAYS {
            Some(format!(
                "not in ApeWisdom top-200 discussed stocks; 90d percentile nulled until {RETAIL_CHATTER_MIN_SAMPLE_DAYS} daily snapshots accumulate ({sample_days}d)"
            ))
        } else {
            Some("not in ApeWisdom top-200 discussed stocks".to_string())
        };

        RetailChatterStats {
            status: MetricStatus::Ok,
            reason,
            as_of: Some(latest_date.to_string()),
            source: Some("apewisdom".to_string()),
            sample_days,
            rank: None,
            rank_24h_ago: None,
            mentions_24h: Some(0),
            mentions_24h_ago: None,
            upvotes_24h: None,
            percentile_90d,
        }
    }
}

/// Computes valuation multiples, 5-year historical percentiles/medians, and capital-return metrics
/// combining SEC EDGAR XBRL actuals with Finnhub free `/stock/profile2` & `/stock/metric`.
pub fn compute_valuation_stats(
    quote: Option<&MarketQuoteRecord>,
    val_cache: Option<&CompanyValuationRecord>,
    xbrl_rows: &[SecXbrlQuarterRecord],
) -> ValuationStats {
    if quote.is_none() && val_cache.is_none() && xbrl_rows.is_empty() {
        return ValuationStats {
            status: MetricStatus::Missing,
            reason: Some("no quote, SEC XBRL, or Finnhub valuation metrics cached".to_string()),
            as_of: None,
            sources: Vec::new(),
            confidence_flag: None,
            market_cap_usd: None,
            enterprise_value_usd: None,
            pe_ttm: None,
            pe_ttm_5y_median: None,
            pe_ttm_5y_pctl: None,
            forward_pe: None,
            pb: None,
            pb_5y_median: None,
            pb_5y_pctl: None,
            ev_ebitda: None,
            ev_ebitda_5y_median: None,
            ev_ebitda_5y_pctl: None,
            fcf_yield_pct: None,
            operating_margin_ttm_pct: None,
            net_cash_pct_mcap: None,
            gross_buyback_yield_pct: None,
            net_diluted_share_chg_yoy_pct: None,
            week_52_high_usd: None,
            week_52_low_usd: None,
        };
    }

    let mut sources: Vec<String> = Vec::new();
    if !xbrl_rows.is_empty() {
        sources.push("sec_xbrl".to_string());
    }
    if val_cache.is_some() {
        sources.push("finnhub".to_string());
    }

    let quarterly: Vec<&SecXbrlQuarterRecord> = xbrl_rows
        .iter()
        .filter(|r| r.fiscal_period != "FY")
        .collect();
    let annual: Vec<&SecXbrlQuarterRecord> = xbrl_rows
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .collect();

    let latest_q = quarterly.first().copied().or_else(|| annual.first().copied());
    let xbrl_ccy = latest_q
        .and_then(|q| q.currency.as_deref())
        .unwrap_or("USD")
        .to_uppercase();
    let is_currency_mismatch = xbrl_ccy != "USD";

    let ttm_sum = |extract: fn(&SecXbrlQuarterRecord) -> Option<f64>| -> Option<f64> {
        let latest_fy = annual.first();
        let latest_quarter = quarterly.first();
        let prefer_fy = match (latest_fy, latest_quarter) {
            (Some(fy), Some(q)) => {
                fy.period_end > q.period_end
                    || (fy.period_end == q.period_end && q.fiscal_period != "Q4")
            }
            (Some(_), None) => true,
            _ => false,
        };
        if prefer_fy {
            return latest_fy.and_then(|fy| extract(fy));
        }

        let four: Vec<&&SecXbrlQuarterRecord> = quarterly.iter().take(4).collect();
        let consecutive = four.len() == 4
            && four.windows(2).all(|pair| {
                match (
                    NaiveDate::parse_from_str(&pair[0].period_end, "%Y-%m-%d"),
                    NaiveDate::parse_from_str(&pair[1].period_end, "%Y-%m-%d"),
                ) {
                    (Ok(newer), Ok(older)) => (60..=115).contains(&(newer - older).num_days()),
                    _ => false,
                }
            })
            && match (
                NaiveDate::parse_from_str(&four[0].period_end, "%Y-%m-%d"),
                NaiveDate::parse_from_str(&four[3].period_end, "%Y-%m-%d"),
            ) {
                // Four consecutive quarter-ends span three quarter gaps (~273 days;
                // 245..=300 tolerates 52/53-week fiscal calendars).
                (Ok(newest), Ok(oldest)) => {
                    (245..=300).contains(&(newest - oldest).num_days())
                }
                _ => false,
            };
        if consecutive {
            let vals: Vec<f64> = four.iter().filter_map(|r| extract(r)).collect();
            if vals.len() == 4 {
                return Some(vals.iter().sum());
            }
        }

        let fy_is_recent = match (latest_fy, latest_quarter) {
            (Some(fy), Some(q)) => match (
                NaiveDate::parse_from_str(&fy.period_end, "%Y-%m-%d"),
                NaiveDate::parse_from_str(&q.period_end, "%Y-%m-%d"),
            ) {
                (Ok(fy_date), Ok(q_date)) => (q_date - fy_date).num_days() <= 400,
                _ => false,
            },
            (Some(_), None) => true,
            _ => false,
        };
        if fy_is_recent {
            latest_fy.and_then(|fy| extract(fy))
        } else {
            None
        }
    };

    let ttm_rev = ttm_sum(|r| r.revenue_usd);
    let ttm_opinc = ttm_sum(|r| r.operating_income_usd);
    let ttm_da = ttm_sum(|r| r.da_usd);
    let ttm_ni = ttm_sum(|r| r.net_income_usd);
    let ttm_ocf = ttm_sum(|r| r.ocf_usd);
    let ttm_capex = ttm_sum(|r| r.capex_usd);
    let ttm_buybacks = ttm_sum(|r| r.buybacks_usd);
    let ttm_fcf = match (ttm_ocf, ttm_capex) {
        (Some(ocf), Some(capex)) => Some(ocf - capex.abs()),
        _ => None,
    };

    let latest_bs = quarterly
        .iter()
        .chain(annual.iter())
        .find(|r| r.cash_st_inv_usd.is_some() || r.total_debt_usd.is_some() || r.equity_usd.is_some())
        .copied();
    let cash_st = latest_bs.and_then(|b| b.cash_st_inv_usd);
    let total_debt = latest_bs.and_then(|b| b.total_debt_usd);
    let equity = latest_bs.and_then(|b| b.equity_usd);
    let latest_shares = quarterly
        .first()
        .and_then(|q| q.diluted_shares)
        .or_else(|| annual.first().and_then(|a| a.diluted_shares));

    // YoY diluted share count reduction/dilution %
    let quarterly_yoy = quarterly.first().and_then(|cur| {
        let cur_sh = cur.diluted_shares.filter(|v| *v > 0.0)?;
        let cur_year: i32 = cur.period_end.get(..4)?.parse().ok()?;
        let prior = quarterly.iter().skip(1).find(|p| {
            p.fiscal_period == cur.fiscal_period
                && p.period_end
                    .get(..4)
                    .and_then(|y| y.parse::<i32>().ok())
                    .map(|py| py == cur_year - 1)
                    .unwrap_or(false)
        })?;
        let prev_sh = prior.diluted_shares.filter(|v| *v > 0.0)?;
        Some(round2(((cur_sh - prev_sh) / prev_sh) * 100.0))
    });
    let net_diluted_share_chg_yoy_pct = quarterly_yoy.or_else(|| {
        let cur = annual.first()?;
        let cur_sh = cur.diluted_shares.filter(|v| *v > 0.0)?;
        let cur_year: i32 = cur.period_end.get(..4)?.parse().ok()?;
        let prior = annual.iter().skip(1).find(|p| {
            p.period_end
                .get(..4)
                .and_then(|y| y.parse::<i32>().ok())
                .map(|py| py == cur_year - 1)
                .unwrap_or(false)
        })?;
        let prev_sh = prior.diluted_shares.filter(|v| *v > 0.0)?;
        Some(round2(((cur_sh - prev_sh) / prev_sh) * 100.0))
    });

    let finnhub_mcap = val_cache.and_then(|v| v.market_cap_usd).filter(|v| *v > 0.0);
    let implied_xbrl_mcap = match (quote.map(|q| q.price), latest_shares) {
        (Some(px), Some(sh)) if px > 0.0 && sh > 0.0 => Some(px * sh),
        _ => None,
    };

    let mut confidence_flag: Option<String> = None;
    let mut notes: Vec<String> = Vec::new();

    if let (Some(fm), Some(im)) = (finnhub_mcap, implied_xbrl_mcap)
        && ((im / fm) - 1.0).abs() > 0.15
    {
        confidence_flag = Some("share_class_or_adr_mismatch".to_string());
        notes.push("price*XBRL_shares diverges >15% from consolidated market cap (multi-class or ADR); using consolidated market cap".to_string());
    }
    if is_currency_mismatch {
        confidence_flag = Some("currency_mismatch".to_string());
        notes.push(format!(
            "SEC XBRL reports in {xbrl_ccy} (non-USD); suppressing raw USD/FX ratio division and deferring to Finnhub normalized multiples"
        ));
    }

    let market_cap_usd = finnhub_mcap.or(implied_xbrl_mcap);

    let is_financial_sector = val_cache
        .and_then(|v| v.finnhub_industry.as_deref())
        .map(|ind| {
            let l = ind.to_lowercase();
            l.contains("bank")
                || l.contains("insurance")
                || l.contains("financial")
                || l.contains("reit")
                || l.contains("real estate")
        })
        .unwrap_or(false);

    let missing_debt_for_ev = !is_currency_mismatch
        && market_cap_usd.is_some()
        && cash_st.is_some()
        && total_debt.is_none();
    if missing_debt_for_ev {
        notes.push(
            "total debt unavailable in SEC XBRL; enterprise value and net cash omitted".to_string(),
        );
    }

    let enterprise_value_usd = if !is_currency_mismatch {
        match (market_cap_usd, total_debt, cash_st) {
            (Some(mc), Some(debt), Some(cash)) => Some(round2(mc + debt - cash)),
            _ => None,
        }
    } else {
        None
    };

    // Multiples: prefer Finnhub normalized when available or non-USD, else compute entity-level from XBRL
    let xbrl_pe = if !is_currency_mismatch {
        match (market_cap_usd, ttm_ni) {
            (Some(mc), Some(ni)) if ni > 0.0 => {
                let pe = mc / ni;
                if pe <= 200.0 {
                    Some(round2(pe))
                } else {
                    None
                }
            }
            _ => None,
        }
    } else {
        None
    };
    let pe_ttm = val_cache
        .and_then(|v| v.pe_ttm)
        .filter(|v| *v > 0.0 && *v <= 200.0)
        .map(round2)
        .or(xbrl_pe);

    let forward_pe = val_cache
        .and_then(|v| v.forward_pe)
        .filter(|v| *v > 0.0 && *v <= 200.0)
        .map(round2);

    let mut pb = None;
    if !is_currency_mismatch
        && let Some(eq) = equity
    {
        if eq <= 0.0 {
            if confidence_flag.is_none() {
                confidence_flag = Some("negative_book_equity".to_string());
            }
            notes.push("negative book equity; P/B nulled".to_string());
        } else if let Some(mc) = market_cap_usd {
            let multiple = mc / eq;
            pb = (multiple > 0.0 && multiple <= 200.0).then(|| round2(multiple));
        }
    }
    if pb.is_none() && confidence_flag.as_deref() != Some("negative_book_equity") {
        pb = val_cache
            .and_then(|v| v.pb_annual)
            .filter(|v| *v > 0.0 && *v <= 200.0)
            .map(round2);
    }

    let ev_ebitda = if is_financial_sector {
        notes.push("financial/REIT sector excluded from EV/EBITDA".to_string());
        None
    } else {
        let xbrl_ev_ebitda = if !is_currency_mismatch {
            match (enterprise_value_usd, ttm_opinc, ttm_da) {
                (Some(ev), Some(op), Some(da)) if ev > 0.0 && (op + da) > 0.0 => {
                    let multiple = ev / (op + da);
                    (multiple <= 200.0).then(|| round2(multiple))
                }
                _ => None,
            }
        } else {
            None
        };
        xbrl_ev_ebitda.or_else(|| {
            val_cache
                .and_then(|v| v.ev_to_ebitda_ttm)
                .filter(|v| *v > 0.0 && *v <= 200.0)
                .map(round2)
        })
    };

    let fcf_yield_pct = if !is_currency_mismatch {
        match (ttm_fcf, market_cap_usd) {
            (Some(fcf), Some(mc)) if mc > 0.0 => Some(round2((fcf / mc) * 100.0)),
            _ => val_cache
                .and_then(|v| v.ev_to_fcf_ttm)
                .filter(|v| *v > 0.0)
                .map(|mult| round2(100.0 / mult)),
        }
    } else {
        val_cache
            .and_then(|v| v.ev_to_fcf_ttm)
            .filter(|v| *v > 0.0)
            .map(|mult| round2(100.0 / mult))
    };

    let operating_margin_ttm_pct = match (ttm_opinc, ttm_rev) {
        (Some(op), Some(rev)) if rev > 0.0 => Some(round2((op / rev) * 100.0)),
        _ => val_cache
            .and_then(|v| v.operating_margin_ttm_pct)
            .map(round2),
    };

    let net_cash_pct_mcap = if !is_currency_mismatch {
        match (cash_st, total_debt, market_cap_usd) {
            (Some(cash), Some(debt), Some(mc)) if mc > 0.0 => {
                Some(round2(((cash - debt) / mc) * 100.0))
            }
            _ => None,
        }
    } else {
        None
    };

    let gross_buyback_yield_pct = if !is_currency_mismatch {
        match (ttm_buybacks, market_cap_usd) {
            (Some(bb), Some(mc)) if mc > 0.0 && bb >= 0.0 => Some(round2((bb / mc) * 100.0)),
            _ => None,
        }
    } else {
        None
    };

    // 5-year historical medians & percentiles from Finnhub series (guarded by >= 4 points)
    let series: FinnhubMetricSeries = val_cache
        .and_then(|v| v.series_json.as_deref())
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();

    let (pe_ttm_5y_median, pe_ttm_5y_pctl) = compute_series_5y_stats(&series.pe, pe_ttm);
    let (pb_5y_median, pb_5y_pctl) = compute_series_5y_stats(&series.pb, pb);
    let (ev_ebitda_5y_median, ev_ebitda_5y_pctl) =
        compute_series_5y_stats(&series.ev_ebitda, ev_ebitda);

    let has_any_multiple = pe_ttm.is_some()
        || forward_pe.is_some()
        || pb.is_some()
        || ev_ebitda.is_some()
        || fcf_yield_pct.is_some()
        || operating_margin_ttm_pct.is_some();

    let status = if !has_any_multiple {
        MetricStatus::Thin
    } else if is_currency_mismatch && val_cache.is_none() {
        MetricStatus::Suspect
    } else {
        MetricStatus::Ok
    };

    let week_52_high_usd = val_cache.and_then(|v| v.week_52_high).map(round2);
    let week_52_low_usd = val_cache.and_then(|v| v.week_52_low).map(round2);
    if let (Some(px), Some(lo), Some(hi)) = (
        quote.map(|q| q.price).filter(|v| *v > 0.0),
        week_52_low_usd.filter(|v| *v > 0.0),
        week_52_high_usd.filter(|v| *v > 0.0),
    ) && (px * 3.0 < lo || px > hi * 3.0)
    {
        if confidence_flag.is_none() {
            confidence_flag = Some("share_class_or_adr_mismatch".to_string());
        }
        notes.push(format!(
            "Finnhub 52w range (${lo}..${hi}) diverges >3x from quote price (${px:.2}); Finnhub per-share metrics (52w range/EPS) may reflect another share class"
        ));
    }

    let as_of = quote
        .and_then(|q| q.quote_ts.or(Some(q.updated_at)))
        .and_then(|ts| DateTime::from_timestamp(ts, 0))
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .or_else(|| latest_q.map(|q| q.period_end.clone()));

    ValuationStats {
        status,
        reason: if notes.is_empty() {
            if status == MetricStatus::Thin {
                Some("partial valuation inputs; configure FINNHUB_API_KEY for full multiples & 5y series".to_string())
            } else {
                None
            }
        } else {
            Some(notes.join("; "))
        },
        as_of,
        sources,
        confidence_flag: confidence_flag.or_else(|| {
            if status == MetricStatus::Ok {
                Some("high".to_string())
            } else {
                None
            }
        }),
        market_cap_usd: market_cap_usd.map(round2),
        enterprise_value_usd,
        pe_ttm,
        pe_ttm_5y_median,
        pe_ttm_5y_pctl,
        forward_pe,
        pb,
        pb_5y_median,
        pb_5y_pctl,
        ev_ebitda,
        ev_ebitda_5y_median,
        ev_ebitda_5y_pctl,
        fcf_yield_pct,
        operating_margin_ttm_pct,
        net_cash_pct_mcap,
        gross_buyback_yield_pct,
        net_diluted_share_chg_yoy_pct,
        week_52_high_usd,
        week_52_low_usd,
    }
}

fn compute_series_5y_stats(
    series: &[(String, f64)],
    current: Option<f64>,
) -> (Option<f64>, Option<f64>) {
    let dropped = series
        .iter()
        .filter(|(_, v)| !v.is_finite() || *v <= 0.0 || *v > 200.0)
        .count();
    if dropped * 4 >= series.len() {
        return (None, None);
    }
    let vals: Vec<f64> = series
        .iter()
        .map(|(_, v)| *v)
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= 200.0)
        .collect();
    if vals.len() < VALUATION_MIN_HISTORY_POINTS {
        return (None, None);
    }
    let med = median(&vals).map(round2);
    let pctl = current
        .filter(|c| c.is_finite() && *c > 0.0 && *c <= 200.0)
        .and_then(|c| empirical_percentile(&vals, c));
    (med, pctl)
}

/// Computes longitudinal consensus EPS revision velocity from locally persisted Finnhub calendar snapshots.
pub fn compute_eps_revision_stats(
    snapshots: &[EpsEstimateSnapshotRecord],
    target_period: Option<&str>,
) -> EpsRevisionStats {
    let Some(latest) = snapshots.last() else {
        return EpsRevisionStats {
            status: MetricStatus::Missing,
            reason: Some("no consensus EPS snapshots cached yet".to_string()),
            as_of: None,
            target_period: target_period.map(String::from),
            eps_current_usd: None,
            rev_30d_pct: None,
            rev_90d_pct: None,
            confidence_flag: None,
            snapshot_days: 0,
        };
    };

    let latest_date = NaiveDate::parse_from_str(&latest.captured_date, "%Y-%m-%d").ok();
    let earliest_date = snapshots
        .first()
        .and_then(|s| NaiveDate::parse_from_str(&s.captured_date, "%Y-%m-%d").ok());
    let span_days = match (earliest_date, latest_date) {
        (Some(a), Some(b)) => (b - a).num_days().max(0) as usize,
        _ => 0,
    };

    let find_prior = |days_ago: i64| -> Option<&EpsEstimateSnapshotRecord> {
        let ld = latest_date?;
        let target = ld - Duration::days(days_ago);
        snapshots
            .iter()
            .filter_map(|s| {
                let d = NaiveDate::parse_from_str(&s.captured_date, "%Y-%m-%d").ok()?;
                let diff = (d - target).num_days().abs();
                if diff <= 7 && d < ld {
                    Some((diff, s))
                } else {
                    None
                }
            })
            .min_by_key(|(diff, _)| *diff)
            .map(|(_, s)| s)
    };

    let mut near_zero_guard = false;
    let calc_rev = |prior: Option<&EpsEstimateSnapshotRecord>, guard: &mut bool| -> Option<f64> {
        let p = prior?.eps_estimate;
        if p.abs() < 0.10 || (p.signum() != latest.eps_estimate.signum() && p != 0.0) {
            *guard = true;
            return None;
        }
        Some(round2(((latest.eps_estimate - p) / p.abs()) * 100.0))
    };

    let rev_30d_pct = calc_rev(find_prior(30), &mut near_zero_guard);
    let rev_90d_pct = calc_rev(find_prior(90), &mut near_zero_guard);

    let (status, reason, conf) = if span_days < EPS_REVISION_MIN_SPAN_DAYS {
        (
            MetricStatus::Thin,
            Some(format!(
                "local EPS revision history accumulating ({span_days}d span; requires >={EPS_REVISION_MIN_SPAN_DAYS}d)"
            )),
            "accumulating_history",
        )
    } else if near_zero_guard {
        (
            MetricStatus::Ok,
            Some("prior EPS estimate near zero (<$0.10) or crossed zero; revision % nulled".to_string()),
            "near_zero_eps_denominator",
        )
    } else if rev_30d_pct.is_none() && rev_90d_pct.is_none() {
        (
            MetricStatus::Thin,
            Some("no prior EPS snapshot within 30d±7d or 90d±7d window".to_string()),
            "accumulating_history",
        )
    } else {
        (MetricStatus::Ok, None, "high")
    };

    EpsRevisionStats {
        status,
        reason,
        as_of: Some(latest.captured_date.clone()),
        target_period: Some(latest.target_period.clone()),
        eps_current_usd: Some(round4(latest.eps_estimate)),
        rev_30d_pct,
        rev_90d_pct,
        confidence_flag: Some(conf.to_string()),
        snapshot_days: snapshots.len(),
    }
}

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
