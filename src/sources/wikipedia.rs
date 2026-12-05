use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;

use crate::db::Db;
use crate::db::repo::WikiSpikeAuditRecord;
use crate::error::Result;
use crate::sources::{FetchSpec, SourceClients, parse_source_json};

const TTL_WIKI_SECS: i64 = 24 * 3_600;
const TTL_OPENSEARCH_SECS: i64 = 7 * 86_400;
const TTL_WIKI_AUDIT_SECS: i64 = 12 * 3_600;

#[derive(Debug, Deserialize)]
struct WikiPageviewsResp {
    items: Vec<WikiPageviewItem>,
}

#[derive(Debug, Deserialize)]
struct WikiPageviewItem {
    timestamp: String,
    views: i64,
}

#[derive(Debug, Deserialize)]
struct MediaWikiQueryResp {
    query: Option<MediaWikiQueryBody>,
}

#[derive(Debug, Deserialize)]
struct MediaWikiQueryBody {
    #[serde(default)]
    pages: Vec<MediaWikiPage>,
}

#[derive(Debug, Deserialize)]
struct MediaWikiPage {
    #[serde(default)]
    categories: Vec<MediaWikiCategory>,
    #[serde(default)]
    revisions: Vec<MediaWikiRevision>,
}

#[derive(Debug, Deserialize)]
struct MediaWikiCategory {
    title: String,
}

#[derive(Debug, Deserialize)]
struct MediaWikiRevision {
    timestamp: Option<String>,
    comment: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
}

/// Uses Wikimedia OpenSearch to infer a canonical English Wikipedia article slug for a company/topic.
pub async fn resolve_wiki_slug(
    clients: &SourceClients,
    db: &Db,
    query: &str,
) -> Result<Option<String>> {
    let encoded = urlencoding::encode(query.trim());
    let url = format!(
        "https://en.wikipedia.org/w/api.php?action=opensearch&search={encoded}&limit=3&namespace=0&format=json"
    );
    let cache_key = format!("wiki:opensearch:{}", query.trim().to_lowercase());

    let _permit = clients.wiki_sem.acquire().await.ok();
    let (body, _) = clients
        .cached_get(
            db,
            &clients.wiki_http,
            Some(&clients.wiki_limiter),
            FetchSpec::new("wikipedia", &cache_key, &url, TTL_OPENSEARCH_SECS, false),
            |body| {
                let value: serde_json::Value =
                    parse_source_json("wikipedia", "opensearch JSON", body)?;
                if value.is_array() {
                    Ok(())
                } else {
                    Err(crate::error::CvcError::source(
                        "wikipedia",
                        "opensearch response is not an array",
                    ))
                }
            },
        )
        .await?;

    let val: serde_json::Value = parse_source_json("wikipedia", "opensearch JSON", &body)?;

    if let Some(urls) = val.get(3).and_then(|v| v.as_array())
        && let Some(first_url) = urls.first().and_then(|u| u.as_str())
        && let Some(raw_slug) = first_url.rsplit("/wiki/").next()
        && !raw_slug.is_empty()
        && raw_slug != first_url
    {
        let decoded = urlencoding::decode(raw_slug)
            .map(|s| s.into_owned())
            .unwrap_or_else(|_| raw_slug.to_string());
        return Ok(Some(decoded));
    }

    if let Some(titles) = val.get(1).and_then(|v| v.as_array())
        && let Some(title) = titles.first().and_then(|t| t.as_str())
    {
        return Ok(Some(title.replace(' ', "_")));
    }

    Ok(None)
}

/// Syncs 95 days of daily English Wikipedia user pageviews for `wiki_slug` into `daily_metrics`.
pub async fn sync_wiki_pageviews(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    wiki_slug: &str,
    force_refresh: bool,
) -> Result<usize> {
    let end = (Utc::now() - Duration::days(1))
        .format("%Y%m%d")
        .to_string();
    let start = (Utc::now() - Duration::days(96))
        .format("%Y%m%d")
        .to_string();

    let canonical_slug = urlencoding::decode(wiki_slug.trim())
        .map(|s| s.into_owned())
        .unwrap_or_else(|_| wiki_slug.trim().to_string());
    let encoded_slug = urlencoding::encode(&canonical_slug);
    let url = format!(
        "https://wikimedia.org/api/rest_v1/metrics/pageviews/per-article/en.wikipedia/all-access/user/{encoded_slug}/daily/{start}/{end}"
    );
    let cache_key = format!("wiki:pv:{canonical_slug}:{start}:{end}");

    let _permit = clients.wiki_sem.acquire().await.ok();
    let (body, _) = clients
        .cached_get(
            db,
            &clients.wiki_http,
            Some(&clients.wiki_limiter),
            FetchSpec::new("wikipedia", &cache_key, &url, TTL_WIKI_SECS, force_refresh),
            |body| parse_wiki_pageviews_json(body).map(|_| ()),
        )
        .await?;

    let points = parse_wiki_pageviews_json(&body)?;
    let n = points.len();
    db.upsert_wiki_views(symbol, &points).await?;
    Ok(n)
}

