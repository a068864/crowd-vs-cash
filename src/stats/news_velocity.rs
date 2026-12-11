use std::collections::BTreeSet;

use chrono::{DateTime, NaiveDate};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::db::repo::TextEvidenceRecord;

use super::{
    MetricStatus, NEWS_VELOCITY_MIN_SAMPLE_DAYS, PercentileBand, classify_percentile_band,
    empirical_percentile, median, round2, round4,
};

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Deterministic 6-class catalyst breakdown of deduplicated story clusters over the trailing 3-day window."
)]
pub struct EventBreakdown3d {
    #[schemars(
        description = "Clusters classified as earnings, revenue prints, or guidance updates."
    )]
    pub earnings_guidance: usize,
    #[schemars(
        description = "Clusters classified as M&A, buybacks, splits, offerings, or restructuring."
    )]
    pub ma_corporate_action: usize,
    #[schemars(
        description = "Clusters classified as SEC/FTC/DOJ/FDA, litigation, tariffs, or restatements."
    )]
    pub regulatory_legal: usize,
    #[schemars(
        description = "Clusters classified as executive turnover, obituaries, layoffs, outages, or cultural scandals."
    )]
    pub executive_obituary_cultural: usize,
    #[schemars(
        description = "Clusters classified as sell-side analyst upgrades/downgrades, price targets, or activist short reports."
    )]
    pub analyst_action: usize,
    #[schemars(
        description = "Clusters with no hard corporate/regulatory catalyst (pure narrative, wrap-ups, or crowd commentary)."
    )]
    pub unclassified_narrative: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Deduplicated multi-source news velocity and anomaly statistics over a homogeneous 90-day baseline with 6-class catalyst classification."
)]
pub struct NewsVelocityStats {
    #[schemars(
        description = "Hygiene status: ok (>=30 baseline days), thin (<30 days; anomaly stats nulled), or missing (no news items cached)."
    )]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest ISO date (YYYY-MM-DD) across baseline news articles.")]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Homogeneous baseline source used for velocity math (e.g. 'finnhub' or 'rss_local')."
    )]
    pub baseline_source: Option<String>,
    #[schemars(description = "Observed calendar-day span of the homogeneous baseline window.")]
    pub sample_days: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Categorical confidence/hygiene flag ('high', 'thin_baseline', 'truncated_baseline', 'low_volume_floor')."
    )]
    pub confidence_flag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Deduplicated canonical story clusters in the trailing 3-calendar-day window."
    )]
    pub unique_clusters_3d: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Raw article count before deduplication in the trailing 3-calendar-day window."
    )]
    pub raw_articles_3d: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Syndication amplification ratio (raw_articles_3d / max(unique_clusters_3d, 1))."
    )]
    pub syndication_ratio_3d: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Number of distinct publishers represented in the trailing 3-day window."
    )]
    pub distinct_publishers_3d: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "90-day empirical median of rolling 3-day deduplicated cluster counts; null when baseline is thin or truncated."
    )]
    pub median_90d_3d_clusters: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Smoothed velocity multiplier: unique_clusters_3d / max(median_90d_3d_clusters, 1.0); null when baseline is thin or truncated."
    )]
    pub ratio_3d_to_90d_median: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Guarded 90-day empirical mid-rank percentile (0..100) of rolling 3-day cluster count; null when sample_days < 30."
    )]
    pub percentile_90d: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Variance-stabilized log(1+count) modified MAD z-score; null when sample_days < 30."
    )]
    pub log_mad_z: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Exact Poisson upper-tail p-value P(X >= unique_clusters_3d | lambda_trimmed); null when sample_days < 30."
    )]
    pub poisson_tail_p: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Dominant catalyst category across trailing 3-day story clusters.")]
    pub dominant_event_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Percentage (0..100%) of trailing 3-day story clusters matching a hard corporate/regulatory/analyst catalyst."
    )]
    pub catalyst_share_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Per-category cluster counts over the trailing 3-day window.")]
    pub event_breakdown_3d: Option<EventBreakdown3d>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "90-day empirical percentile band of trailing 3-day news clusters.")]
    pub percentile_band: Option<PercentileBand>,
}

