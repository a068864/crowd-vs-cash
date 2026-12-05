use std::collections::{HashMap, HashSet};
use std::time::Duration as StdDuration;

use chrono::{Datelike, Duration, NaiveDate, Timelike, Utc, Weekday};
use futures::stream::{self, StreamExt};

use crate::db::Db;
use crate::error::Result;
use crate::sources::SourceClients;

const TTL_FINRA_HISTORICAL_SECS: i64 = 30 * 86_400;
const TTL_FINRA_RECENT_SECS: i64 = 12 * 3_600;
const TTL_FINRA_MISSING_RECENT_SECS: i64 = 2 * 3_600;
const TTL_FINRA_MISSING_HIST_SECS: i64 = 6 * 3_600;
const LOOKBACK_CALENDAR_DAYS: i64 = 95;
const FINRA_CONCURRENCY: usize = 4;

#[derive(Debug, Clone, PartialEq)]
pub struct FinraShortRow {
    pub trade_date: String,
    pub symbol: String,
    pub short_vol: f64,
    pub short_exempt_vol: f64,
    pub total_vol: f64,
    pub short_ratio: f64,
}

/// Returns true if `date` is a recurring NYSE full-day holiday or a known one-off closure.
pub fn is_us_market_holiday(date: NaiveDate) -> bool {
    // National Day of Mourning for Jimmy Carter; one-off closures cannot be derived from rules.
    if date == NaiveDate::from_ymd_opt(2025, 1, 9).unwrap() {
        return true;
    }

    let year = date.year();
    let fixed_holiday = [(1, 1), (7, 4), (12, 25)]
        .into_iter()
        .chain((year >= 2022).then_some((6, 19)))
        .any(|(month, day)| {
            observed_fixed_holiday(year, month, day) == date
                || (month == 1 && observed_fixed_holiday(year + 1, month, day) == date)
        });

    fixed_holiday
        || nth_weekday(year, 1, Weekday::Mon, 3) == date
        || nth_weekday(year, 2, Weekday::Mon, 3) == date
        || easter_sunday(year) - Duration::days(2) == date
        || NaiveDate::from_ymd_opt(year, 5, 31).unwrap()
            - Duration::days(i64::from(
                NaiveDate::from_ymd_opt(year, 5, 31)
                    .unwrap()
                    .weekday()
                    .num_days_from_monday(),
            ))
            == date
        || nth_weekday(year, 9, Weekday::Mon, 1) == date
        || nth_weekday(year, 11, Weekday::Thu, 4) == date
}

fn observed_fixed_holiday(year: i32, month: u32, day: u32) -> NaiveDate {
    let actual = NaiveDate::from_ymd_opt(year, month, day).unwrap();
    match actual.weekday() {
        // NYSE does not observe a Saturday New Year's Day on the preceding Friday.
        Weekday::Sat if month == 1 && day == 1 => actual,
        Weekday::Sat => actual - Duration::days(1),
        Weekday::Sun => actual + Duration::days(1),
        _ => actual,
    }
}

fn nth_weekday(year: i32, month: u32, weekday: Weekday, nth: u32) -> NaiveDate {
    let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap();
    let offset = (7 + weekday.num_days_from_monday() - first.weekday().num_days_from_monday()) % 7;
    first + Duration::days(i64::from(offset + 7 * (nth - 1)))
}

/// Gregorian Easter computus, used only to derive Good Friday.
fn easter_sunday(year: i32) -> NaiveDate {
    let a = year % 19;
    let b = year / 100;
    let c = year % 100;
    let d = b / 4;
    let e = b % 4;
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let i = c / 4;
    let k = c % 4;
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = (h + l - 7 * m + 114) / 31;
    let day = (h + l - 7 * m + 114) % 31 + 1;
    NaiveDate::from_ymd_opt(year, month as u32, day as u32).unwrap()
}

/// Computes the latest trading date expected after FINRA's conservative 19:00 US/Eastern cutoff.
pub fn latest_expected_finra_trade_date(now_utc: chrono::DateTime<Utc>) -> NaiveDate {
    let year = now_utc.year();
    let dst_start = nth_weekday(year, 3, Weekday::Sun, 2)
        .and_hms_opt(7, 0, 0)
        .unwrap();
    let dst_end = nth_weekday(year, 11, Weekday::Sun, 1)
        .and_hms_opt(6, 0, 0)
        .unwrap();
    let eastern_offset_hours = if (dst_start..dst_end).contains(&now_utc.naive_utc()) {
        4
    } else {
        5
    };
    let eastern = now_utc - Duration::hours(eastern_offset_hours);
    let mut day = eastern.date_naive();
    if eastern.hour() < 19 {
        day -= Duration::days(1);
    }
    while matches!(day.weekday(), Weekday::Sat | Weekday::Sun) || is_us_market_holiday(day) {
        day -= Duration::days(1);
    }
    day
}

