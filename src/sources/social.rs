use chrono::DateTime;
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::db::Db;
use crate::db::repo::TextEvidenceRecord;
use crate::error::{CvcError, Result, source_http_status};
use crate::sources::{
    FetchSpec, SourceClients, clean_snippet, evidence_id, headline_matches_ticker,
};

const TTL_SOCIAL_SECS: i64 = 6 * 3_600;
const SA_COMBINED_RSS_BASE: &str = "https://seekingalpha.com/api/sa/combined";
const SA_UNAVAILABLE_SENTINEL: &str = "__UNAVAILABLE__";

/// Fetches recent financial/news headlines via zero-key Google News RSS.
/// When `company_name` is `Some(...)`, filters out loosely tagged off-topic headlines before capping.
pub async fn fetch_google_news_rss(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    query: &str,
    company_name: Option<&str>,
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
            |body| {
                Ok(parse_rss_feed_filtered(
                    body,
                    symbol,
                    "google_news",
                    "gnews",
                    company_name,
                    8,
                ))
            },
        )
        .await?;

    Ok(items)
}

/// Fetches recent ticker-specific financial news headlines via zero-key Yahoo Finance RSS.
/// When `company_name` is `Some(...)`, filters out broad ticker-tagged off-topic headlines before capping.
pub async fn fetch_yahoo_finance_rss(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    company_name: Option<&str>,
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
            |body| {
                Ok(parse_rss_feed_filtered(
                    body,
                    &sym,
                    "yahoo",
                    "yahoo_rss",
                    company_name,
                    8,
                ))
            },
        )
        .await?;

    Ok(items)
}

/// Fetches recent ticker-specific analysis & news via zero-key Seeking Alpha RSS.
/// Resolves share-class separator differences (`BRK-B` -> `BRK.B`) and treats HTTP 404
/// as "no feed published for this symbol" (negative-cached) rather than a source error.
pub async fn fetch_seeking_alpha_rss(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    company_name: Option<&str>,
    force_refresh: bool,
) -> Result<Vec<TextEvidenceRecord>> {
    fetch_seeking_alpha_rss_from_base(
        clients,
        db,
        SA_COMBINED_RSS_BASE,
        symbol,
        company_name,
        force_refresh,
    )
    .await
}

async fn fetch_seeking_alpha_rss_from_base(
    clients: &SourceClients,
    db: &Db,
    base_url: &str,
    symbol: &str,
    company_name: Option<&str>,
    force_refresh: bool,
) -> Result<Vec<TextEvidenceRecord>> {
    let sym = symbol.trim().to_uppercase();
    let cache_key = format!("sa:rss:{}", sym.to_lowercase());

    for candidate in seeking_alpha_symbol_candidates(&sym) {
        let encoded = urlencoding::encode(&candidate);
        let url = format!("{base_url}/{encoded}.xml");
        match clients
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
                |body| {
                    if body == SA_UNAVAILABLE_SENTINEL {
                        Ok(Vec::new())
                    } else {
                        Ok(parse_rss_feed_filtered(
                            body,
                            &sym,
                            "seeking_alpha",
                            "sa_rss",
                            company_name,
                            8,
                        ))
                    }
                },
            )
            .await
        {
            Ok((items, _)) => return Ok(items),
            Err(CvcError::Source { ref message, .. })
                if source_http_status(message) == Some(404) =>
            {
                continue;
            }
            Err(err) => return Err(err),
        }
    }

    tracing::debug!(
        symbol = %sym,
        "Seeking Alpha combined RSS feed not found (HTTP 404); caching absence"
    );
    clients
        .cache_put(db, &cache_key, SA_UNAVAILABLE_SENTINEL, TTL_SOCIAL_SECS)
        .await?;
    Ok(Vec::new())
}

