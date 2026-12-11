use std::collections::BTreeMap;
use std::sync::OnceLock;

use futures::future::join_all;
use serde::{Deserialize, Serialize};

use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::{SourceClients, candidate_matches_query, parse_source_json};

use super::kalshi_get_raw;

const TTL_SERIES_CATALOG_SECS: i64 = 6 * 3600;
const SERIES_CATALOG_CACHE_KEY: &str = "kalshi:series_catalog:v1";
const SERIES_CATALOG_CATEGORIES: &[&str] = &[
    "Companies",
    "Financials",
    "Economics",
    "Science and Technology",
];
pub(super) const MAX_SERIES_TO_FETCH: usize = 8;

static SERIES_CATALOG_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

#[derive(Debug, Deserialize)]
struct KalshiSeriesListResp {
    series: Option<Vec<KalshiSeriesRaw>>,
}

#[derive(Debug, Deserialize)]
struct KalshiSeriesRaw {
    ticker: String,
    title: Option<String>,
    tags: Option<Vec<String>>,
    volume: Option<f64>,
    volume_fp: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KalshiSeriesEntry {
    pub ticker: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<f64>,
}

pub(super) async fn load_series_catalog(
    clients: &SourceClients,
    db: &Db,
) -> Result<Vec<KalshiSeriesEntry>> {
    if let Some(hit) = db.cache_get(SERIES_CATALOG_CACHE_KEY, false).await? {
        match serde_json::from_str::<Vec<KalshiSeriesEntry>>(&hit.body_text) {
            Ok(entries) => return Ok(entries),
            Err(err) => tracing::warn!(
                error = %err,
                cache_key = SERIES_CATALOG_CACHE_KEY,
                "failed to deserialize cached Kalshi series catalog"
            ),
        }
    }

    let _guard = SERIES_CATALOG_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;

    // Double-check cache after acquiring lock so concurrent queries share one refresh.
    if let Some(hit) = db.cache_get(SERIES_CATALOG_CACHE_KEY, false).await? {
        match serde_json::from_str::<Vec<KalshiSeriesEntry>>(&hit.body_text) {
            Ok(entries) => return Ok(entries),
            Err(err) => tracing::warn!(
                error = %err,
                cache_key = SERIES_CATALOG_CACHE_KEY,
                "failed to deserialize cached Kalshi series catalog"
            ),
        }
    }

    let fetched = join_all(SERIES_CATALOG_CATEGORIES.iter().map(|cat| async move {
        let path = format!(
            "/series?category={}&include_volume=true",
            urlencoding::encode(cat)
        );
        let body = kalshi_get_raw(clients, &path).await?;
        parse_kalshi_series_json(&body)
    }))
    .await;

    let mut dedup: BTreeMap<String, KalshiSeriesEntry> = BTreeMap::new();
    let mut any_ok = false;
    let mut last_err: Option<CvcError> = None;

    for res in fetched {
        match res {
            Ok(entries) => {
                any_ok = true;
                for entry in entries {
                    let key = entry.ticker.to_uppercase();
                    match dedup.get_mut(&key) {
                        Some(existing) => {
                            if entry.volume.unwrap_or(-1.0) > existing.volume.unwrap_or(-1.0) {
                                existing.volume = entry.volume;
                            }
                            if existing.title.is_empty() && !entry.title.is_empty() {
                                existing.title = entry.title;
                            }
                            for tag in entry.tags {
                                if !existing.tags.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
                                    existing.tags.push(tag);
                                }
                            }
                        }
                        None => {
                            dedup.insert(key, entry);
                        }
                    }
                }
            }
            Err(e) => {
                tracing::debug!(error = %e, "Kalshi series category fetch failed");
                last_err = Some(e);
            }
        }
    }

    if !any_ok {
        if let Some(stale) = db.cache_get(SERIES_CATALOG_CACHE_KEY, true).await? {
            match serde_json::from_str::<Vec<KalshiSeriesEntry>>(&stale.body_text) {
                Ok(entries) => return Ok(entries),
                Err(err) => tracing::warn!(
                    error = %err,
                    cache_key = SERIES_CATALOG_CACHE_KEY,
                    "failed to deserialize stale cached Kalshi series catalog"
                ),
            }
        }
        return Err(last_err.unwrap_or_else(|| {
            CvcError::source("kalshi", "failed loading Kalshi series catalog")
        }));
    }

