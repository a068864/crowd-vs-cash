use std::collections::BTreeSet;

use chrono::DateTime;
use serde_json::json;

use crate::db::repo::TextEvidenceRecord;
use crate::sources::{
    canonicalize_news_url, clean_snippet, is_duplicate_headline, normalize_headline_tokens,
};
use crate::stats::{
    CompactTable, STORY_CLUSTER_CONTAINMENT_THRESHOLD, STORY_CLUSTER_JACCARD_THRESHOLD,
    STORY_CLUSTER_MIN_TOKENS, STORY_CLUSTER_WINDOW_SECS, extract_publisher_name,
};

/// Deterministically strips HTML and inline URLs from text, groups retained articles into story
/// clusters, selects one representative per cluster, ranks clusters by parameter-free Borda Count
/// (`rank_publishers + rank_recency`), and assigns sequential IDs (`H1..`) to untrusted headlines.
/// Original article URLs remain in the separate `url` column.
#[must_use]
pub fn build_untrusted_text_table(
    rows: Vec<TextEvidenceRecord>,
    id_prefix: &str,
    max_items: usize,
) -> (CompactTable, usize, Option<String>, BTreeSet<String>) {
    build_untrusted_text_table_with_company(rows, id_prefix, max_items, None)
}

#[expect(
    clippy::too_many_lines,
    reason = "legacy headline deduplication builder predating complexity ratchet"
)]
pub(super) fn build_untrusted_text_table_with_company(
    rows: Vec<TextEvidenceRecord>,
    id_prefix: &str,
    max_items: usize,
    company_name: Option<&str>,
) -> (CompactTable, usize, Option<String>, BTreeSet<String>) {
    struct RetainedHeadline {
        record: TextEvidenceRecord,
        cleaned: String,
        raw_norm: String,
        raw_tokens: BTreeSet<String>,
        cluster_norm: String,
        cluster_tokens: BTreeSet<String>,
        canonical_url: Option<String>,
        publisher: String,
        google_syndicated: bool,
    }

    struct HeadlineCluster {
        latest_published_at: i64,
        canonical_urls: BTreeSet<String>,
        cluster_norm: String,
        cluster_tokens: BTreeSet<String>,
        publishers: BTreeSet<String>,
        raw_count: usize,
        representative: RetainedHeadline,
    }

    if rows.is_empty() || max_items == 0 {
        return (
            CompactTable::new(&["id", "date", "source", "text", "url"], Vec::new()),
            0,
            None,
            BTreeSet::new(),
        );
    }

    let company_tokens: Option<BTreeSet<String>> = company_name
        .map(|name| {
            name.to_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|t| t.len() >= 3)
                .map(String::from)
                .collect::<BTreeSet<String>>()
        })
        .filter(|set| !set.is_empty());

    let mut retained: Vec<RetainedHeadline> = Vec::with_capacity(rows.len());
    for record in rows {
        let stripped = clean_snippet(&record.title_or_text, usize::MAX);
        let cleaned = crate::cli_format::truncate_words(&stripped, 220);
        if cleaned.is_empty() {
            continue;
        }

        let (raw_norm, raw_tokens) = normalize_headline_tokens(&cleaned, None, None, false);
        if raw_norm.is_empty() {
            continue;
        }

        let sym_low = record.symbol.trim().to_lowercase();
        let (cluster_norm, cluster_tokens) = {
            let (n, t) = normalize_headline_tokens(
                &cleaned,
                (!sym_low.is_empty()).then_some(sym_low.as_str()),
                company_tokens.as_ref(),
                true,
            );
            if n.is_empty() {
                (raw_norm.clone(), raw_tokens.clone())
            } else {
                (n, t)
            }
        };

        let canonical_url = record.url.as_deref().and_then(canonicalize_news_url);
        let publisher = extract_publisher_name(&stripped, &record.source);
        let google_syndicated = is_google_syndicated(&record.source, record.url.as_deref());

        retained.push(RetainedHeadline {
            record,
            cleaned,
            raw_norm,
            raw_tokens,
            cluster_norm,
            cluster_tokens,
            canonical_url,
            publisher,
            google_syndicated,
        });
    }

    if retained.is_empty() {
        return (
            CompactTable::new(&["id", "date", "source", "text", "url"], Vec::new()),
            0,
            None,
            BTreeSet::new(),
        );
    }

    // Canonical chronological order so clustering is invariant to input ordering.
    retained.sort_by(|a, b| {
        a.record
            .published_at
            .cmp(&b.record.published_at)
            .then_with(|| a.google_syndicated.cmp(&b.google_syndicated))
            .then_with(|| a.record.source.cmp(&b.record.source))
            .then_with(|| a.record.id.cmp(&b.record.id))
    });

    let rep_priority_cmp = |a: &RetainedHeadline, b: &RetainedHeadline| {
        a.google_syndicated
            .cmp(&b.google_syndicated)
            .then_with(|| b.record.published_at.cmp(&a.record.published_at))
            .then_with(|| a.record.source.cmp(&b.record.source))
            .then_with(|| a.record.id.cmp(&b.record.id))
    };

    let mut clusters: Vec<HeadlineCluster> = Vec::new();
    for item in retained {
        let matched_idx = clusters.iter().rposition(|c| {
            if (item.record.published_at - c.latest_published_at).abs() > STORY_CLUSTER_WINDOW_SECS
            {
                return false;
            }
            if let Some(u) = item.canonical_url.as_deref()
                && c.canonical_urls.contains(u)
            {
                return true;
            }
            is_duplicate_headline(
                &c.cluster_norm,
                &c.cluster_tokens,
                &item.cluster_norm,
                &item.cluster_tokens,
                STORY_CLUSTER_JACCARD_THRESHOLD,
                STORY_CLUSTER_MIN_TOKENS,
                Some(STORY_CLUSTER_CONTAINMENT_THRESHOLD),
            )
        });

        if let Some(idx) = matched_idx {
            let c = &mut clusters[idx];
            c.raw_count += 1;
            c.latest_published_at = c.latest_published_at.max(item.record.published_at);
            c.publishers.insert(item.publisher.clone());
            if let Some(u) = item.canonical_url.clone() {
                c.canonical_urls.insert(u);
            }
            if rep_priority_cmp(&item, &c.representative) == std::cmp::Ordering::Less {
                c.representative = item;
            }
        } else {
            let mut publishers = BTreeSet::new();
            publishers.insert(item.publisher.clone());
            let mut canonical_urls = BTreeSet::new();
            if let Some(u) = item.canonical_url.clone() {
                canonical_urls.insert(u);
            }
            clusters.push(HeadlineCluster {
                latest_published_at: item.record.published_at,
                canonical_urls,
                cluster_norm: item.cluster_norm.clone(),
                cluster_tokens: item.cluster_tokens.clone(),
                publishers,
                raw_count: 1,
                representative: item,
            });
        }
    }

    let publisher_counts: Vec<usize> = clusters.iter().map(|c| c.publishers.len()).collect();
    let latest_timestamps: Vec<i64> = clusters.iter().map(|c| c.latest_published_at).collect();
    let rank_publishers = competition_ranks_desc(&publisher_counts);
    let rank_recency = competition_ranks_desc(&latest_timestamps);

    let mut ranked_indices: Vec<usize> = (0..clusters.len()).collect();
    ranked_indices.sort_by(|&a, &b| {
        let borda_a = rank_publishers[a] + rank_recency[a];
        let borda_b = rank_publishers[b] + rank_recency[b];
        borda_a
            .cmp(&borda_b)
            .then_with(|| {
                clusters[b]
                    .latest_published_at
                    .cmp(&clusters[a].latest_published_at)
            })
            .then_with(|| {
                clusters[a]
                    .representative
                    .record
                    .source
                    .cmp(&clusters[b].representative.record.source)
            })
            .then_with(|| {
                clusters[a]
                    .representative
                    .record
                    .id
                    .cmp(&clusters[b].representative.record.id)
            })
    });

    let mut kept_rows: Vec<Vec<serde_json::Value>> = Vec::new();
    let mut seen_token_sets: Vec<(String, BTreeSet<String>)> = Vec::new();
    let mut deduped = 0usize;
    let mut latest_date: Option<String> = None;
    let mut sources: BTreeSet<String> = BTreeSet::new();

    for idx in ranked_indices {
        let cluster = &clusters[idx];
        let rep = &cluster.representative;

        let is_dup = seen_token_sets.iter().any(|(prev_norm, prev_set)| {
            is_duplicate_headline(
                prev_norm,
                prev_set,
                &rep.raw_norm,
                &rep.raw_tokens,
                0.75,
                1,
                None,
            )
        });
        if is_dup {
            deduped += cluster.raw_count;
            continue;
        }

        if kept_rows.len() >= max_items {
            break;
        }

        deduped += cluster.raw_count.saturating_sub(1);

        let date = DateTime::from_timestamp(rep.record.published_at, 0).map_or_else(
            || "unknown".to_string(),
            |dt| dt.format("%Y-%m-%d").to_string(),
        );
        if date != "unknown" {
            latest_date = match latest_date {
                Some(cur) if cur >= date => Some(cur),
                _ => Some(date.clone()),
            };
        }
        sources.insert(rep.record.source.clone());
        seen_token_sets.push((rep.raw_norm.clone(), rep.raw_tokens.clone()));

        let stable_id = format!("{id_prefix}{}", kept_rows.len() + 1);
        kept_rows.push(vec![
            json!(stable_id),
            json!(date),
            json!(rep.record.source),
            json!(rep.cleaned),
            json!(rep.record.url),
        ]);
    }

    let table = CompactTable::new(&["id", "date", "source", "text", "url"], kept_rows);
    (table, deduped, latest_date, sources)
}

fn is_google_syndicated(source: &str, url: Option<&str>) -> bool {
    source.eq_ignore_ascii_case("google_news")
        || url.is_some_and(|u| u.to_ascii_lowercase().contains("://news.google.com/"))
}

/// Computes 1-based standard competition ranks (e.g. `1, 1, 3`) for values ordered descending.
fn competition_ranks_desc<T: Ord>(values: &[T]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|&a, &b| values[b].cmp(&values[a]));
    let mut ranks = vec![0usize; values.len()];
    for (pos, &idx) in order.iter().enumerate() {
        if pos > 0 && values[idx] == values[order[pos - 1]] {
            ranks[idx] = ranks[order[pos - 1]];
        } else {
            ranks[idx] = pos + 1;
        }
    }
    ranks
}
