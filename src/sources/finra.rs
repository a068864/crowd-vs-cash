use std::collections::{HashMap, HashSet};

use chrono::{Datelike, Duration, NaiveDate, Timelike, Utc, Weekday};
use futures::stream::{self, StreamExt};

use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::{HttpProfile, SourceClients};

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
#[must_use]
pub fn is_us_market_holiday(date: NaiveDate) -> bool {
    // National Day of Mourning for Jimmy Carter; one-off closures cannot be derived from rules.
    if NaiveDate::from_ymd_opt(2025, 1, 9) == Some(date) {
        return true;
    }

    let year = date.year();
    let fixed_holiday = [(1, 1), (7, 4), (12, 25)]
        .into_iter()
        .chain((year >= 2022).then_some((6, 19)))
        .any(|(month, day)| {
            observed_fixed_holiday(year, month, day) == Some(date)
                || (month == 1 && observed_fixed_holiday(year + 1, month, day) == Some(date))
        });

    let good_friday = easter_sunday(year).map(|d| d - Duration::days(2));
    let memorial_day = NaiveDate::from_ymd_opt(year, 5, 31)
        .map(|d| d - Duration::days(i64::from(d.weekday().num_days_from_monday())));

    fixed_holiday
        || nth_weekday(year, 1, Weekday::Mon, 3) == Some(date)
        || nth_weekday(year, 2, Weekday::Mon, 3) == Some(date)
        || good_friday == Some(date)
        || memorial_day == Some(date)
        || nth_weekday(year, 9, Weekday::Mon, 1) == Some(date)
        || nth_weekday(year, 11, Weekday::Thu, 4) == Some(date)
}

fn observed_fixed_holiday(year: i32, month: u32, day: u32) -> Option<NaiveDate> {
    let actual = NaiveDate::from_ymd_opt(year, month, day)?;
    Some(match actual.weekday() {
        // NYSE does not observe a Saturday New Year's Day on the preceding Friday.
        Weekday::Sat if month == 1 && day == 1 => actual,
        Weekday::Sat => actual - Duration::days(1),
        Weekday::Sun => actual + Duration::days(1),
        _ => actual,
    })
}

fn nth_weekday(year: i32, month: u32, weekday: Weekday, nth: u32) -> Option<NaiveDate> {
    let first = NaiveDate::from_ymd_opt(year, month, 1)?;
    let offset = (7 + weekday.num_days_from_monday() - first.weekday().num_days_from_monday()) % 7;
    Some(first + Duration::days(i64::from(offset + 7 * (nth - 1))))
}

/// Gregorian Easter computus, used only to derive Good Friday.
fn easter_sunday(year: i32) -> Option<NaiveDate> {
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
    let month = u32::try_from((h + l - 7 * m + 114) / 31).ok()?;
    let day = u32::try_from((h + l - 7 * m + 114) % 31 + 1).ok()?;
    NaiveDate::from_ymd_opt(year, month, day)
}

