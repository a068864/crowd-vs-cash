use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde::{Serialize, de::DeserializeOwned};

use crate::db::Db;
use crate::error::Result;

#[derive(Debug, Clone)]
pub struct CachedHttpBody {
    pub body_text: String,
}

pub(crate) fn cache_put_conn(
    conn: &Connection,
    key: &str,
    body_text: &str,
    ttl_secs: i64,
) -> rusqlite::Result<()> {
    let now = Utc::now().timestamp();
    let expires_at = now + ttl_secs;
    let mut stmt = conn.prepare_cached(
        r"
        INSERT INTO raw_http_cache (cache_key, body_text, fetched_at, expires_at)
        VALUES (?1, ?2, ?3, ?4)
        ON CONFLICT(cache_key) DO UPDATE SET
            body_text = excluded.body_text,
            fetched_at = excluded.fetched_at,
            expires_at = excluded.expires_at
        ",
    )?;
    stmt.execute(params![key, body_text, now, expires_at])?;
    Ok(())
}

pub(crate) fn cache_has_key_conn(conn: &Connection, key: &str) -> rusqlite::Result<bool> {
    let now = Utc::now().timestamp();
    let mut stmt = conn.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM raw_http_cache WHERE cache_key = ?1 AND expires_at > ?2)",
    )?;
    stmt.query_row(params![key, now], |r| r.get(0))
}

pub(crate) fn prune_expired_cache_conn(conn: &Connection) -> rusqlite::Result<usize> {
    let cutoff = Utc::now().timestamp() - 86_400;
    let mut stmt = conn.prepare_cached("DELETE FROM raw_http_cache WHERE expires_at <= ?1")?;
    stmt.execute(params![cutoff])
}

pub(crate) fn cache_stats_conn(conn: &Connection) -> rusqlite::Result<(i64, i64)> {
    let now = Utc::now().timestamp();
    let total: i64 = conn
        .prepare_cached("SELECT COUNT(*) FROM raw_http_cache")?
        .query_row([], |r| r.get(0))?;
    let active: i64 = conn
        .prepare_cached("SELECT COUNT(*) FROM raw_http_cache WHERE expires_at > ?1")?
        .query_row(params![now], |r| r.get(0))?;
    Ok((total, active))
}

pub(crate) fn quota_list_conn(conn: &Connection) -> rusqlite::Result<Vec<(String, String, i64)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT source, period_key, call_count FROM api_quota_ledger ORDER BY period_key DESC, source ASC LIMIT 60",
    )?;
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

impl Db {
    pub async fn cache_get(
        &self,
        key: &str,
        ignore_expiry: bool,
    ) -> Result<Option<CachedHttpBody>> {
        let key = key.to_string();
        let now = Utc::now().timestamp();
        self.with_conn(move |conn| {
            let row = if ignore_expiry {
                conn.prepare_cached("SELECT body_text FROM raw_http_cache WHERE cache_key = ?1")?
                    .query_row(params![key], |r| {
                        Ok(CachedHttpBody {
                            body_text: r.get(0)?,
                        })
                    })
                    .optional()?
            } else {
                conn.prepare_cached(
                    "SELECT body_text FROM raw_http_cache WHERE cache_key = ?1 AND expires_at > ?2",
                )?
                .query_row(params![key, now], |r| {
                    Ok(CachedHttpBody {
                        body_text: r.get(0)?,
                    })
                })
                .optional()?
            };
            Ok(row)
        })
        .await
    }

    pub async fn cache_put(&self, key: &str, body_text: &str, ttl_secs: i64) -> Result<()> {
        let key = key.to_string();
        let body_text = body_text.to_string();
        self.cache_put_owned(key, body_text, ttl_secs).await
    }

    pub(crate) async fn cache_put_owned(
        &self,
        key: String,
        body_text: String,
        ttl_secs: i64,
    ) -> Result<()> {
        self.with_conn(move |conn| cache_put_conn(conn, &key, &body_text, ttl_secs))
            .await
    }

    pub(crate) async fn cache_get_json<T: DeserializeOwned>(
        &self,
        key: &str,
        ignore_expiry: bool,
    ) -> Result<Option<T>> {
        let Some(hit) = self.cache_get(key, ignore_expiry).await? else {
            return Ok(None);
        };
        match serde_json::from_str::<T>(&hit.body_text) {
            Ok(parsed) => Ok(Some(parsed)),
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    cache_key = key,
                    "failed to deserialize cached JSON entry"
                );
                Ok(None)
            }
        }
    }

    pub(crate) async fn cache_put_json<T: Serialize + ?Sized>(
        &self,
        key: &str,
        value: &T,
        ttl_secs: i64,
    ) -> Result<()> {
        if let Ok(serialized) = serde_json::to_string(value) {
            self.cache_put_owned(key.to_string(), serialized, ttl_secs)
                .await?;
        }
        Ok(())
    }

    pub(crate) async fn cache_has_any_active(&self, keys: Vec<String>) -> Result<bool> {
        if keys.is_empty() {
            return Ok(false);
        }
        let now = Utc::now().timestamp();
        self.with_conn(move |conn| {
            let placeholders = vec!["?"; keys.len()].join(", ");
            let sql = format!(
                "SELECT EXISTS(SELECT 1 FROM raw_http_cache WHERE expires_at > ? AND cache_key IN ({placeholders}))"
            );
            let mut stmt = conn.prepare(&sql)?;
            let params_iter = std::iter::once(rusqlite::types::Value::Integer(now))
                .chain(keys.into_iter().map(rusqlite::types::Value::Text));
            stmt.query_row(params_from_iter(params_iter), |r| r.get(0))
        })
        .await
    }

    /// Evicts cache entries whose TTL expired at least 24 hours ago.
    pub async fn prune_expired_cache(&self) -> Result<usize> {
        self.with_conn(|c| prune_expired_cache_conn(c)).await
    }

    pub(crate) async fn quota_increment_by(
        &self,
        source: &str,
        period_key: &str,
        delta: i64,
    ) -> Result<i64> {
        let delta = delta.max(0);
        let source = source.to_string();
        let period_key = period_key.to_string();
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare_cached(
                r"
                INSERT INTO api_quota_ledger (source, period_key, call_count)
                VALUES (?1, ?2, ?3)
                ON CONFLICT(source, period_key) DO UPDATE SET
                    call_count = api_quota_ledger.call_count + ?3
                RETURNING call_count
                ",
            )?;
            stmt.query_row(params![source, period_key, delta], |r| r.get(0))
        })
        .await
    }

    #[cfg(test)]
    pub(crate) async fn quota_list(&self) -> Result<Vec<(String, String, i64)>> {
        self.with_conn(|c| quota_list_conn(c)).await
    }
}
