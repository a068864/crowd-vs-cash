use std::collections::HashSet;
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

/// Returns true if `date` is a scheduled US equity market holiday (NYSE/Nasdaq, 2024–2027).
pub fn is_us_market_holiday(date: NaiveDate) -> bool {
    let y = date.year();
    let m = date.month();
    let d = date.day();
    matches!(
        (y, m, d),
        // 2024
        (2024, 1, 1)
            | (2024, 1, 15)
            | (2024, 2, 19)
            | (2024, 3, 29)
            | (2024, 5, 27)
            | (2024, 6, 19)
            | (2024, 7, 4)
            | (2024, 9, 2)
            | (2024, 11, 28)
            | (2024, 12, 25)
            // 2025
            | (2025, 1, 1)
            | (2025, 1, 9) // National Day of Mourning (Jimmy Carter)
            | (2025, 1, 20)
            | (2025, 2, 17)
            | (2025, 4, 18)
            | (2025, 5, 26)
            | (2025, 6, 19)
            | (2025, 7, 4)
            | (2025, 9, 1)
            | (2025, 11, 27)
            | (2025, 12, 25)
            // 2026
            | (2026, 1, 1)
            | (2026, 1, 19)
            | (2026, 2, 16)
            | (2026, 4, 3)
            | (2026, 5, 25)
            | (2026, 6, 19)
            | (2026, 7, 3) // Observed Independence Day
            | (2026, 9, 7)
            | (2026, 11, 26)
            | (2026, 12, 25)
            // 2027
            | (2027, 1, 1)
            | (2027, 1, 18)
            | (2027, 2, 15)
            | (2027, 3, 26)
            | (2027, 5, 31)
            | (2027, 6, 18) // Observed Juneteenth
            | (2027, 7, 5)  // Observed Independence Day
            | (2027, 9, 6)
            | (2027, 11, 25)
            | (2027, 12, 24) // Observed Christmas
    )
}

/// Computes the latest US/Eastern trading date expected to have published FINRA Reg SHO files
/// (FINRA publishes daily files no later than ~6:00 PM ET; use conservative 19:00 EST cutoff).
pub fn latest_expected_finra_trade_date(now_utc: chrono::DateTime<Utc>) -> NaiveDate {
    let approx_et = now_utc - Duration::hours(5);
    let mut day = approx_et.date_naive();
    if approx_et.hour() < 19 {
        day -= Duration::days(1);
    }
    while matches!(day.weekday(), Weekday::Sat | Weekday::Sun) || is_us_market_holiday(day) {
        day -= Duration::days(1);
    }
    day
}

/// Syncs FINRA Reg SHO consolidated NMS daily short-sale volume files (`CNMSshvolYYYYMMDD.txt`)
/// over the past ~95 calendar days with US/Eastern publication awareness, static market-holiday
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
    let mut to_fetch: Vec<(usize, NaiveDate, String, String, i64)> = Vec::new();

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

        if !(is_recent && force_refresh_latest) {
            if let Some(hit) = db.cache_get(&cache_key, false).await? {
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
        }

        to_fetch.push((offset, day, cache_key, url, ttl));
    }

    let mut net_errors = 0usize;
    let mut last_err: Option<String> = None;

    let results = stream::iter(to_fetch.into_iter().map(|(offset, day, cache_key, url, ttl)| {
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
                            return (offset, day, cache_key, ttl, Ok(None));
                        }
                        if !resp.status().is_success() {
                            return (
                                offset,
                                day,
                                cache_key,
                                ttl,
                                Err(format!("HTTP {status}")),
                            );
                        }
                        match resp.text().await {
                            Ok(body) => return (offset, day, cache_key, ttl, Ok(Some(body))),
                            Err(e) => return (offset, day, cache_key, ttl, Err(e.to_string())),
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
                day,
                cache_key,
                ttl,
                Err(attempt_err.unwrap_or_else(|| "request failed".into())),
            )
        }
    }))
    .buffer_unordered(FINRA_CONCURRENCY)
    .collect::<Vec<_>>()
    .await;

    for (offset, day, cache_key, ttl, res) in results {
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
                // use short negative TTL (2h recent, 6h historical) unless verified holiday.
                let neg_ttl = if is_us_market_holiday(day) {
                    TTL_FINRA_HISTORICAL_SECS
                } else if offset <= 3 {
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

/// Pure parser for FINRA Reg SHO pipe-delimited daily files (`CNMSshvolYYYYMMDD.txt`, `FORFshvolYYYYMMDD.txt`).
/// Format: `Date|Symbol|ShortVolume|ShortExemptVolume|TotalVolume|Market`
/// Supports FINRA's Feb 23, 2026 fractional share reporting (floating-point volumes up to 6 decimals).
pub fn parse_finra_short_vol_txt(
    content: &str,
    filter_symbols: Option<&HashSet<String>>,
) -> Vec<FinraShortRow> {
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

        let symbol = cols[1].trim().to_uppercase();
        if symbol.is_empty() {
            continue;
        }
        if let Some(wanted) = filter_symbols {
            if !wanted.contains(&symbol) {
                continue;
            }
        }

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