/// Computes the latest trading date expected after FINRA's conservative 19:00 US/Eastern cutoff.
#[must_use]
pub fn latest_expected_finra_trade_date(now_utc: chrono::DateTime<Utc>) -> NaiveDate {
    let year = now_utc.year();
    let dst_start = nth_weekday(year, 3, Weekday::Sun, 2).and_then(|d| d.and_hms_opt(7, 0, 0));
    let dst_end = nth_weekday(year, 11, Weekday::Sun, 1).and_then(|d| d.and_hms_opt(6, 0, 0));
    let eastern_offset_hours = match (dst_start, dst_end) {
        (Some(start), Some(end)) if (start..end).contains(&now_utc.naive_utc()) => 4,
        _ => 5,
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

/// Fetches FINRA Reg SHO consolidated NMS daily short-sale volume rows (`CNMSshvolYYYYMMDD.txt`)
/// over the past ~95 calendar days with US/Eastern publication awareness, algorithmic market-holiday
/// skipping, bounded concurrency, transient-error retry, and `FORFshvol` OTC fallback.
pub async fn fetch_finra_short_volume(
    clients: &SourceClients,
    db: &Db,
    symbols: &[String],
    force_refresh_latest: bool,
) -> Result<Vec<FinraShortRow>> {
    if symbols.is_empty() {
        return Ok(Vec::new());
    }

    let wanted: HashSet<String> = symbols.iter().map(|s| s.to_uppercase()).collect();
    let anchor = latest_expected_finra_trade_date(Utc::now());

    let mut trading_days: Vec<(usize, NaiveDate)> = Vec::new();
    for offset in 0..LOOKBACK_CALENDAR_DAYS {
        let day = anchor - Duration::days(offset);
        if matches!(day.weekday(), Weekday::Sat | Weekday::Sun) || is_us_market_holiday(day) {
            continue;
        }
        trading_days.push((usize::try_from(offset).unwrap_or(usize::MAX), day));
    }

    let (mut batch, mut net_err_count, mut last_err_msg) = fetch_finra_prefix(
        clients,
        db,
        "CNMS",
        &trading_days,
        &wanted,
        force_refresh_latest,
    )
    .await?;

    // Check if any requested symbols received zero CNMS rows (e.g., OTC equities / ADRs)
    let matched_syms: HashSet<String> = batch.iter().map(|r| r.symbol.clone()).collect();
    let missing_syms: HashSet<String> = wanted
        .iter()
        .filter(|s| !matched_syms.contains(*s))
        .cloned()
        .collect();

    if !missing_syms.is_empty() && net_err_count < 3 {
        // Check FORFshvol (OTC Reporting Facility) across trading days for unmatched tickers
        match fetch_finra_prefix(
            clients,
            db,
            "FORF",
            &trading_days,
            &missing_syms,
            force_refresh_latest,
        )
        .await
        {
            Ok((otc_batch, otc_errs, otc_last_err)) => {
                batch.extend(otc_batch);
                net_err_count = net_err_count.saturating_add(otc_errs);
                if last_err_msg.is_none() {
                    last_err_msg = otc_last_err;
                }
            }
            Err(e @ CvcError::Db(_)) => return Err(e),
            Err(e) => {
                tracing::debug!(error = %e, "FINRA FORF fallback failed");
                net_err_count = net_err_count.saturating_add(1);
                last_err_msg.get_or_insert_with(|| e.to_string());
            }
        }
    }

    if batch.is_empty() && net_err_count >= 3 {
        return Err(CvcError::source(
            "finra",
            format!(
                "failed after {net_err_count} network errors: {}",
                last_err_msg.unwrap_or_else(|| "unknown error".into())
            ),
        ));
    }

    Ok(batch)
}

async fn fetch_finra_prefix(
    clients: &SourceClients,
    db: &Db,
    prefix: &str,
    trading_days: &[(usize, NaiveDate)],
    wanted: &HashSet<String>,
    force_refresh_latest: bool,
) -> Result<(Vec<FinraShortRow>, usize, Option<String>)> {
    let mut batch: Vec<FinraShortRow> = Vec::new();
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
            batch.extend(parse_finra_short_vol_txt(&hit.body_text, Some(wanted)));
            continue;
        }

        to_fetch.push((offset, cache_key, url, ttl));
    }

    let mut net_errors = 0usize;
    let mut last_err: Option<String> = None;

    let results = stream::iter(to_fetch.into_iter().map(|(offset, cache_key, url, ttl)| {
        let clients = clients.clone();
        async move {
            let res = clients
                .fetch_optional_text_with_retry(
                    HttpProfile::Default,
                    Some(&clients.finra_limiter),
                    "finra",
                    &cache_key,
                    &url,
                )
                .await
                .map_err(|e| match e {
                    CvcError::Source { message, .. } => message,
                    other => other.to_string(),
                });
            (offset, cache_key, ttl, res)
        }
    }))
    .buffer_unordered(FINRA_CONCURRENCY)
    .collect::<Vec<_>>()
    .await;

    for (offset, cache_key, ttl, res) in results {
        match res {
            Ok(Some(body)) => {
                let head: String = body.trim_start().chars().take(64).collect();
                let low = head.to_ascii_lowercase();
                if low.starts_with("<!doctype html")
                    || low.starts_with("<html")
                    || !body.contains('|')
                {
                    tracing::warn!(cache_key, "ignoring non-FINRA/HTML response instead of caching");
                    continue;
                }
                if let Err(e) = db.cache_put(&cache_key, &body, ttl).await {
                    tracing::warn!(cache_key, error = %e, "failed caching FINRA response");
                }
                batch.extend(parse_finra_short_vol_txt(&body, Some(wanted)));
            }
            Ok(None) => {
                // Never poison historical cache for 30 days on a transient 403/404;
                // use short negative TTL (2h recent, 6h historical).
                let neg_ttl = if offset <= 3 {
                    TTL_FINRA_MISSING_RECENT_SECS
                } else {
                    TTL_FINRA_MISSING_HIST_SECS
                };
                if let Err(e) = db.cache_put(&cache_key, "__UNAVAILABLE__", neg_ttl).await {
                    tracing::warn!(cache_key, error = %e, "failed caching FINRA negative response");
                }
            }
            Err(msg) => {
                net_errors += 1;
                last_err = Some(msg);
            }
        }
    }

    Ok((batch, net_errors, last_err))
}

