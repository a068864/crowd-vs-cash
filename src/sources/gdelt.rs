use std::collections::BTreeMap;
use std::time::Duration;

use serde::Deserialize;

use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::SourceClients;

const GDELT_DOC_BASE: &str = "https://api.gdeltproject.org/api/v2/doc/doc";
const TTL_GDELT_SECS: i64 = 6 * 3_600;
const GDELT_TIMEOUT_SECS: u64 = 25;

const AMBIGUOUS_TICKERS: &[&str] = &[
    "ALL", "APP", "ARE", "ARM", "BIG", "BOX", "CAN", "CAR", "CAT", "COST", "DAY", "DELL", "EAT",
    "FAST", "FIVE", "FOR", "FUN", "GAP", "GOOD", "HAS", "HOOD", "KEYS", "LINE", "LIVE", "LOW",
    "LOVE", "MAIN", "META", "NOW", "OLD", "ONE", "OPEN", "OUT", "PAY", "PLAY", "REAL", "RUN",
    "SAFE", "SEE", "SHOP", "SNOW", "SPOT", "STAY", "TACO", "TECH", "TELL", "TRUE", "UNIT", "VIEW",
    "VISA", "WAY", "WELL", "WORK", "YOU",
];

#[derive(Debug, Deserialize)]
struct GdeltTimelineResp {
    timeline: Option<Vec<GdeltTimelineSeries>>,
}

#[derive(Debug, Deserialize)]
struct GdeltTimelineSeries {
    data: Vec<GdeltTimelinePoint>,
}

#[derive(Debug, Deserialize)]
struct GdeltTimelinePoint {
    date: String,
    value: f64,
}

/// Builds an English-filtered, ambiguity-guarded GDELT DOC query.
pub fn build_safe_gdelt_query(symbol: &str, name: &str) -> String {
    let sym = symbol.trim().to_uppercase();
    let clean_name = name.trim();
    let short_or_ambig = sym.len() < 5 || AMBIGUOUS_TICKERS.contains(&sym.as_str());

    if clean_name.is_empty() || clean_name.eq_ignore_ascii_case(&sym) {
        if short_or_ambig {
            format!("\"{sym}\" (stock OR shares OR earnings) sourcelang:english")
        } else {
            format!("\"{sym}\" sourcelang:english")
        }
    } else if short_or_ambig {
        format!("\"{clean_name}\" (stock OR shares OR earnings OR revenue) sourcelang:english")
    } else {
        format!("(\"{clean_name}\" OR \"{sym}\") sourcelang:english")
    }
}

/// Syncs GDELT 2.0 90-day coverage volume (`timelinevol`) and tone (`timelinetone`),
/// short-circuiting `timelinetone` immediately when `timelinevol` is rate-limited (HTTP 429).
pub async fn sync_gdelt_for_symbol(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    query: &str,
    force_refresh: bool,
) -> Result<(usize, usize)> {
    let mut clean_q = query.trim().to_string();
    if !clean_q.to_lowercase().contains("sourcelang:") {
        clean_q.push_str(" sourcelang:english");
    }
    let encoded_q = urlencoding::encode(&clean_q);

    let vol_url = format!(
        "{GDELT_DOC_BASE}?query={encoded_q}&mode=timelinevol&timespan=90d&format=json"
    );
    let tone_url = format!(
        "{GDELT_DOC_BASE}?query={encoded_q}&mode=timelinetone&timespan=90d&format=json"
    );

    let key_prefix = blake3::hash(clean_q.as_bytes()).to_hex()[..16].to_string();
    let mut last_err: Option<CvcError> = None;
    let mut rate_limited = false;

    let vol_daily = match gdelt_get(
        clients,
        db,
        &format!("gdelt:vol:{key_prefix}"),
        &vol_url,
        force_refresh,
    )
    .await
    {
        Ok(body) => parse_gdelt_timeline_json(&body)?,
        Err(e) => {
            let msg = e.to_string().to_lowercase();
            if msg.contains("429") || msg.contains("limit") {
                rate_limited = true;
            }
            last_err = Some(e);
            Vec::new()
        }
    };

    let tone_daily = if rate_limited {
        Vec::new()
    } else {
        match gdelt_get(
            clients,
            db,
            &format!("gdelt:tone:{key_prefix}"),
            &tone_url,
            force_refresh,
        )
        .await
        {
            Ok(body) => parse_gdelt_timeline_json(&body)?,
            Err(e) => {
                last_err = Some(e);
                Vec::new()
            }
        }
    };

    if !vol_daily.is_empty() || !tone_daily.is_empty() {
        db.upsert_gdelt_daily(symbol, &vol_daily, &tone_daily).await?;
    }

    let days = vol_daily.len().max(tone_daily.len());
    if days == 0
        && let Some(err) = last_err
    {
        return Err(err);
    }

    Ok((days, 0))
}

