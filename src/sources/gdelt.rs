use std::collections::BTreeMap;
use std::time::Duration;

use chrono::NaiveDateTime;
use serde::Deserialize;

use crate::db::repo::TextEvidenceRecord;
use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::{clean_snippet, evidence_id, SourceClients};

const GDELT_DOC_BASE: &str = "https://api.gdeltproject.org/api/v2/doc/doc";
const TTL_GDELT_SECS: i64 = 6 * 3_600;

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

#[derive(Debug, Deserialize)]
struct GdeltArtlistResp {
    articles: Option<Vec<GdeltArticle>>,
}

#[derive(Debug, Deserialize)]
struct GdeltArticle {
    url: Option<String>,
    title: Option<String>,
    seendate: Option<String>,
    domain: Option<String>,
    language: Option<String>,
}

/// Syncs GDELT 2.0 90-day coverage volume (`timelinevol`) and tone (`timelinetone`)
/// strictly serialized behind the GDELT rate-limit gate.
/// Headlines are supplied by Google News RSS to minimize GDELT rate-limit exposure.
pub async fn sync_gdelt_for_symbol(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    query: &str,
    force_refresh: bool,
) -> Result<(usize, usize)> {
    let clean_q = query.trim();
    let encoded_q = urlencoding::encode(clean_q);

    let vol_url = format!(
        "{GDELT_DOC_BASE}?query={encoded_q}&mode=timelinevol&timespan=90d&format=json"
    );
    let tone_url = format!(
        "{GDELT_DOC_BASE}?query={encoded_q}&mode=timelinetone&timespan=90d&format=json"
    );

    let key_prefix = blake3::hash(clean_q.as_bytes()).to_hex()[..16].to_string();
    let mut last_err: Option<CvcError> = None;

    let vol_daily = match gdelt_get(
        clients,
        db,
        &format!("gdelt:vol:{key_prefix}"),
        &vol_url,
        force_refresh,
    )
    .await
    {
        Ok(body) => parse_gdelt_timeline_json(&body).unwrap_or_default(),
        Err(e) => {
            last_err = Some(e);
            Vec::new()
        }
    };

    let tone_daily = match gdelt_get(
        clients,
        db,
        &format!("gdelt:tone:{key_prefix}"),
        &tone_url,
        force_refresh,
    )
    .await
    {
        Ok(body) => parse_gdelt_timeline_json(&body).unwrap_or_default(),
        Err(e) => {
            last_err = Some(e);
            Vec::new()
        }
    };

    if !vol_daily.is_empty() || !tone_daily.is_empty() {
        db.upsert_gdelt_daily(symbol, &vol_daily, &tone_daily).await?;
    }

    let days = vol_daily.len().max(tone_daily.len());
    if days == 0 {
        if let Some(err) = last_err {
            return Err(err);
        }
    }

    Ok((days, 0))
}

async fn gdelt_get(
    clients: &SourceClients,
    db: &Db,
    cache_key: &str,
    url: &str,
    force_refresh: bool,
) -> Result<String> {
    if !force_refresh {
        if let Some(hit) = db.cache_get(cache_key, false).await? {
            return Ok(hit.body_text);
        }
    }

    for attempt in 0..2 {
        clients.wait_gdelt_slot().await;
        let resp = clients
            .default_http
            .get(url)
            .timeout(Duration::from_secs(12))
            .send()
            .await
            .map_err(|e| CvcError::Source {
                source_name: "gdelt".into(),
                message: format!("request failed: {e}"),
            })?;

        let status = resp.status();
        let body = resp.text().await.map_err(|e| CvcError::Source {
            source_name: "gdelt".into(),
            message: format!("failed reading body: {e}"),
        })?;
        clients.mark_gdelt_finished().await;

        if status.as_u16() == 429 && attempt == 0 {
            tracing::warn!("GDELT HTTP 429; backing off 7s before retry");
            tokio::time::sleep(Duration::from_secs(7)).await;
            continue;
        }

        if !status.is_success() {
            let preview: String = body.chars().take(160).collect();
            return Err(CvcError::Source {
                source_name: "gdelt".into(),
                message: format!("HTTP {}: {}", status.as_u16(), preview),
            });
        }

        // GDELT sometimes returns plain text error messages with HTTP 200
        let trimmed = body.trim();
        if !trimmed.starts_with('{') {
            if trimmed.to_lowercase().contains("limit requests") && attempt == 0 {
                tokio::time::sleep(Duration::from_secs(7)).await;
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

    Err(CvcError::Source {
        source_name: "gdelt".into(),
        message: "rate limited after retry".into(),
    })
}

/// Pure parser for GDELT 2.0 `timelinevol` / `timelinetone` JSON.
/// Aggregates intraday points (if present) by `YYYY-MM-DD` daily mean.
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
    if let Some(series_list) = parsed.timeline {
        if let Some(first) = series_list.into_iter().next() {
            for pt in first.data {
                if let Some(day) = parse_gdelt_date_to_ymd(&pt.date) {
                    let entry = buckets.entry(day).or_insert((0.0, 0));
                    entry.0 += pt.value;
                    entry.1 += 1;
                }
            }
        }
    }

    Ok(buckets
        .into_iter()
        .map(|(day, (sum, count))| (day, sum / count as f64))
        .collect())
}

/// Pure parser for GDELT 2.0 `artlist` JSON into normalized `TextEvidenceRecord` rows.
pub fn parse_gdelt_artlist_json(body: &str, symbol: &str) -> Vec<TextEvidenceRecord> {
    let parsed: GdeltArtlistResp = match serde_json::from_str(body.trim()) {
        Ok(p) => p,
        Err(_) => return Vec::new(),
    };

    let mut out = Vec::new();
    for art in parsed.articles.unwrap_or_default() {
        let title = match art.title {
            Some(t) if !t.trim().is_empty() => clean_snippet(&t, 220),
            _ => continue,
        };
        if let Some(lang) = &art.language {
            if !lang.eq_ignore_ascii_case("english") && !lang.is_empty() {
                continue;
            }
        }
        let published_at = art
            .seendate
            .as_deref()
            .and_then(parse_gdelt_ts)
            .unwrap_or_else(|| chrono::Utc::now().timestamp());

        let domain = art.domain.unwrap_or_default();
        let text = if domain.is_empty() {
            title
        } else {
            format!("[{domain}] {title}")
        };
        let unique = art.url.clone().unwrap_or_else(|| text.clone());
        out.push(TextEvidenceRecord {
            id: evidence_id("gdelt", &unique),
            symbol: symbol.to_uppercase(),
            source: "gdelt".to_string(),
            published_at,
            title_or_text: clean_snippet(&text, 240),
            url: art.url,
            raw_tone: None,
        });
    }
    out
}

fn parse_gdelt_date_to_ymd(raw: &str) -> Option<String> {
    // Handles `20261115T000000Z` or `20261115000000`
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

fn parse_gdelt_ts(raw: &str) -> Option<i64> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() >= 14 {
        NaiveDateTime::parse_from_str(&digits[0..14], "%Y%m%d%H%M%S")
            .ok()
            .map(|dt| dt.and_utc().timestamp())
    } else {
        None
    }
}
