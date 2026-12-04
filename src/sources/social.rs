use chrono::DateTime;
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::Deserialize;

use crate::db::repo::TextEvidenceRecord;
use crate::db::Db;
use crate::error::Result;
use crate::sources::{clean_snippet, evidence_id, SourceClients};

const TTL_SOCIAL_SECS: i64 = 6 * 3_600;

#[derive(Debug, Deserialize)]
struct HnSearchResp {
    hits: Vec<HnHit>,
}

#[derive(Debug, Deserialize)]
struct HnHit {
    #[serde(rename = "objectID")]
    object_id: String,
    title: Option<String>,
    story_title: Option<String>,
    comment_text: Option<String>,
    url: Option<String>,
    created_at_i: Option<i64>,
    points: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct BskySearchResp {
    posts: Option<Vec<BskyPost>>,
}

#[derive(Debug, Deserialize)]
struct BskyPost {
    uri: String,
    author: Option<BskyAuthor>,
    record: Option<BskyRecord>,
}

#[derive(Debug, Deserialize)]
struct BskyAuthor {
    handle: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BskyRecord {
    text: Option<String>,
    created_at: Option<String>,
}

/// Fetches recent Hacker News stories & comments via free Algolia API.
pub async fn sync_hn_snippets(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    query: &str,
    force_refresh: bool,
) -> Result<usize> {
    let encoded = urlencoding::encode(query.trim());
    let url = format!(
        "https://hn.algolia.com/api/v1/search_by_date?query={encoded}&tags=(story,comment)&hitsPerPage=8"
    );
    let cache_key = format!("hn:search:{}", query.trim().to_lowercase());

    let (body, _) = clients
        .cached_get(
            db,
            &clients.default_http,
            Some(&clients.social_limiter),
            "hn",
            &cache_key,
            &url,
            TTL_SOCIAL_SECS,
            force_refresh,
        )
        .await?;

    let items = parse_hn_json(&body, symbol);
    let n = items.len();
    db.upsert_text_evidence(&items).await?;
    Ok(n)
}

/// Fetches recent Bluesky posts via public AppView XRPC endpoint.
/// If unauthenticated `searchPosts` is restricted upstream, returns an error that the service
/// logs cleanly into `source_errors[]` without failing the analysis.
pub async fn sync_bluesky_snippets(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    query: &str,
    force_refresh: bool,
) -> Result<usize> {
    let encoded = urlencoding::encode(query.trim());
    let url = format!(
        "https://public.api.bsky.app/xrpc/app.bsky.feed.searchPosts?q={encoded}&limit=8&sort=latest"
    );
    let cache_key = format!("bsky:search:{}", query.trim().to_lowercase());

    let (body, _) = clients
        .cached_get(
            db,
            &clients.default_http,
            Some(&clients.social_limiter),
            "bluesky",
            &cache_key,
            &url,
            TTL_SOCIAL_SECS,
            force_refresh,
        )
        .await?;

    let items = parse_bluesky_json(&body, symbol);
    let n = items.len();
    db.upsert_text_evidence(&items).await?;
    Ok(n)
}

/// Fetches recent financial/news headlines via zero-key Google News RSS (reliable companion to GDELT).
pub async fn sync_google_news_rss(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    query: &str,
    force_refresh: bool,
) -> Result<usize> {
    let encoded = urlencoding::encode(query.trim());
    let url = format!(
        "https://news.google.com/rss/search?q={encoded}&hl=en-US&gl=US&ceid=US:en"
    );
    let cache_key = format!("gnews:rss:{}", query.trim().to_lowercase());

    let (body, _) = clients
        .cached_get(
            db,
            &clients.default_http,
            Some(&clients.social_limiter),
            "google_news_rss",
            &cache_key,
            &url,
            TTL_SOCIAL_SECS,
            force_refresh,
        )
        .await?;

    let items = parse_google_news_rss(&body, symbol, 8);
    let n = items.len();
    db.upsert_text_evidence(&items).await?;
    Ok(n)
}

/// Fetches recent ticker-specific financial news headlines via zero-key Yahoo Finance RSS.
pub async fn sync_yahoo_finance_rss(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<usize> {
    let sym = symbol.trim().to_uppercase();
    let encoded = urlencoding::encode(&sym);
    let url = format!("https://finance.yahoo.com/rss/headline?s={encoded}");
    let cache_key = format!("yahoo:rss:{}", sym.to_lowercase());

    let (body, _) = clients
        .cached_get(
            db,
            &clients.default_http,
            Some(&clients.social_limiter),
            "yahoo_rss",
            &cache_key,
            &url,
            TTL_SOCIAL_SECS,
            force_refresh,
        )
        .await?;

    let items = parse_rss_feed(&body, &sym, "yahoo_rss", "yahoo_rss", 8);
    let n = items.len();
    db.upsert_text_evidence(&items).await?;
    Ok(n)
}

/// Fetches recent ticker-specific analysis & news via zero-key Seeking Alpha RSS.
pub async fn sync_seeking_alpha_rss(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<usize> {
    let sym = symbol.trim().to_uppercase();
    let encoded = urlencoding::encode(&sym);
    let url = format!("https://seekingalpha.com/api/sa/combined/{encoded}.xml");
    let cache_key = format!("sa:rss:{}", sym.to_lowercase());

    let (body, _) = clients
        .cached_get(
            db,
            &clients.default_http,
            Some(&clients.social_limiter),
            "seeking_alpha",
            &cache_key,
            &url,
            TTL_SOCIAL_SECS,
            force_refresh,
        )
        .await?;

    let items = parse_rss_feed(&body, &sym, "seeking_alpha", "sa_rss", 8);
    let n = items.len();
    db.upsert_text_evidence(&items).await?;
    Ok(n)
}

pub fn parse_google_news_rss(xml: &str, symbol: &str, limit: usize) -> Vec<TextEvidenceRecord> {
    parse_rss_feed(xml, symbol, "google_news", "gnews", limit)
}

pub fn parse_rss_feed(
    xml: &str,
    symbol: &str,
    source_name: &str,
    id_prefix: &str,
    limit: usize,
) -> Vec<TextEvidenceRecord> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut in_item = false;
    let mut current_tag = String::new();
    let mut cur_title = String::new();
    let mut cur_link = String::new();
    let mut cur_pub_date = String::new();
    let mut out = Vec::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if tag == "item" {
                    in_item = true;
                    cur_title.clear();
                    cur_link.clear();
                    cur_pub_date.clear();
                } else if in_item {
                    current_tag = tag;
                }
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if tag == "item" && in_item {
                    in_item = false;
                    let title = clean_snippet(&cur_title, 220);
                    if !title.is_empty() {
                        let published_at = DateTime::parse_from_rfc2822(cur_pub_date.trim())
                            .or_else(|_| DateTime::parse_from_rfc3339(cur_pub_date.trim()))
                            .map(|dt| dt.timestamp())
                            .unwrap_or_else(|_| chrono::Utc::now().timestamp());
                        let unique = if cur_link.is_empty() {
                            title.clone()
                        } else {
                            cur_link.clone()
                        };
                        out.push(TextEvidenceRecord {
                            id: evidence_id(id_prefix, &unique),
                            symbol: symbol.to_uppercase(),
                            source: source_name.to_string(),
                            published_at,
                            title_or_text: title,
                            url: if cur_link.is_empty() {
                                None
                            } else {
                                Some(cur_link.clone())
                            },
                            raw_tone: None,
                        });
                        if out.len() >= limit {
                            break;
                        }
                    }
                } else if in_item {
                    current_tag.clear();
                }
            }
            Ok(Event::Text(e)) if in_item => {
                if let Ok(t) = e.unescape() {
                    match current_tag.as_str() {
                        "title" => cur_title.push_str(&t),
                        "link" => cur_link.push_str(&t),
                        "pubDate" => cur_pub_date.push_str(&t),
                        _ => {}
                    }
                }
            }
            Ok(Event::CData(e)) if in_item => {
                let t = String::from_utf8_lossy(e.as_ref());
                match current_tag.as_str() {
                    "title" => cur_title.push_str(&t),
                    "link" => cur_link.push_str(&t),
                    "pubDate" => cur_pub_date.push_str(&t),
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

pub fn parse_hn_json(body: &str, symbol: &str) -> Vec<TextEvidenceRecord> {
    let parsed: HnSearchResp = match serde_json::from_str(body) {
        Ok(p) => p,
        Err(_) => return Vec::new(),
    };

    let mut out = Vec::new();
    for hit in parsed.hits {
        let raw_text = hit
            .title
            .filter(|s| !s.trim().is_empty())
            .or_else(|| hit.comment_text.filter(|s| !s.trim().is_empty()))
            .or_else(|| hit.story_title.filter(|s| !s.trim().is_empty()));
        let Some(raw) = raw_text else { continue };
        let snippet = clean_snippet(&raw, 220);
        if snippet.is_empty() {
            continue;
        }
        let text = match hit.points {
            Some(pts) if pts > 0 => format!("[HN {pts}pts] {snippet}"),
            _ => format!("[HN] {snippet}"),
        };
        let url = hit
            .url
            .filter(|u| !u.is_empty())
            .or_else(|| Some(format!("https://news.ycombinator.com/item?id={}", hit.object_id)));

        out.push(TextEvidenceRecord {
            id: evidence_id("hn", &hit.object_id),
            symbol: symbol.to_uppercase(),
            source: "hn".to_string(),
            published_at: hit
                .created_at_i
                .unwrap_or_else(|| chrono::Utc::now().timestamp()),
            title_or_text: clean_snippet(&text, 240),
            url,
            raw_tone: None,
        });
    }
    out
}

pub fn parse_bluesky_json(body: &str, symbol: &str) -> Vec<TextEvidenceRecord> {
    let parsed: BskySearchResp = match serde_json::from_str(body) {
        Ok(p) => p,
        Err(_) => return Vec::new(),
    };

    let mut out = Vec::new();
    for post in parsed.posts.unwrap_or_default() {
        let Some(rec) = post.record else { continue };
        let Some(raw) = rec.text else { continue };
        let snippet = clean_snippet(&raw, 210);
        if snippet.is_empty() {
            continue;
        }
        let handle = post
            .author
            .and_then(|a| a.handle)
            .unwrap_or_else(|| "bsky".to_string());
        let published_at = rec
            .created_at
            .as_deref()
            .and_then(|ts| DateTime::parse_from_rfc3339(ts).ok())
            .map(|dt| dt.timestamp())
            .unwrap_or_else(|| chrono::Utc::now().timestamp());

        out.push(TextEvidenceRecord {
            id: evidence_id("bluesky", &post.uri),
            symbol: symbol.to_uppercase(),
            source: "bluesky".to_string(),
            published_at,
            title_or_text: clean_snippet(&format!("[@{handle}] {snippet}"), 240),
            url: None,
            raw_tone: None,
        });
    }
    out
}