pub(crate) const STORY_CLUSTER_WINDOW_SECS: i64 = 48 * 3_600;
pub(crate) const STORY_CLUSTER_JACCARD_THRESHOLD: f64 = 0.60;
pub(crate) const STORY_CLUSTER_MIN_TOKENS: usize = 3;
pub(crate) const STORY_CLUSTER_CONTAINMENT_THRESHOLD: f64 = 0.78;

#[derive(Debug, Clone)]
struct StoryCluster {
    published_at: i64,
    latest_article_at: i64,
    day: String,
    canonical_urls: BTreeSet<String>,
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
    collection_started_at: Option<i64>,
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
            percentile_band: None,
        };
    }

    let cutoff_90d = now_ts - 90 * 86_400;
    let mut filtered: Vec<&TextEvidenceRecord> = rows
        .iter()
        .filter(|r| r.published_at >= cutoff_90d && r.published_at <= now_ts + 86_400)
        .collect();
    if filtered.is_empty() {
        return NewsVelocityStats {
            status: MetricStatus::Missing,
            reason: Some("no news items within trailing 90d window".to_string()),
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
            percentile_band: None,
        };
    }
    filtered.sort_by(|a, b| {
        a.published_at
            .cmp(&b.published_at)
            .then_with(|| a.source.cmp(&b.source))
            .then_with(|| a.id.cmp(&b.id))
    });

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
        let stripped = crate::sources::clean_snippet(&r.title_or_text, usize::MAX);
        let cleaned = crate::cli_format::truncate_words(&stripped, 220);
        if cleaned.is_empty() {
            continue;
        }
        let canon_url = r
            .url
            .as_deref()
            .and_then(crate::sources::canonicalize_news_url);
        let pub_name = extract_publisher_name(&stripped, &r.source);
        let (norm_text, tokens) = crate::sources::normalize_headline_tokens(
            &cleaned,
            Some(&sym_low),
            Some(&company_tokens),
            true,
        );
        if norm_text.is_empty() {
            continue;
        }
        let day = DateTime::from_timestamp(r.published_at, 0).map_or_else(
            || "unknown".to_string(),
            |dt| dt.format("%Y-%m-%d").to_string(),
        );

        let mut matched_idx = None;
        for (idx, c) in clusters.iter().enumerate().rev() {
            // `clusters` is non-decreasing in `published_at`; once a cluster starts > 7d earlier,
            // every older cluster also exceeds the 7-day cap.
            if r.published_at - c.published_at > 7 * 86_400 {
                break;
            }
            if (r.published_at - c.latest_article_at).abs() > STORY_CLUSTER_WINDOW_SECS {
                continue;
            }
            let is_match = canon_url
                .as_deref()
                .is_some_and(|u| c.canonical_urls.contains(u))
                || crate::sources::is_duplicate_headline(
                    &c.norm_text,
                    &c.tokens,
                    &norm_text,
                    &tokens,
                    STORY_CLUSTER_JACCARD_THRESHOLD,
                    STORY_CLUSTER_MIN_TOKENS,
                    Some(STORY_CLUSTER_CONTAINMENT_THRESHOLD),
                );
            if is_match {
                matched_idx = Some(idx);
                break;
            }
        }

        if let Some(idx) = matched_idx {
            let c = &mut clusters[idx];
            c.raw_count += 1;
            c.latest_article_at = c.latest_article_at.max(r.published_at);
            c.publishers.insert(pub_name);
            if let Some(u) = canon_url {
                c.canonical_urls.insert(u);
            }
        } else {
            let mut pubs = BTreeSet::new();
            pubs.insert(pub_name);
            let mut canonical_urls = BTreeSet::new();
            if let Some(u) = canon_url {
                canonical_urls.insert(u);
            }
            clusters.push(StoryCluster {
                published_at: r.published_at,
                latest_article_at: r.published_at,
                day,
                canonical_urls,
                norm_text,
                tokens,
                raw_text: cleaned,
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
            percentile_band: None,
        };
    }

    let earliest_ts = clusters
        .iter()
        .map(|c| c.published_at)
        .min()
        .unwrap_or(now_ts);
    let latest_ts = clusters
        .iter()
        .map(|c| c.published_at)
        .max()
        .unwrap_or(now_ts);
    let as_of = DateTime::from_timestamp(latest_ts, 0).map(|dt| dt.format("%Y-%m-%d").to_string());

    // For full-archive Finnhub sync (90d queried), sample_days uses the earliest cached item;
    // for local RSS accumulation, clamp to when local collection started for this ticker.
    let effective_earliest_ts = if baseline_source == "rss_local" {
        collection_started_at.map_or(earliest_ts, |started| earliest_ts.max(started))
    } else {
        earliest_ts
    };
    let observed_span_days = ((now_ts - effective_earliest_ts).max(0) / 86_400) as usize + 1;
    let sample_days = observed_span_days.min(90);

    // Non-overlapping 72h blocks aligned to now; the current block is excluded from baseline.
    let window_secs = 3 * 86_400;
    let window_len = sample_days.clamp(3, 90);
    let baseline_window_count = (window_len / 3).saturating_sub(1);
    let mut baseline_3d: Vec<f64> = Vec::with_capacity(baseline_window_count);
    for block in 1..=baseline_window_count {
        let end = now_ts - block as i64 * window_secs;
        let start = end - window_secs;
        let lo = clusters.partition_point(|c| c.published_at < start);
        let hi = clusters.partition_point(|c| c.published_at < end);
        baseline_3d.push((hi - lo) as f64);
    }

    // Trailing 72h exact cluster subset for publisher/syndication/catalyst metrics
    // (preserve the same +24h clock-skew allowance used when filtering inputs above).
    let cutoff_3d = now_ts - window_secs;
    let max_recent_ts = now_ts + 86_400;
    let lo_recent = clusters.partition_point(|c| c.published_at < cutoff_3d);
    let hi_recent = clusters.partition_point(|c| c.published_at <= max_recent_ts);
    let recent_clusters = &clusters[lo_recent..hi_recent];
    let unique_clusters_3d = recent_clusters.len();
    let raw_articles_3d: usize = recent_clusters.iter().map(|c| c.raw_count).sum();
    let syndication_ratio_3d = round2(raw_articles_3d as f64 / unique_clusters_3d.max(1) as f64);
    let parsed_8k: Vec<(NaiveDate, &str)> = recent_8k_dates_items
        .iter()
        .filter_map(|(f_date, text)| {
            NaiveDate::parse_from_str(f_date, "%Y-%m-%d")
                .ok()
                .map(|fd| (fd, text.as_str()))
        })
        .collect();
    let mut pubs_3d: BTreeSet<&str> = BTreeSet::new();
    let mut breakdown = EventBreakdown3d::default();
    for c in recent_clusters {
        for p in &c.publishers {
            pubs_3d.insert(p.as_str());
        }
        match classify_headline_event_type_parsed(&c.raw_text, &c.day, &parsed_8k) {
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
            (
                "executive_obituary_cultural",
                breakdown.executive_obituary_cultural,
            ),
            ("analyst_action", breakdown.analyst_action),
            ("unclassified_narrative", breakdown.unclassified_narrative),
        ];
        let dom = cats
            .iter()
            // Strict `>` keeps the first (hard-catalyst) category on ties.
            .reduce(|best, cur| if cur.1 > best.1 { cur } else { best })
            .map(|(name, _)| (*name).to_string());
        // Count only hard corporate/regulatory/analyst catalysts (excluding obituaries/cultural
        // and unclassified narrative so obituary spikes cannot self-certify as financial catalysts).
        let hard_catalysts = breakdown.earnings_guidance
            + breakdown.ma_corporate_action
            + breakdown.regulatory_legal
            + breakdown.analyst_action;
        let share = round2((hard_catalysts as f64 / unique_clusters_3d as f64) * 100.0);
        (dom, Some(share))
    } else {
        (None, None)
    };

    // zero-fill: baseline_3d is non-empty here; ratio use below requires > 0
    let median_90d = median(&baseline_3d).unwrap_or(0.0);
    let zero_blocks = baseline_3d.iter().filter(|&&v| v == 0.0).count();
    let nonzero_blocks: Vec<f64> = baseline_3d.iter().copied().filter(|&v| v > 0.0).collect();
    let nonzero_mean = if nonzero_blocks.is_empty() {
        0.0
    } else {
        nonzero_blocks.iter().sum::<f64>() / nonzero_blocks.len() as f64
    };
    let truncated_baseline = !baseline_3d.is_empty()
        && zero_blocks > 0
        && ((zero_blocks * 4 >= baseline_3d.len() && nonzero_mean >= 8.0)
            || (median_90d == 0.0 && nonzero_mean >= 5.0));

    let meets_guard = sample_days >= NEWS_VELOCITY_MIN_SAMPLE_DAYS && baseline_3d.len() >= 9;
    let (
        status,
        reason,
        confidence_flag,
        median_90d_3d_clusters,
        ratio_3d_to_90d_median,
        percentile_90d,
        log_mad_z,
        poisson_tail_p,
    ) = if !meets_guard {
        (
            MetricStatus::Thin,
            Some(format!(
                "sample_days ({sample_days}) below {NEWS_VELOCITY_MIN_SAMPLE_DAYS}-day guard"
            )),
            Some("thin_baseline".to_string()),
            None,
            None,
            None,
            None,
            None,
        )
    } else if truncated_baseline {
        (
            MetricStatus::Thin,
            Some(format!(
                "upstream news baseline has truncation gaps ({zero_blocks}/{} empty 3d windows while active windows average {}); velocity stats nulled",
                baseline_3d.len(),
                round2(nonzero_mean),
            )),
            Some("truncated_baseline".to_string()),
            None,
            None,
            None,
            None,
            None,
        )
    } else {
        // Never substitute a synthetic `median = 1.0` floor when the 90d median is zero;
        // null the ratio instead while retaining percentile, log-MAD z, and Poisson p-value.
        let ratio_3d = (median_90d > 0.0).then(|| round2(unique_clusters_3d as f64 / median_90d));
        let pctl = empirical_percentile(&baseline_3d, unique_clusters_3d as f64);

        // Variance-stabilized log-MAD z-score with Iglewicz-Hoaglin zero-MAD fallback
        let mut scratch: Vec<f64> = baseline_3d.iter().map(|v| (1.0 + v).ln()).collect();
        // zero-fill: baseline_3d is non-empty in this branch; scale guard below rejects mad 0
        let med_y = median(&scratch).unwrap_or(0.0);
        for v in &mut scratch {
            *v = (*v - med_y).abs();
        }
        // zero-fill: as above
        let mad_y = median(&scratch).unwrap_or(0.0);
        let y_now = (1.0 + unique_clusters_3d as f64).ln();
        let z = if mad_y > 1e-9 {
            round2((y_now - med_y) / (1.4826 * mad_y))
        } else {
            // zero-fill: baseline_3d is non-empty so iglewicz_zero_mad_z only fails on non-finite inputs
            round2(crate::stats::math::iglewicz_zero_mad_z(&scratch, y_now - med_y).unwrap_or(0.0))
        };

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
            Some(round2(median_90d)),
            ratio_3d,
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
        median_90d_3d_clusters,
        ratio_3d_to_90d_median,
        percentile_90d,
        log_mad_z,
        poisson_tail_p,
        dominant_event_type,
        catalyst_share_pct,
        event_breakdown_3d: Some(breakdown),
        percentile_band: classify_percentile_band(percentile_90d),
    }
}

