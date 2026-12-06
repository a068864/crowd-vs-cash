use chrono::{Datelike, Duration, NaiveDate, Utc};
use serde::Deserialize;

use crate::db::Db;
use crate::db::repo::TextEvidenceRecord;
use crate::error::Result;
use crate::sources::{SourceClients, clean_snippet, evidence_id, parse_source_json};

use super::client::{FINNHUB_BASE, finnhub_get};

const TTL_NEWS_RECENT_SECS: i64 = 6 * 3_600;
const TTL_NEWS_HIST_SECS: i64 = 30 * 86_400;

const FINNHUB_NEWS_LOOKBACK_DAYS: i64 = 90;
const FINNHUB_NEWS_TRUNCATION_CAP: usize = 200;
const MAX_NEWS_CALLS_PER_SYNC: usize = 10;

fn half_month_start(d: NaiveDate) -> NaiveDate {
    let start_day = if d.day() <= 15 { 1 } else { 16 };
    NaiveDate::from_ymd_opt(d.year(), d.month(), start_day).unwrap_or(d)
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

/// Fetches trailing 90 days of Finnhub company news in 15-day chunks (caching closed
/// historical windows for 30 days) with capped bisection on recent windows and company-name filtering.
pub async fn fetch_company_news_90d(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    company_name: Option<&str>,
    force_refresh: bool,
) -> Result<Vec<TextEvidenceRecord>> {
    let sym = symbol.trim().to_uppercase();
    let today = Utc::now().date_naive();
    let windows = build_news_windows(today);

    let mut all_items: Vec<TextEvidenceRecord> = Vec::new();
    let mut queue: Vec<(NaiveDate, NaiveDate, bool, u8)> = windows
        .into_iter()
        .rev()
        .map(|(s, e, cur)| (s, e, cur, 0))
        .collect();
    let mut calls = 0usize;

    while let Some((start, end, is_current, depth)) = queue.pop() {
        if calls >= MAX_NEWS_CALLS_PER_SYNC && depth > 0 {
            continue;
        }
        let from_str = start.format("%Y-%m-%d").to_string();
        let to_str = end.format("%Y-%m-%d").to_string();
        let encoded = urlencoding::encode(&sym);
        let url =
            format!("{FINNHUB_BASE}/company-news?symbol={encoded}&from={from_str}&to={to_str}");
        let cache_key = format!("finnhub:news:{sym}:{from_str}:{to_str}");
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

        // Only bisect recent windows (within 30d) when both halves fit in the call budget
        let span_days = (end - start).num_days();
        let is_recent_win = (today - end).num_days() <= 30;
        if is_recent_win
            && calls + 2 <= MAX_NEWS_CALLS_PER_SYNC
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
    let sym_low = sym.to_lowercase();
    let name_tokens: Vec<String> = company_name
        .map(|n| {
            n.to_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|t| t.len() >= 3)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();

    let mut out = Vec::new();

    for entry in entries {
        let Some(raw_headline) = entry.headline.filter(|h| !h.trim().is_empty()) else {
            continue;
        };
        let cleaned = clean_snippet(&raw_headline, 210);
        if cleaned.is_empty() {
            continue;
        }
        if company_name.is_some() && !headline_matches_ticker(&cleaned, &sym_low, &name_tokens) {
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

fn headline_matches_ticker(headline: &str, sym_low: &str, name_tokens: &[String]) -> bool {
    let tokens: Vec<&str> = headline
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.iter().any(|t| t.eq_ignore_ascii_case(sym_low)) {
        return true;
    }
    name_tokens
        .iter()
        .any(|nt| tokens.iter().any(|t| t.eq_ignore_ascii_case(nt)))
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
        assert_eq!(w1[0], (NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), d1, true));
        assert_eq!(w2[0], (NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), d2, true));
        // Closed historical buckets remain identical across consecutive days.
        assert_eq!(&w1[1..], &w2[1..]);
        assert!(!w1[1].2);
    }
}