fn seeking_alpha_symbol_candidates(sym: &str) -> Vec<String> {
    let mut out = Vec::with_capacity(2);
    // Seeking Alpha serves US share classes with dots (`BRK.B`, `BF.B`), while SEC/Yahoo use hyphens.
    if let Some((base, cls)) = sym.split_once('-')
        && !base.is_empty()
        && cls.len() == 1
        && cls.chars().all(|c| c.is_ascii_alphabetic())
    {
        out.push(format!("{base}.{cls}"));
    }
    out.push(sym.to_string());
    if sym.contains('-') {
        let dotted = sym.replace('-', ".");
        if !out.contains(&dotted) {
            out.push(dotted);
        }
    } else if sym.contains('.') {
        let dashed = sym.replace('.', "-");
        if !out.contains(&dashed) {
            out.push(dashed);
        }
    }
    out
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

#[must_use]
pub fn parse_google_news_rss(xml: &str, symbol: &str, limit: usize) -> Vec<TextEvidenceRecord> {
    parse_rss_feed(xml, symbol, "google_news", "gnews", limit)
}

#[must_use]
pub fn parse_seeking_alpha_rss(xml: &str, symbol: &str, limit: usize) -> Vec<TextEvidenceRecord> {
    parse_rss_feed(xml, symbol, "seeking_alpha", "sa_rss", limit)
}

#[must_use]
pub fn parse_rss_feed(
    xml: &str,
    symbol: &str,
    source_name: &str,
    id_prefix: &str,
    limit: usize,
) -> Vec<TextEvidenceRecord> {
    parse_rss_feed_filtered(xml, symbol, source_name, id_prefix, None, limit)
}

pub fn parse_rss_feed_filtered(
    xml: &str,
    symbol: &str,
    source_name: &str,
    id_prefix: &str,
    company_name: Option<&str>,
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
    let mut seen_titles: std::collections::HashSet<String> = std::collections::HashSet::new();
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
                        let relevant = company_name
                            .is_none_or(|name| headline_matches_ticker(&title, symbol, Some(name)));
                        let trimmed_date = cur_pub_date.trim();
                        let normalized_rfc2822 =
                            if let Some(stripped) = trimmed_date.strip_suffix(" UTC") {
                                format!("{stripped} GMT")
                            } else {
                                trimmed_date.to_string()
                            };
                        if !title.is_empty()
                            && relevant
                            && let Ok(published_at) =
                                DateTime::parse_from_rfc2822(&normalized_rfc2822)
                                    .or_else(|_| DateTime::parse_from_rfc3339(trimmed_date))
                                    .map(|dt| dt.timestamp())
                        {
                            let (dedup_key, _) = crate::sources::normalize_headline_tokens(
                                &title, None, None, true,
                            );
                            if !dedup_key.is_empty() && !seen_titles.insert(dedup_key) {
                                continue;
                            }
                            let unique = crate::sources::canonicalize_news_url(&cur_link)
                                .unwrap_or_else(|| {
                                    if cur_link.is_empty() {
                                        title.clone()
                                    } else {
                                        cur_link.clone()
                                    }
                                });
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

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use crate::config::AppConfig;

    use super::*;

    fn serve_sa_requests(
        responses: Vec<(&'static str, &'static str)>,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let mut paths = Vec::new();
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0_u8; 1024];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("")
                    .to_string();
                paths.push(path);
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
            paths
        });
        (format!("http://{addr}"), handle)
    }

    fn test_clients() -> SourceClients {
        let mut clients = SourceClients::new(&AppConfig::default()).unwrap();
        clients.default_http = reqwest::Client::builder().no_proxy().build().unwrap();
        clients
    }

    const SAMPLE_SA_RSS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel>
  <item>
    <title>Berkshire Hathaway: Steady Cash Flows</title>
    <link>https://seekingalpha.com/article/4700001-brk</link>
    <pubDate>Thu, 03 Dec 2026 16:00:00 -0500</pubDate>
  </item>
</channel></rss>"#;

    #[test]
    fn seeking_alpha_symbol_candidates_orders_share_class_dot_first() {
        assert_eq!(seeking_alpha_symbol_candidates("AAPL"), vec!["AAPL"]);
        assert_eq!(
            seeking_alpha_symbol_candidates("BRK-B"),
            vec!["BRK.B", "BRK-B"]
        );
        assert_eq!(
            seeking_alpha_symbol_candidates("BRK.B"),
            vec!["BRK.B", "BRK-B"]
        );
        assert_eq!(
            seeking_alpha_symbol_candidates("BTC-USD"),
            vec!["BTC-USD", "BTC.USD"]
        );
    }

    #[tokio::test]
    async fn seeking_alpha_resolves_share_class_dot_variant_and_preserves_canonical_symbol() {
        let db = Db::open_in_memory().await.unwrap();
        let clients = test_clients();
        let (base, handle) = serve_sa_requests(vec![("200 OK", SAMPLE_SA_RSS)]);

        let items = fetch_seeking_alpha_rss_from_base(&clients, &db, &base, "BRK-B", None, false)
            .await
            .unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].symbol, "BRK-B");
        assert_eq!(items[0].source, "seeking_alpha");

        // Second call hits cache with no additional HTTP request.
        let cached = fetch_seeking_alpha_rss_from_base(&clients, &db, &base, "BRK-B", None, false)
            .await
            .unwrap();
        assert_eq!(cached.len(), 1);
        assert_eq!(handle.join().unwrap(), vec!["/BRK.B.xml"]);
    }

    #[tokio::test]
    async fn seeking_alpha_404_caches_absence_as_empty_without_error() {
        let db = Db::open_in_memory().await.unwrap();
        let clients = test_clients();
        let (base, handle) =
            serve_sa_requests(vec![("404 Not Found", ""), ("200 OK", SAMPLE_SA_RSS)]);

        let first = fetch_seeking_alpha_rss_from_base(&clients, &db, &base, "ROKU", None, false)
            .await
            .unwrap();
        assert!(first.is_empty());

        // Cached absence avoids hitting the 404 endpoint again.
        let second = fetch_seeking_alpha_rss_from_base(&clients, &db, &base, "ROKU", None, false)
            .await
            .unwrap();
        assert!(second.is_empty());

        // Explicit refresh bypasses the negative cache.
        let refreshed = fetch_seeking_alpha_rss_from_base(&clients, &db, &base, "ROKU", None, true)
            .await
            .unwrap();
        assert_eq!(refreshed.len(), 1);
        assert_eq!(refreshed[0].symbol, "ROKU");
        assert_eq!(handle.join().unwrap(), vec!["/ROKU.xml", "/ROKU.xml"]);
    }

    #[tokio::test]
    async fn seeking_alpha_403_still_returns_error() {
        let db = Db::open_in_memory().await.unwrap();
        let clients = test_clients();
        let (base, handle) = serve_sa_requests(vec![("403 Forbidden", "blocked")]);

        let err = fetch_seeking_alpha_rss_from_base(&clients, &db, &base, "ROKU", None, false)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("HTTP 403"));
        assert_eq!(handle.join().unwrap(), vec!["/ROKU.xml"]);
    }
}