/// Deterministic 6-class catalyst event classifier with SEC 8-K item cross-check within ±2 days.
#[must_use]
pub fn classify_headline_event_type(
    headline: &str,
    headline_day: &str,
    recent_8k_dates_items: &[(String, String)],
) -> &'static str {
    let parsed_8k: Vec<(NaiveDate, &str)> = recent_8k_dates_items
        .iter()
        .filter_map(|(f_date, text)| {
            NaiveDate::parse_from_str(f_date, "%Y-%m-%d")
                .ok()
                .map(|fd| (fd, text.as_str()))
        })
        .collect();
    classify_headline_event_type_parsed(headline, headline_day, &parsed_8k)
}

fn classify_headline_event_type_parsed(
    headline: &str,
    headline_day: &str,
    recent_8k_dates_items: &[(NaiveDate, &str)],
) -> &'static str {
    let low = headline.to_lowercase();

    // Cross-check SEC 8-K items within ±2 days when headline mentions filing/SEC/results/agreement
    let h_date = NaiveDate::parse_from_str(headline_day, "%Y-%m-%d").ok();
    let has_nearby_8k_item = |code: &str| -> bool {
        let Some(hd) = h_date else { return false };
        recent_8k_dates_items
            .iter()
            .any(|&(fd, text)| (hd - fd).num_days().abs() <= 2 && text.contains(code))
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
            "forecast*",
            "same-store sales",
            "comp sales",
            "preliminary results",
            "10-q",
            "10-k",
            "q1",
            "q2",
            "q3",
            "q4",
        ],
    ) || (has_nearby_8k_item("2.02")
        && (low.contains("quarter") || low.contains("revenue") || low.contains("profit")))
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
            "acquisition*",
            "merger*",
            "buyout*",
            "takeover*",
            "tender offer*",
            "spin-off*",
            "spinoff*",
            "divest*",
            "going private",
            "stock split*",
            "reverse split*",
            "buyback*",
            "share repurchase*",
            "special dividend*",
            "dividend hike*",
            "dividend cut*",
            "secondary offering*",
            "shelf offering*",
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
            "sec",
            "ftc",
            "doj",
            "fda",
            "cfpb",
            "antitrust",
            "subpoena*",
            "investigation*",
            "probe*",
            "lawsuit*",
            "litigation",
            "class action",
            "settlement*",
            "fined",
            "penalty",
            "penalties",
            "recall*",
            "warning letter*",
            "pdufa",
            "clinical trial*",
            "phase 3",
            "phase 2",
            "fda approval",
            "tariff*",
            "export control*",
            "sanction*",
            "whistleblower*",
            "restatement*",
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
            "ceo",
            "cfo",
            "cto",
            "coo",
            "chairman",
            "founder*",
            "president",
            "director*",
            "board",
        ],
    );
    let has_exec_event = contains_any_word(
        &low,
        &[
            "resign*",
            "step down",
            "stepping down",
            "ousted",
            "fired",
            "retire*",
            "appointed",
            "named",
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
                "layoff*",
                "job cuts",
                "workforce reduction",
                "strike*",
                "unioniz*",
                "boycott*",
                "backlash",
                "scandal*",
                "data breach*",
                "cyberattack*",
                "ransomware",
                "outage*",
            ],
        )
    {
        return "executive_obituary_cultural";
    }

    // 5. Analyst Action / Short Report
    if contains_any_word(
        &low,
        &[
            "upgrade*",
            "downgrade*",
            "initiates coverage",
            "price target*",
            "overweight",
            "underweight",
            "outperform",
            "underperform",
            "equal weight",
            "market perform",
            "reiterates buy",
            "reiterates sell",
            "short seller*",
            "short-seller*",
            "short report*",
        ],
    ) {
        return "analyst_action";
    }

    "unclassified_narrative"
}

