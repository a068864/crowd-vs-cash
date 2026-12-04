use std::collections::HashSet;

use chrono::{Datelike, Duration, NaiveDate, Utc, Weekday};

use crate::db::Db;
use crate::error::Result;
use crate::sources::SourceClients;

const TTL_FINRA_HISTORICAL_SECS: i64 = 30 * 86_400;
const TTL_FINRA_RECENT_SECS: i64 = 12 * 3_600;
const LOOKBACK_CALENDAR_DAYS: i64 = 95;

#[derive(Debug, Clone, PartialEq)]
pub struct FinraShortRow {
    pub trade_date: String,
    pub symbol: String,
    pub short_vol: f64,
    pub short_exempt_vol: f64,
    pub total_vol: f64,
    pub short_ratio: f64,
}

/// Syncs FINRA Reg SHO consolidated NMS daily short-sale volume files (`CNMSshvolYYYYMMDD.txt`)
/// over the past ~95 calendar days for the requested set of tracked symbols.
/// Each daily file is cached globally in `raw_http_cache`, so subsequent tickers reuse local files.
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
    let today = Utc::now().date_naive();
    let mut batch: Vec<(String, String, f64, f64, f64)> = Vec::new();
    let mut consecutive_net_errors = 0usize;

    for offset in 1..=LOOKBACK_CALENDAR_DAYS {
        let day = today - Duration::days(offset);
        if matches!(day.weekday(), Weekday::Sat | Weekday::Sun) {
            continue;
        }
        let ymd_compact = day.format("%Y%m%d").to_string();
        let cache_key = format!("finra:cnms:{ymd_compact}");
        let url = format!("https://cdn.finra.org/equity/regsho/daily/CNMSshvol{ymd_compact}.txt");

        let is_recent = offset <= 3;
        let ttl = if is_recent {
            TTL_FINRA_RECENT_SECS
        } else {
            TTL_FINRA_HISTORICAL_SECS
        };

        // Check negative cache for market holidays
        if !(is_recent && force_refresh_latest) {
            if let Some(hit) = db.cache_get(&cache_key, false).await? {
                if hit.body_text == "__HOLIDAY__" {
                    continue;
                }
                for row in parse_finra_short_vol_txt(&hit.body_text, Some(&wanted)) {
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

        let resp = match clients.default_http.get(&url).send().await {
            Ok(r) => {
                consecutive_net_errors = 0;
                r
            }
            Err(e) => {
                consecutive_net_errors += 1;
                if consecutive_net_errors >= 3 {
                    return Err(crate::error::CvcError::Source {
                        source_name: "finra".into(),
                        message: format!("aborted after 3 consecutive network errors: {e}"),
                    });
                }
                continue;
            }
        };

        let status = resp.status().as_u16();
        if status == 403 || status == 404 {
            // Market holiday or file not yet published
            let neg_ttl = if is_recent { 4 * 3_600 } else { TTL_FINRA_HISTORICAL_SECS };
            let _ = db.cache_put(&cache_key, "__HOLIDAY__", neg_ttl).await;
            continue;
        }
        if !resp.status().is_success() {
            tracing::warn!(date = %ymd_compact, status, "FINRA unexpected HTTP status");
            continue;
        }

        let body = match resp.text().await {
            Ok(b) => b,
            Err(_) => continue,
        };
        let _ = db.cache_put(&cache_key, &body, ttl).await;

        for row in parse_finra_short_vol_txt(&body, Some(&wanted)) {
            batch.push((
                row.symbol,
                row.trade_date,
                row.short_vol,
                row.total_vol,
                row.short_ratio,
            ));
        }
    }

    let n = batch.len();
    db.upsert_finra_short_rows(&batch).await?;
    Ok(n)
}

/// Pure parser for FINRA Reg SHO pipe-delimited daily files (`CNMSshvolYYYYMMDD.txt`).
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
            // Skips trailer row (typically single record count integer)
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
