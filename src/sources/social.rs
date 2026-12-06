use chrono::DateTime;
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::db::Db;
use crate::db::repo::TextEvidenceRecord;
use crate::error::Result;
use crate::sources::{FetchSpec, SourceClients, clean_snippet, evidence_id};

const TTL_SOCIAL_SECS: i64 = 6 * 3_600;

/// Fetches recent financial/news headlines via zero-key Google News RSS.
pub async fn fetch_google_news_rss(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    query: &str,
    force_refresh: bool,
) -> Result<Vec<TextEvidenceRecord>> {
    let encoded = urlencoding::encode(query.trim());
    let url = format!("https://news.google.com/rss/search?q={encoded}&hl=en-US&gl=US&ceid=US:en");
    let cache_key = format!("gnews:rss:{}", query.trim().to_lowercase());

    let (items, _) = clients
        .cached_get(
            db,
            &clients.default_http,
            Some(&clients.social_limiter),
            FetchSpec::new(
                "google_news",
                &cache_key,
                &url,
                TTL_SOCIAL_SECS,
                force_refresh,
            ),
            |body| Ok(parse_google_news_rss(body, symbol, 8)),
        )
        .await?;

    Ok(items)
}

/// Fetches recent ticker-specific financial news headlines via zero-key Yahoo Finance RSS.
pub async fn fetch_yahoo_finance_rss(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<Vec<TextEvidenceRecord>> {
    let sym = symbol.trim().to_uppercase();
    let encoded = urlencoding::encode(&sym);
    let url = format!("https://finance.yahoo.com/rss/headline?s={encoded}");
    let cache_key = format!("yahoo:rss:{}", sym.to_lowercase());

    let (items, _) = clients
        .cached_get(
            db,
            &clients.default_http,
            Some(&clients.social_limiter),
            FetchSpec::new("yahoo", &cache_key, &url, TTL_SOCIAL_SECS, force_refresh),
            |body| Ok(parse_rss_feed(body, &sym, "yahoo", "yahoo_rss", 8)),
        )
        .await?;

    Ok(items)
}

/// Fetches recent ticker-specific analysis & news via zero-key Seeking Alpha RSS.
pub async fn fetch_seeking_alpha_rss(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<Vec<TextEvidenceRecord>> {
    let sym = symbol.trim().to_uppercase();
    let encoded = urlencoding::encode(&sym);
    let url = format!("https://seekingalpha.com/api/sa/combined/{encoded}.xml");
    let cache_key = format!("sa:rss:{}", sym.to_lowercase());

    let (items, _) = clients
        .cached_get(
            db,
            &clients.default_http,
            Some(&clients.social_limiter),
            FetchSpec::new(
                "seeking_alpha",
                &cache_key,
                &url,
                TTL_SOCIAL_SECS,
                force_refresh,
            ),
            |body| Ok(parse_seeking_alpha_rss(body, &sym, 8)),
        )
        .await?;

    Ok(items)
}

/// Fetches recent market-wide headlines via zero-key Seeking Alpha Market News RSS.
pub async fn fetch_seeking_alpha_market_news_rss(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    force_refresh: bool,
) -> Result<Vec<TextEvidenceRecord>> {
    let url = "https://seekingalpha.com/market_currents.xml";
    let cache_key = "sa:rss:market_currents";

    let (items, _) = clients
        .cached_get(
            db,
            &clients.default_http,
            Some(&clients.social_limiter),
            FetchSpec::new(
                "seeking_alpha",
                cache_key,
                url,
                TTL_SOCIAL_SECS,
                force_refresh,
            ),
            |body| Ok(parse_seeking_alpha_rss(body, symbol, 8)),
        )
        .await?;

    Ok(items)
}

pub fn parse_google_news_rss(xml: &str, symbol: &str, limit: usize) -> Vec<TextEvidenceRecord> {
    parse_rss_feed(xml, symbol, "google_news", "gnews", limit)
}

pub fn parse_seeking_alpha_rss(xml: &str, symbol: &str, limit: usize) -> Vec<TextEvidenceRecord> {
    parse_rss_feed(xml, symbol, "seeking_alpha", "sa_rss", limit)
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
    let mut item_depth = 0usize;
    let mut current_tag: Option<&'static str> = None;
    let mut cur_title = String::new();
    let mut cur_link = String::new();
    let mut cur_pub_date = String::new();
    let mut out = Vec::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let raw_name = e.name();
                if !in_item && raw_name.as_ref() == b"item" {
                    in_item = true;
                    item_depth = 0;
                    current_tag = None;
                    cur_title.clear();
                    cur_link.clear();
                    cur_pub_date.clear();
                } else if in_item {
                    item_depth += 1;
                    current_tag = if item_depth == 1 {
                        match raw_name.as_ref() {
                            b"title" => Some("title"),
                            b"link" => Some("link"),
                            b"pubDate" => Some("pubDate"),
                            _ => None,
                        }
                    } else {
                        None
                    };
                }
            }
            Ok(Event::End(e)) => {
                if in_item {
                    if item_depth == 0 && e.name().as_ref() == b"item" {
                        in_item = false;
                        let title = clean_snippet(&cur_title, 220);
                        if !title.is_empty()
                            && let Ok(published_at) =
                                DateTime::parse_from_rfc2822(cur_pub_date.trim())
                                    .or_else(|_| DateTime::parse_from_rfc3339(cur_pub_date.trim()))
                                    .map(|dt| dt.timestamp())
                        {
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
                            });
                            if out.len() >= limit {
                                break;
                            }
                        }
                    } else {
                        item_depth = item_depth.saturating_sub(1);
                        current_tag = None;
                    }
                }
            }
            Ok(Event::Text(e)) if in_item && item_depth == 1 => {
                if let Ok(t) = e.unescape() {
                    match current_tag {
                        Some("title") => cur_title.push_str(&t),
                        Some("link") => cur_link.push_str(&t),
                        Some("pubDate") => cur_pub_date.push_str(&t),
                        _ => {}
                    }
                }
            }
            Ok(Event::CData(e)) if in_item && item_depth == 1 => {
                let t = String::from_utf8_lossy(e.as_ref());
                match current_tag {
                    Some("title") => cur_title.push_str(&t),
                    Some("link") => cur_link.push_str(&t),
                    Some("pubDate") => cur_pub_date.push_str(&t),
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                tracing::warn!(source = source_name, error = %e, "stopping malformed RSS parse");
                break;
            }
            _ => {}
        }
        buf.clear();
    }
    out
}