fn contains_any_word(haystack: &str, patterns: &[&str]) -> bool {
    let bytes = haystack.as_bytes();
    patterns.iter().any(|raw| {
        let (pat, prefix_only) = match raw.strip_suffix('*') {
            Some(p) => (p, true),
            None => (*raw, false),
        };
        haystack.match_indices(pat).any(|(start, _)| {
            let left_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
            let end = start + pat.len();
            let right_ok = prefix_only || end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
            left_ok && right_ok
        })
    })
}

pub(crate) fn extract_publisher_name(title_or_text: &str, fallback_source: &str) -> String {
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
    clean.sort_by(f64::total_cmp);
    let drop_top = ((clean.len() as f64) * trim_frac).floor() as usize;
    let keep = clean.len().saturating_sub(drop_top).max(1);
    clean[..keep].iter().sum::<f64>() / keep as f64
}

/// Computes exact Poisson upper-tail probability `P(X >= k | lambda)` safely without overflow.
#[must_use]
pub fn poisson_upper_tail(k: usize, lambda: f64) -> f64 {
    if k == 0 {
        return 1.0;
    }
    if !lambda.is_finite() || lambda <= 0.0 {
        return 0.0;
    }
    let ln_lambda = lambda.ln();
    let mut log_term = -lambda;
    let mut cdf = log_term.exp();
    for i in 1..k {
        log_term += ln_lambda - (i as f64).ln();
        cdf += log_term.exp();
        if cdf >= 1.0 {
            return 0.0;
        }
    }
    (1.0 - cdf).clamp(0.0, 1.0)
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Macro narrative velocity surge for a specific macro theme (e.g., Rate Hike, Inflation, Recession)."
)]
pub struct MacroNarrativeSurge {
    pub theme: String,
    pub clusters_3d: usize,
    pub avg_3d_over_30d: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ratio_to_30d_avg: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Deduplicated macro headline narrative velocity comparing trailing 3-day story clusters against a 30-day rolling baseline."
)]
pub struct MacroNewsVelocityStats {
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub sample_days: usize,
    pub total_clusters_3d: usize,
    pub theme_surges: Vec<MacroNarrativeSurge>,
}