fn finra_symbol_aliases(sym: &str) -> Vec<(String, u8)> {
    let up = sym.trim().to_uppercase();
    // Priority 0 = exact symbol; Priority 1 = separator-delimited share class;
    // Priority 2 = separator-less concatenation fallback (lower priority than exact/separator
    // matches so e.g. MET-A prefers MET A when present, while BRKB maps back to BRK-B).
    let mut aliases = vec![(up.clone(), 0u8)];
    if let Some((base, cls)) = crate::sources::split_share_class(&up, true) {
        for (candidate, prio) in [
            (format!("{base}-{cls}"), 1u8),
            (format!("{base}.{cls}"), 1u8),
            (format!("{base}/{cls}"), 1u8),
            (format!("{base} {cls}"), 1u8),
            (format!("{base}{cls}"), 2u8),
        ] {
            if !aliases.iter().any(|(a, _)| a == &candidate) {
                aliases.push((candidate, prio));
            }
        }
    }
    aliases
}

/// Pure parser for FINRA Reg SHO pipe-delimited daily files (`CNMSshvolYYYYMMDD.txt`, `FORFshvolYYYYMMDD.txt`).
/// Format: `Date|Symbol|ShortVolume|ShortExemptVolume|TotalVolume|Market`
/// Supports FINRA's Feb 23, 2026 fractional share reporting (floating-point volumes up to 6 decimals)
/// and maps share-class ticker variants (`BRK.B`/`BRKB`/`BRK/B`/`BRK B`) back to the requested canonical symbol.
#[must_use]
pub fn parse_finra_short_vol_txt(
    content: &str,
    filter_symbols: Option<&HashSet<String>>,
) -> Vec<FinraShortRow> {
    let alias_map: Option<HashMap<String, (String, u8)>> = filter_symbols.map(|wanted| {
        let mut map: HashMap<String, (String, u8)> = HashMap::with_capacity(wanted.len() * 2);
        for sym in wanted {
            let canonical = sym.trim().to_uppercase();
            for (alias, prio) in finra_symbol_aliases(&canonical) {
                map.entry(alias)
                    .and_modify(|cur| {
                        if prio < cur.1 {
                            *cur = (canonical.clone(), prio);
                        }
                    })
                    .or_insert_with(|| (canonical.clone(), prio));
            }
        }
        map
    });
    let mut by_key: std::collections::BTreeMap<(String, String), (u8, FinraShortRow)> =
        std::collections::BTreeMap::new();

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("Date|") {
            continue;
        }
        let mut cols = line.split('|');
        let (Some(c0), Some(c1), Some(c2), Some(c3), Some(c4)) = (
            cols.next(),
            cols.next(),
            cols.next(),
            cols.next(),
            cols.next(),
        ) else {
            continue;
        };

        let raw_date = c0.trim();
        if raw_date.len() != 8 || !raw_date.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }

        let raw_symbol = c1.trim().to_uppercase();
        if raw_symbol.is_empty() {
            continue;
        }
        let (symbol, match_prio) = match &alias_map {
            Some(map) => match map.get(&raw_symbol) {
                Some((canonical, prio)) => (canonical.clone(), *prio),
                None => continue,
            },
            None => (raw_symbol, 0u8),
        };

        let short_vol: f64 = match c2.trim().parse::<f64>() {
            Ok(v) if v.is_finite() && v >= 0.0 => v,
            _ => continue,
        };
        let short_exempt_vol: f64 = c3
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0);
        let total_vol: f64 = match c4.trim().parse::<f64>() {
            Ok(v) if v.is_finite() && v > 0.0 => v,
            _ => continue,
        };
        if short_vol > total_vol * (1.0 + 1e-6) {
            continue;
        }

        let trade_date = match NaiveDate::parse_from_str(raw_date, "%Y%m%d") {
            Ok(d) => d.format("%Y-%m-%d").to_string(),
            Err(_) => continue,
        };

        let short_ratio = (short_vol / total_vol).clamp(0.0, 1.0);
        let key = (symbol.clone(), trade_date.clone());
        let row = FinraShortRow {
            trade_date,
            symbol,
            short_vol,
            short_exempt_vol,
            total_vol,
            short_ratio,
        };
        match by_key.get_mut(&key) {
            Some((existing_prio, _)) if *existing_prio < match_prio => {}
            Some((existing_prio, existing)) if *existing_prio == match_prio => {
                existing.short_vol += row.short_vol;
                existing.short_exempt_vol += row.short_exempt_vol;
                existing.total_vol += row.total_vol;
                existing.short_ratio = if existing.total_vol > 0.0 {
                    (existing.short_vol / existing.total_vol).clamp(0.0, 1.0)
                } else {
                    0.0
                };
            }
            _ => {
                by_key.insert(key, (match_prio, row));
            }
        }
    }

    by_key.into_values().map(|(_, row)| row).collect()
}