/// Syncs FINRA Reg SHO consolidated NMS daily short-sale volume files (`CNMSshvolYYYYMMDD.txt`)
/// over the past ~95 calendar days with US/Eastern publication awareness, algorithmic market-holiday
/// skipping, bounded concurrency, transient-error retry, and `FORFshvol` OTC fallback.
pub async fn sync_finra_short_volume(
    clients: &SourceClients,
    db: &Db,
    symbols: &[String],
    force_refresh_latest: bool,
) -> Result<usize> {
    if symbols.is_empty() {
        return Ok(0);
    }

    let wanted: HashSet<String> = symbols.iter().map(|s| s.to_uppercase()).collect();
    let anchor = latest_expected_finra_trade_date(Utc::now());

    let mut trading_days: Vec<(usize, NaiveDate)> = Vec::new();
    for offset in 0..LOOKBACK_CALENDAR_DAYS {
        let day = anchor - Duration::days(offset);
        if matches!(day.weekday(), Weekday::Sat | Weekday::Sun) || is_us_market_holiday(day) {
            continue;
        }
        trading_days.push((offset as usize, day));
    }

    let (mut batch, net_err_count, last_err_msg) = fetch_finra_prefix(
        clients,
        db,
        "CNMS",
        &trading_days,
        &wanted,
        force_refresh_latest,
    )
    .await?;

    // Check if any requested symbols received zero CNMS rows (e.g., OTC equities / ADRs)
    let matched_syms: HashSet<String> = batch.iter().map(|r| r.0.clone()).collect();
    let missing_syms: HashSet<String> = wanted
        .iter()
        .filter(|s| !matched_syms.contains(*s))
        .cloned()
        .collect();

    if !missing_syms.is_empty() && net_err_count < 3 {
        // Check FORFshvol (OTC Reporting Facility) across trading days for unmatched tickers
        if let Ok((otc_batch, _, _)) = fetch_finra_prefix(
            clients,
            db,
            "FORF",
            &trading_days,
            &missing_syms,
            force_refresh_latest,
        )
        .await
        {
            batch.extend(otc_batch);
        }
    }

    let n = batch.len();
    if n > 0 {
        db.upsert_finra_short_rows(&batch).await?;
    } else if net_err_count >= 3 {
        return Err(crate::error::CvcError::Source {
            source_name: "finra".into(),
            message: format!(
                "failed after {net_err_count} network errors: {}",
                last_err_msg.unwrap_or_else(|| "unknown error".into())
            ),
        });
    }

    Ok(n)
}

async fn fetch_finra_prefix(
    clients: &SourceClients,
    db: &Db,
    prefix: &str,
    trading_days: &[(usize, NaiveDate)],
    wanted: &HashSet<String>,
    force_refresh_latest: bool,
) -> Result<(Vec<(String, String, f64, f64, f64)>, usize, Option<String>)> {
    let mut batch: Vec<(String, String, f64, f64, f64)> = Vec::new();
    let mut to_fetch: Vec<(usize, String, String, i64)> = Vec::new();

    for &(offset, day) in trading_days {
        let ymd_compact = day.format("%Y%m%d").to_string();
        let cache_key = format!("finra:{}:{ymd_compact}", prefix.to_lowercase());
        let url =
            format!("https://cdn.finra.org/equity/regsho/daily/{prefix}shvol{ymd_compact}.txt");
        let is_recent = offset <= 3;
        let ttl = if is_recent {
            TTL_FINRA_RECENT_SECS
        } else {
            TTL_FINRA_HISTORICAL_SECS
        };

        if !(is_recent && force_refresh_latest)
            && let Some(hit) = db.cache_get(&cache_key, false).await?
        {
            if hit.body_text == "__HOLIDAY__" || hit.body_text == "__UNAVAILABLE__" {
                continue;
            }
            for row in parse_finra_short_vol_txt(&hit.body_text, Some(wanted)) {
                batch.push((
                    row.symbol,
                    row.trade_date,
                    row.short_vol,
                    row.total_vol,
                    row.short_ratio,
                ));
            }
            continue;
        }

        to_fetch.push((offset, cache_key, url, ttl));
    }

    let mut net_errors = 0usize;
    let mut last_err: Option<String> = None;

    let results = stream::iter(to_fetch.into_iter().map(|(offset, cache_key, url, ttl)| {
        let http = clients.default_http.clone();
        async move {
            let mut attempt_err = None;
            for attempt in 0..2 {
                match http.get(&url).send().await {
                    Ok(resp) => {
                        let status = resp.status().as_u16();
                        if (status == 429 || status >= 500) && attempt == 0 {
                            tokio::time::sleep(StdDuration::from_millis(600)).await;
                            continue;
                        }
                        if status == 403 || status == 404 {
                            return (offset, cache_key, ttl, Ok(None));
                        }
                        if !resp.status().is_success() {
                            return (offset, cache_key, ttl, Err(format!("HTTP {status}")));
                        }
                        match resp.text().await {
                            Ok(body) => return (offset, cache_key, ttl, Ok(Some(body))),
                            Err(e) => return (offset, cache_key, ttl, Err(e.to_string())),
                        }
                    }
                    Err(e) => {
                        attempt_err = Some(e.to_string());
                        if attempt == 0 {
                            tokio::time::sleep(StdDuration::from_millis(500)).await;
                        }
                    }
                }
            }
            (
                offset,
                cache_key,
                ttl,
                Err(attempt_err.unwrap_or_else(|| "request failed".into())),
            )
        }
    }))
    .buffer_unordered(FINRA_CONCURRENCY)
    .collect::<Vec<_>>()
    .await;

    for (offset, cache_key, ttl, res) in results {
        match res {
            Ok(Some(body)) => {
                let _ = db.cache_put(&cache_key, &body, ttl).await;
                for row in parse_finra_short_vol_txt(&body, Some(wanted)) {
                    batch.push((
                        row.symbol,
                        row.trade_date,
                        row.short_vol,
                        row.total_vol,
                        row.short_ratio,
                    ));
                }
            }
            Ok(None) => {
                // Never poison historical cache for 30 days on a transient 403/404;
                // use short negative TTL (2h recent, 6h historical).
                let neg_ttl = if offset <= 3 {
                    TTL_FINRA_MISSING_RECENT_SECS
                } else {
                    TTL_FINRA_MISSING_HIST_SECS
                };
                let _ = db.cache_put(&cache_key, "__UNAVAILABLE__", neg_ttl).await;
            }
            Err(msg) => {
                net_errors += 1;
                last_err = Some(msg);
            }
        }
    }

    Ok((batch, net_errors, last_err))
}