const MACRO_NARRATIVE_THEMES: &[(&str, &[&str])] = &[
    (
        "Rate Hike",
        &[
            "rate hike",
            "hike rates",
            "raise rates",
            "higher for longer",
            "hawkish",
            "tightening",
        ],
    ),
    (
        "Rate Cut",
        &[
            "rate cut",
            "cut rates",
            "lower rates",
            "dovish",
            "easing cycle",
            "fed pivot",
        ],
    ),
    (
        "Inflation",
        &[
            "inflation",
            "cpi",
            "pce",
            "consumer prices",
            "stagflation",
            "price pressures",
        ],
    ),
    (
        "Recession",
        &[
            "recession",
            "downturn",
            "hard landing",
            "economic contraction",
            "sahm rule",
        ],
    ),
    (
        "Labor / Jobs",
        &[
            "jobless",
            "unemployment",
            "payrolls",
            "nonfarm",
            "layoffs",
            "labor market",
        ],
    ),
    (
        "Tariffs / Trade",
        &["tariff", "tariffs", "trade war", "duties", "import tax"],
    ),
    (
        "Liquidity / Debt",
        &[
            "treasury general account",
            "debt ceiling",
            "quantitative tightening",
            "reverse repo",
            "funding stress",
            "sofr",
            "treasury auction",
        ],
    ),
    (
        "Credit / Volatility",
        &[
            "credit spread",
            "high yield",
            "default",
            "vix",
            "market turmoil",
            "selloff",
        ],
    ),
];