    let entries: Vec<KalshiSeriesEntry> = dedup.into_values().collect();
    if let Ok(serialized) = serde_json::to_string(&entries)
        && let Err(e) = db
            .cache_put_owned(
                SERIES_CATALOG_CACHE_KEY.to_string(),
                serialized,
                TTL_SERIES_CATALOG_SECS,
            )
            .await
    {
        tracing::warn!(error = %e, "failed caching Kalshi series catalog");
    }
    Ok(entries)
}

pub fn parse_kalshi_series_json(body: &str) -> Result<Vec<KalshiSeriesEntry>> {
    let parsed: KalshiSeriesListResp = parse_source_json("kalshi", "series JSON", body)?;
    let mut out = Vec::new();
    for s in parsed.series.unwrap_or_default() {
        let ticker = s.ticker.trim().to_string();
        if ticker.is_empty() {
            continue;
        }
        let volume = s
            .volume
            .or_else(|| s.volume_fp.as_deref().and_then(|v| v.parse::<f64>().ok()))
            .filter(|v| v.is_finite());
        let tags: Vec<String> = s
            .tags
            .unwrap_or_default()
            .into_iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        out.push(KalshiSeriesEntry {
            ticker,
            title: s.title.unwrap_or_default().trim().to_string(),
            tags,
            volume,
        });
    }
    Ok(out)
}

pub fn match_series_entries(
    catalog: &[KalshiSeriesEntry],
    query: &str,
    max_series: usize,
) -> Vec<KalshiSeriesEntry> {
    let q_trim = query.trim();
    if q_trim.is_empty() || max_series == 0 {
        return Vec::new();
    }
    let single_word = !q_trim.contains(char::is_whitespace);
    let q_up = q_trim.to_uppercase();
    let is_alnum_token = single_word
        && (2..=6).contains(&q_up.len())
        && q_up.chars().all(|c| c.is_ascii_alphanumeric());

    let ticker_targets = is_alnum_token.then(|| {
        (
            [
                q_up.clone(),
                format!("KX{q_up}"),
                format!("KX{q_up}REV"),
                format!("KX{q_up}EPS"),
                format!("KX{q_up}A"),
                format!("KX{q_up}PERP"),
                format!("KX{q_up}KPI"),
                format!("KXCEO{q_up}"),
                format!("KXEARNINGSMENTION{q_up}"),
            ],
            format!("-{q_up}"),
        )
    });

    let mut matched: Vec<KalshiSeriesEntry> = catalog
        .iter()
        .filter(|entry| {
            let hay = if entry.tags.is_empty() {
                entry.title.clone()
            } else {
                format!("{} {}", entry.title, entry.tags.join(" "))
            };
            if candidate_matches_query(&hay, q_trim, false) {
                return true;
            }
            if let Some((exact_targets, suffix)) = &ticker_targets {
                let t_up = entry.ticker.to_uppercase();
                return exact_targets.iter().any(|t| t == &t_up) || t_up.ends_with(suffix);
            }
            false
        })
        .cloned()
        .collect();

    matched.sort_by(|a, b| {
        b.volume
            .unwrap_or(-1.0)
            .partial_cmp(&a.volume.unwrap_or(-1.0))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                let a_kx = a.ticker.to_uppercase().starts_with("KX");
                let b_kx = b.ticker.to_uppercase().starts_with("KX");
                b_kx.cmp(&a_kx)
            })
            .then_with(|| a.ticker.cmp(&b.ticker))
    });
    matched.truncate(max_series);
    matched
}

#[cfg(test)]
mod tests {
    use super::{KalshiSeriesEntry, SERIES_CATALOG_CACHE_KEY, load_series_catalog};
    use crate::config::AppConfig;
    use crate::db::Db;
    use crate::sources::SourceClients;

    #[tokio::test]
    async fn fresh_series_catalog_is_reused_without_a_refresh_flag() {
        let db = Db::open_in_memory().await.unwrap();
        let clients = SourceClients::new(&AppConfig::default()).unwrap();
        let cached = serde_json::to_string(&[KalshiSeriesEntry {
            ticker: "KXFED".to_string(),
            title: "Fed rates".to_string(),
            tags: Vec::new(),
            volume: Some(100.0),
        }])
        .unwrap();
        db.cache_put(SERIES_CATALOG_CACHE_KEY, &cached, 3_600)
            .await
            .unwrap();

        let entries = load_series_catalog(&clients, &db).await.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].ticker, "KXFED");
    }
}