/// Conditional single-call MediaWiki audit (`prop=categories|revisions`) invoked when Wikipedia
/// pageviews spike, detecting obituary/biography pages, media/disambiguation pages, and cultural edits.
pub async fn sync_wiki_spike_audit(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    wiki_slug: &str,
    force_refresh: bool,
) -> Result<WikiSpikeAuditRecord> {
    let canonical_slug = urlencoding::decode(wiki_slug.trim())
        .map(|s| s.into_owned())
        .unwrap_or_else(|_| wiki_slug.trim().to_string());
    let encoded = urlencoding::encode(&canonical_slug);
    let url = format!(
        "https://en.wikipedia.org/w/api.php?action=query&titles={encoded}&prop=categories|revisions&cllimit=max&rvprop=timestamp|user|comment|tags&rvlimit=15&format=json&formatversion=2"
    );
    let cache_key = format!("wiki:audit:{canonical_slug}");

    let _permit = clients.wiki_sem.acquire().await.ok();
    let (body, _) = clients
        .cached_get(
            db,
            &clients.wiki_http,
            Some(&clients.wiki_limiter),
            FetchSpec::new(
                "wikipedia",
                &cache_key,
                &url,
                TTL_WIKI_AUDIT_SECS,
                force_refresh,
            ),
            |body| {
                parse_wiki_spike_audit_json(body, symbol, &canonical_slug, Utc::now().timestamp())
                    .map(|_| ())
            },
        )
        .await?;

    let rec = parse_wiki_spike_audit_json(&body, symbol, &canonical_slug, Utc::now().timestamp())?;
    db.upsert_wiki_spike_audit(&rec).await?;
    Ok(rec)
}

/// Pure parser for MediaWiki `prop=categories|revisions` (`formatversion=2`) JSON.
pub fn parse_wiki_spike_audit_json(
    body: &str,
    symbol: &str,
    slug: &str,
    now_ts: i64,
) -> Result<WikiSpikeAuditRecord> {
    let parsed: MediaWikiQueryResp = parse_source_json("wikipedia", "MediaWiki audit JSON", body)?;

    let mut is_obituary_or_bio = false;
    let mut has_non_company_cat = false;
    let mut has_corporate_cat = false;
    let mut has_cultural_edits = false;
    let mut has_financial_edits = false;
    let mut edits_7d = 0i64;
    let mut notes: Vec<&'static str> = Vec::new();

    let cutoff_7d = now_ts - 7 * 86_400;

    if let Some(page) = parsed.query.and_then(|q| q.pages.into_iter().next()) {
        for cat in &page.categories {
            let low = cat.title.to_lowercase();
            if low.contains("deaths in ")
                || low.ends_with(" deaths")
                || low.contains("burials")
                || low.contains("living people")
                || low.contains("deceased")
            {
                is_obituary_or_bio = true;
            }
            if low.contains("disambiguation pages")
                || low.contains(" films")
                || low.contains("video games")
                || low.contains(" songs")
                || low.contains("television series")
            {
                has_non_company_cat = true;
            }
            if low.contains("companies")
                || low.contains("exchange-traded")
                || low.contains("stock market")
                || low.contains("corporations")
                || low.contains("banks")
                || low.contains("financial services")
                || low.contains("retailers")
                || low.contains("manufacturers")
                || low.contains("brands")
                || low.contains("index")
            {
                has_corporate_cat = true;
            }
        }

        for rev in &page.revisions {
            // Skip reverted vandalism
            let reverted = rev.tags.iter().any(|t| {
                t.eq_ignore_ascii_case("mw-reverted") || t.eq_ignore_ascii_case("mw-rollback")
            });
            if reverted {
                continue;
            }
            let ts = rev
                .timestamp
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.timestamp())
                .unwrap_or(0);
            if ts < cutoff_7d {
                continue;
            }
            edits_7d += 1;

            let comment = rev.comment.as_deref().unwrap_or("").to_lowercase();
            if comment.is_empty() {
                continue;
            }
            if contains_any(
                &comment,
                &[
                    "died",
                    "death",
                    "passing",
                    "passed away",
                    "obituary",
                    "obit",
                    "funeral",
                    "rip ",
                ],
            ) {
                is_obituary_or_bio = true;
            }
            if contains_any(
                &comment,
                &[
                    "did you know",
                    "main page",
                    "on this day",
                    "box office",
                    "episode",
                    "season ",
                    "album",
                    "super bowl",
                    "outage",
                    "anniversary",
                ],
            ) {
                has_cultural_edits = true;
            }
            if contains_any(
                &comment,
                &[
                    "earnings",
                    "acquisition",
                    "merger",
                    "ipo",
                    "layoff",
                    "bankruptcy",
                    "sec ",
                    "antitrust",
                    "settlement",
                    "stock",
                    "revenue",
                    "quarterly",
                    "ceo",
                    "cfo",
                    "buyout",
                ],
            ) {
                has_financial_edits = true;
            }
        }
    }

    let is_non_company_page = has_non_company_cat && !has_corporate_cat;
    if is_obituary_or_bio {
        notes.push("obituary/biography category or edits");
    }
    if is_non_company_page {
        notes.push("non-company media/disambiguation page");
    }
    if has_cultural_edits {
        notes.push("cultural/main-page/outage edits");
    }
    if has_financial_edits {
        notes.push("corporate/financial edits");
    }

    Ok(WikiSpikeAuditRecord {
        symbol: symbol.to_uppercase(),
        slug: slug.to_string(),
        is_obituary_or_bio,
        is_non_company_page,
        has_cultural_edits,
        has_financial_edits,
        edits_7d,
        detail: if notes.is_empty() {
            None
        } else {
            Some(notes.join("; "))
        },
        updated_at: now_ts,
    })
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

/// Pure parser for Wikimedia REST v1 daily pageviews response.
pub fn parse_wiki_pageviews_json(body: &str) -> Result<Vec<(String, i64)>> {
    let parsed: WikiPageviewsResp = parse_source_json("wikipedia", "pageviews JSON", body)?;

    let mut out = Vec::with_capacity(parsed.items.len());
    for item in parsed.items {
        if item.timestamp.len() >= 8 {
            let y = &item.timestamp[0..4];
            let m = &item.timestamp[4..6];
            let d = &item.timestamp[6..8];
            out.push((format!("{y}-{m}-{d}"), item.views));
        }
    }
    Ok(out)
}