pub async fn gdelt_get(
    clients: &SourceClients,
    db: &Db,
    cache_key: &str,
    url: &str,
    force_refresh: bool,
) -> Result<String> {
    if !force_refresh
        && let Some(hit) = db.cache_get(cache_key, false).await?
    {
        return Ok(hit.body_text);
    }

    for attempt in 0..=1 {
        clients.wait_gdelt_slot(db).await;
        let resp_res = clients
            .default_http
            .get(url)
            .timeout(Duration::from_secs(GDELT_TIMEOUT_SECS))
            .send()
            .await;

        let resp = match resp_res {
            Ok(r) => r,
            Err(e) => {
                clients.mark_gdelt_finished(db).await;
                if attempt == 0 {
                    continue;
                }
                return Err(CvcError::Source {
                    source_name: "gdelt".into(),
                    message: format!("request failed: {e}"),
                });
            }
        };

        let status = resp.status();
        let body = resp.text().await.map_err(|e| CvcError::Source {
            source_name: "gdelt".into(),
            message: format!("failed reading body: {e}"),
        })?;
        clients.mark_gdelt_finished(db).await;

        if (status.as_u16() == 429 || status.is_server_error()) && attempt == 0 {
            tracing::warn!(
                status = status.as_u16(),
                "GDELT rate-limited/transient error; waiting >5s before single follow-up"
            );
            continue;
        }

        if !status.is_success() {
            let preview: String = body.chars().take(160).collect();
            return Err(CvcError::Source {
                source_name: "gdelt".into(),
                message: format!("HTTP {}: {}", status.as_u16(), preview),
            });
        }

        let trimmed = body.trim();
        if !trimmed.starts_with('{') {
            if trimmed.to_lowercase().contains("limit requests") && attempt == 0 {
                tracing::warn!(
                    "GDELT rate-limit body returned; waiting >5s before single follow-up"
                );
                continue;
            }
            let preview: String = trimmed.chars().take(160).collect();
            return Err(CvcError::Source {
                source_name: "gdelt".into(),
                message: format!("non-JSON response: {preview}"),
            });
        }

        db.cache_put(cache_key, trimmed, TTL_GDELT_SECS).await?;
        return Ok(trimmed.to_string());
    }

    unreachable!("gdelt_get loop always returns on attempt == 1")
}

/// Pure parser for GDELT 2.0 `timelinevol` / `timelinetone` JSON.
pub fn parse_gdelt_timeline_json(body: &str) -> Result<Vec<(String, f64)>> {
    let trimmed = body.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        return Ok(Vec::new());
    }
    let parsed: GdeltTimelineResp = serde_json::from_str(trimmed).map_err(|e| CvcError::Source {
        source_name: "gdelt".into(),
        message: format!("failed parsing timeline JSON: {e}"),
    })?;

    let mut buckets: BTreeMap<String, (f64, usize)> = BTreeMap::new();
    if let Some(series_list) = parsed.timeline
        && let Some(first) = series_list.into_iter().next()
    {
        for pt in first.data {
            if let Some(day) = parse_gdelt_date_to_ymd(&pt.date) {
                let entry = buckets.entry(day).or_insert((0.0, 0));
                entry.0 += pt.value;
                entry.1 += 1;
            }
        }
    }

    Ok(buckets
        .into_iter()
        .map(|(day, (sum, count))| (day, sum / count as f64))
        .collect())
}

fn parse_gdelt_date_to_ymd(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() >= 8 {
        Some(format!(
            "{}-{}-{}",
            &digits[0..4],
            &digits[4..6],
            &digits[6..8]
        ))
    } else {
        None
    }
}