fn finra_symbol_aliases(sym: &str) -> Vec<String> {
    let up = sym.trim().to_uppercase();
    let mut aliases = vec![up.clone()];
    if let Some((base, cls)) = up.split_once('-').or_else(|| up.split_once('.'))
        && !base.is_empty()
        && cls.len() == 1
        && cls.chars().all(|c| c.is_ascii_alphabetic())
    {
        for candidate in [
            format!("{base}-{cls}"),
            format!("{base}.{cls}"),
            format!("{base}/{cls}"),
            format!("{base} {cls}"),
            format!("{base}{cls}"),
        ] {
            if !aliases.contains(&candidate) {
                aliases.push(candidate);
            }
        }
    }
    aliases
}

/// Pure parser for FINRA Reg SHO pipe-delimited daily files (`CNMSshvolYYYYMMDD.txt`, `FORFshvolYYYYMMDD.txt`).
/// Format: `Date|Symbol|ShortVolume|ShortExemptVolume|TotalVolume|Market`
/// Supports FINRA's Feb 23, 2026 fractional share reporting (floating-point volumes up to 6 decimals)
/// and maps share-class ticker variants (`BRK.B`/`BRKB`/`BRK/B`/`BRK B`) back to the requested canonical symbol.
pub fn parse_finra_short_vol_txt(
    content: &str,
    filter_symbols: Option<&HashSet<String>>,
) -> Vec<FinraShortRow> {
    let alias_map: Option<HashMap<String, String>> = filter_symbols.map(|wanted| {
        let mut map = HashMap::with_capacity(wanted.len() * 2);
        // Insert expanded aliases first, then exact requested symbols so exact matches win.
        for sym in wanted {
            let canonical = sym.trim().to_uppercase();
            for alias in finra_symbol_aliases(&canonical) {
                map.entry(alias).or_insert_with(|| canonical.clone());
            }
        }
        for sym in wanted {
            let canonical = sym.trim().to_uppercase();
            map.insert(canonical.clone(), canonical);
        }
        map
    });
    let mut out = Vec::new();

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("Date|") {
            continue;
        }
        let cols: Vec<&str> = line.split('|').collect();
        if cols.len() < 5 {
            continue;
        }

        let raw_date = cols[0].trim();
        if raw_date.len() != 8 || !raw_date.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }

        let raw_symbol = cols[1].trim().to_uppercase();
        if raw_symbol.is_empty() {
            continue;
        }
        let symbol = match &alias_map {
            Some(map) => match map.get(&raw_symbol) {
                Some(canonical) => canonical.clone(),
                None => continue,
            },
            None => raw_symbol,
        };

        let short_vol: f64 = match cols[2].trim().parse() {
            Ok(v) if v >= 0.0 => v,
            _ => continue,
        };
        let short_exempt_vol: f64 = cols[3].trim().parse().unwrap_or(0.0);
        let total_vol: f64 = match cols[4].trim().parse() {
            Ok(v) if v > 0.0 => v,
            _ => continue,
        };

        let trade_date = match NaiveDate::parse_from_str(raw_date, "%Y%m%d") {
            Ok(d) => d.format("%Y-%m-%d").to_string(),
            Err(_) => continue,
        };

        let short_ratio = (short_vol / total_vol).clamp(0.0, 1.0);
        out.push(FinraShortRow {
            trade_date,
            symbol,
            short_vol,
            short_exempt_vol,
            total_vol,
            short_ratio,
        });
    }

    out
}
