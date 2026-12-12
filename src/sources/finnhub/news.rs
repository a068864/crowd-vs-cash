use chrono::{Datelike, Duration, NaiveDate, Utc};
use serde::Deserialize;

use crate::db::Db;
use crate::db::repo::TextEvidenceRecord;
use crate::error::Result;
use crate::sources::{
    SourceClients, clean_snippet, evidence_id, headline_matches_ticker, parse_source_json,
};

use super::client::{FINNHUB_BASE, finnhub_get, finnhub_query_symbol};

const TTL_NEWS_RECENT_SECS: i64 = 6 * 3_600;
const TTL_NEWS_HIST_SECS: i64 = 30 * 86_400;

const FINNHUB_NEWS_LOOKBACK_DAYS: i64 = 90;
const FINNHUB_NEWS_TRUNCATION_CAP: usize = 200;
const MAX_NEWS_CALLS_PER_SYNC: usize = 10;

fn half_month_start(d: NaiveDate) -> NaiveDate {
    let start_day = if d.day() <= 15 { 1 } else { 16 };
    NaiveDate::from_ymd_opt(d.year(), d.month(), start_day).unwrap_or(d)
}

fn full_range_was_truncated(
    today: NaiveDate,
    start: NaiveDate,
    end: NaiveDate,
    raw_api_count: usize,
) -> bool {
    raw_api_count >= FINNHUB_NEWS_TRUNCATION_CAP
        && start == today - Duration::days(FINNHUB_NEWS_LOOKBACK_DAYS)
        && end == today
}

fn build_news_windows(today: NaiveDate) -> Vec<(NaiveDate, NaiveDate, bool)> {
    let earliest = today - Duration::days(FINNHUB_NEWS_LOOKBACK_DAYS);
    let mut windows = Vec::new();
    let current_start = half_month_start(today);
    windows.push((current_start, today, true));

    let mut cursor = current_start - Duration::days(1);
    while cursor >= earliest {
        let start = half_month_start(cursor);
        windows.push((start, cursor, false));
        cursor = start - Duration::days(1);
    }
    windows
}

#[derive(Debug, Deserialize)]
struct FinnhubNewsEntry {
    id: Option<i64>,
    datetime: Option<i64>,
    headline: Option<String>,
    source: Option<String>,
    url: Option<String>,
}

/// Fetches trailing 90 days in one request, falling back to cached half-month windows
/// and capped recent-window bisection when the full response is truncated.
pub async fn fetch_company_news_90d(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    company_name: Option<&str>,
    force_refresh: bool,
) -> Result<Vec<TextEvidenceRecord>> {
    fetch_company_news_90d_with_base(
        clients,
        db,
        FINNHUB_BASE,
        symbol,
        company_name,
        force_refresh,
        Utc::now().date_naive(),
    )
    .await
}

async fn fetch_company_news_90d_with_base(
    clients: &SourceClients,
    db: &Db,
    base_url: &str,
    symbol: &str,
    company_name: Option<&str>,
    force_refresh: bool,
    today: NaiveDate,
) -> Result<Vec<TextEvidenceRecord>> {
    let sym = symbol.trim().to_uppercase();
    let query_sym = finnhub_query_symbol(&sym);
    let earliest = today - Duration::days(FINNHUB_NEWS_LOOKBACK_DAYS);
    let windows = build_news_windows(today);

    // If closed historical half-month buckets are already cached, this ticker previously
    // truncated the 90-day probe—skip repeating the wasted probe on warm syncs.
    let closed_keys: Vec<String> = windows
        .iter()
        .filter(|&&(_, _, is_current)| !is_current)
        .map(|&(start, end, _)| {
            format!(
                "finnhub:news:{query_sym}:{}:{}",
                start.format("%Y-%m-%d"),
                end.format("%Y-%m-%d")
            )
        })
        .collect();
    let use_half_month_windows = db.cache_has_any_active(closed_keys).await?;

    let mut all_items: Vec<TextEvidenceRecord> = Vec::new();
    let mut queue: Vec<(NaiveDate, NaiveDate, bool, u8)> = if use_half_month_windows {
        windows
            .into_iter()
            .rev()
            .map(|(s, e, cur)| (s, e, cur, 0))
            .collect()
    } else {
        vec![(earliest, today, true, 0)]
    };
    let mut calls = 0usize;

    while let Some((start, end, is_current, depth)) = queue.pop() {
        if calls >= MAX_NEWS_CALLS_PER_SYNC && depth > 0 {
            continue;
        }
        let from_str = start.format("%Y-%m-%d").to_string();
        let to_str = end.format("%Y-%m-%d").to_string();
        let encoded = urlencoding::encode(&query_sym);
        let url = format!("{base_url}/company-news?symbol={encoded}&from={from_str}&to={to_str}");
        let cache_key = format!("finnhub:news:{query_sym}:{from_str}:{to_str}");
        let ttl = if is_current {
            TTL_NEWS_RECENT_SECS
        } else {
            TTL_NEWS_HIST_SECS
        };
        let force = is_current && force_refresh;

        calls += 1;
        let (raw_items, raw_api_count) =
            finnhub_get(clients, db, &cache_key, &url, ttl, force, |body| {
                parse_company_news_with_raw_len(body, &sym, company_name, 500)
            })
            .await?;

        if full_range_was_truncated(today, start, end, raw_api_count) {
            queue = build_news_windows(today)
                .into_iter()
                .rev()
                .map(|(s, e, cur)| (s, e, cur, 0))
                .collect();
            continue;
        }

        // Only bisect recent windows (within 30d) when both halves plus remaining baseline windows fit in budget
        let span_days = (end - start).num_days();
        let is_recent_win = (today - end).num_days() <= 30;
        if is_recent_win
            && calls + queue.len() + 2 <= MAX_NEWS_CALLS_PER_SYNC
            && raw_api_count >= FINNHUB_NEWS_TRUNCATION_CAP
            && span_days >= 3
            && depth < 1
        {
            let mid = start + Duration::days(span_days / 2);
            queue.push((start, mid, false, depth + 1));
            queue.push((mid + Duration::days(1), end, is_current, depth + 1));
        } else {
            all_items.extend(raw_items);
        }
    }

    Ok(all_items)
}

