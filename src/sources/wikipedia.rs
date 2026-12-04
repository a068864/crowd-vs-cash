use chrono::{Duration, Utc};
use serde::Deserialize;

use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::SourceClients;

const TTL_WIKI_SECS: i64 = 24 * 3_600;
const TTL_OPENSEARCH_SECS: i64 = 7 * 86_400;

#[derive(Debug, Deserialize)]
struct WikiPageviewsResp {
    items: Vec<WikiPageviewItem>,
}

#[derive(Debug, Deserialize)]
struct WikiPageviewItem {
    timestamp: String,
    views: i64,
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
            "wikipedia",
            &cache_key,
            &url,
            TTL_OPENSEARCH_SECS,
            false,
        )
        .await?;

    let val: serde_json::Value = serde_json::from_str(&body).map_err(|e| CvcError::Source {
        source_name: "wikipedia".into(),
        message: format!("failed parsing opensearch JSON: {e}"),
    })?;

    // OpenSearch response: [query, [titles], [descriptions], [urls]]
    if let Some(urls) = val.get(3).and_then(|v| v.as_array()) {
        if let Some(first_url) = urls.first().and_then(|u| u.as_str()) {
            if let Some(slug) = first_url.rsplit("/wiki/").next() {
                if !slug.is_empty() && slug != first_url {
                    return Ok(Some(slug.to_string()));
                }
            }
        }
    }

    if let Some(titles) = val.get(1).and_then(|v| v.as_array()) {
        if let Some(title) = titles.first().and_then(|t| t.as_str()) {
            return Ok(Some(title.replace(' ', "_")));
        }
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
    let end = (Utc::now() - Duration::days(1)).format("%Y%m%d").to_string();
    let start = (Utc::now() - Duration::days(96))
        .format("%Y%m%d")
        .to_string();

    let encoded_slug = urlencoding::encode(wiki_slug.trim());
    let url = format!(
        "https://wikimedia.org/api/rest_v1/metrics/pageviews/per-article/en.wikipedia/all-access/user/{encoded_slug}/daily/{start}/{end}"
    );
    let cache_key = format!("wiki:pv:{}:{start}:{end}", wiki_slug.trim());

    let _permit = clients.wiki_sem.acquire().await.ok();
    let (body, _) = clients
        .cached_get(
            db,
            &clients.wiki_http,
            Some(&clients.wiki_limiter),
            "wikipedia",
            &cache_key,
            &url,
            TTL_WIKI_SECS,
            force_refresh,
        )
        .await?;

    let points = parse_wiki_pageviews_json(&body)?;
    let n = points.len();
    db.upsert_wiki_views(symbol, &points).await?;
    Ok(n)
}

/// Pure parser for Wikimedia REST v1 daily pageviews response.
/// Converts `timestamp` (`YYYYMMDD00`) to `YYYY-MM-DD`.
pub fn parse_wiki_pageviews_json(body: &str) -> Result<Vec<(String, i64)>> {
    let parsed: WikiPageviewsResp = serde_json::from_str(body).map_err(|e| CvcError::Source {
        source_name: "wikipedia".into(),
        message: format!("failed parsing pageviews JSON: {e}"),
    })?;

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