/// Applies deduplicated story-cluster velocity to macro headlines over a 30-day window
/// (excluding the trailing 3d window from its own baseline) to detect macro narrative surges.
#[must_use]
pub fn compute_macro_news_velocity(
    rows: &[TextEvidenceRecord],
    now_ts: i64,
) -> MacroNewsVelocityStats {
    if rows.is_empty() {
        return MacroNewsVelocityStats {
            status: MetricStatus::Missing,
            reason: Some("no macro headlines cached for velocity baseline".to_string()),
            sample_days: 0,
            total_clusters_3d: 0,
            theme_surges: Vec::new(),
        };
    }

    let cutoff_33d = now_ts - 33 * 86_400;
    let mut filtered: Vec<&TextEvidenceRecord> = rows
        .iter()
        .filter(|r| r.published_at >= cutoff_33d && r.published_at <= now_ts + 86_400)
        .collect();
    if filtered.is_empty() {
        return MacroNewsVelocityStats {
            status: MetricStatus::Missing,
            reason: Some("no macro headlines within trailing 33d window".to_string()),
            sample_days: 0,
            total_clusters_3d: 0,
            theme_surges: Vec::new(),
        };
    }
    filtered.sort_by(|a, b| {
        a.published_at
            .cmp(&b.published_at)
            .then_with(|| a.source.cmp(&b.source))
            .then_with(|| a.id.cmp(&b.id))
    });

    // Deduplicate into story clusters within ±48h.
    let mut clusters: Vec<(i64, String, BTreeSet<String>, String)> = Vec::new();
    for r in &filtered {
        let cleaned = crate::sources::clean_snippet(&r.title_or_text, 220);
        if cleaned.is_empty() {
            continue;
        }
        let (norm, tokens) = crate::sources::normalize_headline_tokens(&cleaned, None, None, true);
        if norm.is_empty() {
            continue;
        }
        let is_dup = clusters
            .iter()
            .rev()
            .take_while(|(ts, _, _, _)| (r.published_at - *ts).abs() <= STORY_CLUSTER_WINDOW_SECS)
            .any(|(_, c_norm, c_tokens, _)| {
                crate::sources::is_duplicate_headline(
                    c_norm,
                    c_tokens,
                    &norm,
                    &tokens,
                    0.75,
                    3,
                    Some(0.85),
                )
            });
        if !is_dup {
            clusters.push((r.published_at, norm, tokens, cleaned.to_lowercase()));
        }
    }

    if clusters.is_empty() {
        return MacroNewsVelocityStats {
            status: MetricStatus::Missing,
            reason: Some("no valid macro headlines after normalization".to_string()),
            sample_days: 0,
            total_clusters_3d: 0,
            theme_surges: Vec::new(),
        };
    }

    let earliest_ts = clusters.first().map_or(now_ts, |c| c.0);
    let sample_days = (((now_ts - earliest_ts).max(0)) / 86_400 + 1) as usize;
    let recent_cutoff = now_ts - 3 * 86_400;
    let baseline_start = recent_cutoff - 30 * 86_400;
    let baseline_days = (((recent_cutoff - earliest_ts.max(baseline_start)).max(0)) as f64
        / 86_400.0)
        .clamp(0.0, 30.0);

    let total_clusters_3d = clusters
        .iter()
        .filter(|(ts, _, _, _)| *ts >= recent_cutoff)
        .count();

    let meets_guard = sample_days >= 7 && baseline_days >= 4.0;
    let mut surges = Vec::new();

    for (theme, keywords) in MACRO_NARRATIVE_THEMES {
        let mut recent_cnt = 0_usize;
        let mut baseline_cnt = 0_usize;
        for (ts, _, _, low_text) in &clusters {
            if !contains_any_word(low_text, keywords) {
                continue;
            }
            if *ts >= recent_cutoff {
                recent_cnt += 1;
            } else if *ts >= baseline_start {
                baseline_cnt += 1;
            }
        }
        if recent_cnt == 0 {
            continue;
        }
        let avg_3d = if baseline_days > 0.0 {
            (baseline_cnt as f64 / baseline_days) * 3.0
        } else {
            0.0
        };
        let ratio = if meets_guard {
            // Smooth zero baseline slightly (0.35 clusters / 3d floor) to avoid infinite ratios.
            let denom = avg_3d.max(0.35);
            Some(round2(recent_cnt as f64 / denom))
        } else {
            None
        };
        if recent_cnt >= 2 && ratio.is_none_or(|r| r >= 1.5) {
            surges.push(MacroNarrativeSurge {
                theme: (*theme).to_string(),
                clusters_3d: recent_cnt,
                avg_3d_over_30d: round2(avg_3d),
                ratio_to_30d_avg: ratio,
            });
        }
    }

    surges.sort_by(|a, b| {
        // zero-fill: sort-ordering only; missing ratios sort last
        b.ratio_to_30d_avg
            // zero-fill: same, comparison side
            .unwrap_or(0.0)
            .total_cmp(&a.ratio_to_30d_avg.unwrap_or(0.0))
            .then_with(|| b.clusters_3d.cmp(&a.clusters_3d))
    });

    let (status, reason) = if meets_guard {
        (MetricStatus::Ok, None)
    } else {
        (
            MetricStatus::Thin,
            Some(format!(
                "macro headline history ({sample_days}d) below 7-day baseline guard"
            )),
        )
    };

    MacroNewsVelocityStats {
        status,
        reason,
        sample_days,
        total_clusters_3d,
        theme_surges: surges,
    }
}