pub fn parse_company_news_json(
    body: &str,
    symbol: &str,
    limit: usize,
) -> Result<Vec<TextEvidenceRecord>> {
    parse_company_news_json_filtered(body, symbol, None, limit)
}

pub fn parse_company_news_json_filtered(
    body: &str,
    symbol: &str,
    company_name: Option<&str>,
    limit: usize,
) -> Result<Vec<TextEvidenceRecord>> {
    Ok(parse_company_news_with_raw_len(body, symbol, company_name, limit)?.0)
}

fn parse_company_news_with_raw_len(
    body: &str,
    symbol: &str,
    company_name: Option<&str>,
    limit: usize,
) -> Result<(Vec<TextEvidenceRecord>, usize)> {
    let entries: Vec<FinnhubNewsEntry> = parse_source_json("finnhub", "company news JSON", body)?;
    let raw_len = entries.len();

    let sym = symbol.to_uppercase();
    let mut out = Vec::new();

    for entry in entries {
        let Some(raw_headline) = entry.headline.filter(|h| !h.trim().is_empty()) else {
            continue;
        };
        let cleaned = clean_snippet(&raw_headline, 210);
        if cleaned.is_empty() {
            continue;
        }
        if company_name.is_some() && !headline_matches_ticker(&cleaned, &sym, company_name) {
            continue;
        }
        let title_or_text = match entry
            .source
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(pub_name) => clean_snippet(&format!("[{pub_name}] {cleaned}"), 240),
            None => cleaned,
        };
        let unique = entry
            .id
            .map(|i| i.to_string())
            .or_else(|| entry.url.clone())
            .unwrap_or_else(|| title_or_text.clone());

        out.push(TextEvidenceRecord {
            id: evidence_id("finnhub", &unique),
            symbol: sym.clone(),
            source: "finnhub".to_string(),
            published_at: entry
                .datetime
                .filter(|t| *t > 0)
                .unwrap_or_else(|| Utc::now().timestamp()),
            title_or_text,
            url: entry.url.filter(|u| !u.trim().is_empty()),
        });
        if limit > 0 && out.len() >= limit {
            break;
        }
    }

    Ok((out, raw_len))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn news_windows_align_to_half_months_and_stay_stable_across_days() {
        let d1 = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let w1 = build_news_windows(d1);
        let w2 = build_news_windows(d2);

        // First window is the current partial half-month and starts newest-first.
        assert_eq!(
            w1[0],
            (NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), d1, true)
        );
        assert_eq!(
            w2[0],
            (NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), d2, true)
        );
        // Closed historical buckets remain identical across consecutive days.
        assert_eq!(&w1[1..], &w2[1..]);
        assert!(!w1[1].2);
    }

    #[test]
    fn full_range_news_only_falls_back_when_truncated() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
        let earliest = today - Duration::days(FINNHUB_NEWS_LOOKBACK_DAYS);

        assert!(!full_range_was_truncated(today, earliest, today, 199));
        assert!(full_range_was_truncated(today, earliest, today, 200));
        assert!(!full_range_was_truncated(
            today,
            half_month_start(today),
            today,
            200
        ));
    }

    #[tokio::test]
    async fn truncated_news_respects_call_cap_and_warm_sync_skips_probe() {
        use std::io::{Read, Write};
        use std::net::{TcpListener, TcpStream};
        use std::num::NonZeroU32;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};

        use governor::{Quota, RateLimiter};

        use crate::config::AppConfig;

        let truncated_body: String = format!(
            "[{}]",
            (0..FINNHUB_NEWS_TRUNCATION_CAP)
                .map(|i| format!(
                    r#"{{"id":{i},"datetime":1700000000,"headline":"ACME headline {i}","source":"Reuters","url":"https://example.com/{i}"}}"#
                ))
                .collect::<Vec<_>>()
                .join(",")
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);
        let paths = Arc::new(Mutex::new(Vec::<String>::new()));
        let paths_srv = Arc::clone(&paths);
        let body_srv = truncated_body.clone();
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_srv.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut stream) = stream else { break };
                let mut buf = [0_u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("")
                    .to_string();
                paths_srv.lock().unwrap().push(path);
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body_srv}",
                    body_srv.len()
                );
            }
        });

        let mut clients = SourceClients::new(&AppConfig::default()).unwrap();
        clients.http = reqwest::Client::builder().no_proxy().build().unwrap();
        clients.finnhub_token = Some(reqwest::header::HeaderValue::from_static("test-token"));
        clients.finnhub_limiter = Arc::new(RateLimiter::direct(Quota::per_second(
            NonZeroU32::new(1000).unwrap(),
        )));
        let db = Db::open_in_memory().await.unwrap();
        let base_url = format!("http://{addr}");

        // 1. Cold truncated ticker: 1 probe + 7 baseline windows + 1 bisection = 10 calls max.
        let day1 = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
        let items = fetch_company_news_90d_with_base(
            &clients,
            &db,
            &base_url,
            "ACME",
            Some("Acme Corp"),
            false,
            day1,
        )
        .await
        .unwrap();
        assert!(!items.is_empty());
        let cold_paths = std::mem::take(&mut *paths.lock().unwrap());
        assert_eq!(cold_paths.len(), MAX_NEWS_CALLS_PER_SYNC, "{cold_paths:?}");
        assert!(cold_paths[0].contains("from=2026-09-07&to=2026-12-06"));
        assert!(
            cold_paths
                .iter()
                .any(|p| p.contains("from=2026-09-01&to=2026-09-15")),
            "oldest baseline window must still be covered: {cold_paths:?}"
        );

        // 2. Warm next-day sync: closed historical buckets are cached, so skip the wasted 90d probe.
        let day2 = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let _ = fetch_company_news_90d_with_base(
            &clients,
            &db,
            &base_url,
            "ACME",
            Some("Acme Corp"),
            false,
            day2,
        )
        .await
        .unwrap();
        let warm_paths = std::mem::take(&mut *paths.lock().unwrap());
        assert!(
            !warm_paths
                .iter()
                .any(|p| p.contains("from=2026-09-08&to=2026-12-07")),
            "warm active ticker should skip the 90-day probe: {warm_paths:?}"
        );
        assert!(
            warm_paths[0].contains("from=2026-12-01&to=2026-12-07"),
            "warm sync should start with the current half-month window: {warm_paths:?}"
        );
        assert!(warm_paths.len() <= 3, "{warm_paths:?}");

        stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(addr);
        handle.join().unwrap();
    }

    #[tokio::test]
    async fn share_class_news_queries_dotted_symbol_and_stores_canonical_symbol() {
        use std::io::{Read, Write};
        use std::net::{TcpListener, TcpStream};
        use std::num::NonZeroU32;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};

        use governor::{Quota, RateLimiter};

        use crate::config::AppConfig;

        let body = r#"[{"id":42,"datetime":1700000000,"headline":"Berkshire Hathaway reports earnings","source":"Reuters","url":"https://example.com/brk"}]"#;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);
        let paths = Arc::new(Mutex::new(Vec::<String>::new()));
        let paths_srv = Arc::clone(&paths);
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_srv.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut stream) = stream else { break };
                let mut buf = [0_u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("")
                    .to_string();
                paths_srv.lock().unwrap().push(path);
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });

        let mut clients = SourceClients::new(&AppConfig::default()).unwrap();
        clients.http = reqwest::Client::builder().no_proxy().build().unwrap();
        clients.finnhub_token = Some(reqwest::header::HeaderValue::from_static("test-token"));
        clients.finnhub_limiter = Arc::new(RateLimiter::direct(Quota::per_second(
            NonZeroU32::new(1000).unwrap(),
        )));
        let db = Db::open_in_memory().await.unwrap();
        let base_url = format!("http://{addr}");
        let day = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();

        let items = fetch_company_news_90d_with_base(
            &clients,
            &db,
            &base_url,
            "BRK-B",
            Some("Berkshire Hathaway"),
            false,
            day,
        )
        .await
        .unwrap();
        let req_paths = paths.lock().unwrap().clone();
        assert!(
            req_paths.iter().any(|p| p.contains("symbol=BRK.B")),
            "expected dotted symbol in HTTP query: {req_paths:?}"
        );
        assert!(!items.is_empty());
        assert!(items.iter().all(|item| item.symbol == "BRK-B"));

        stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(addr);
        handle.join().unwrap();
    }
}
