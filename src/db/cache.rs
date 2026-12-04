use chrono::Utc;
use rusqlite::{params, OptionalExtension};

use crate::db::Db;
use crate::error::Result;

#[derive(Debug, Clone)]
pub struct CachedHttpBody {
    pub body_text: String,
    pub fetched_at: i64,
    pub expires_at: i64,
}

impl Db {
    pub async fn cache_get(&self, key: &str, ignore_expiry: bool) -> Result<Option<CachedHttpBody>> {
        let key = key.to_string();
        let now = Utc::now().timestamp();
        self.with_conn(move |conn| {
            let row = if ignore_expiry {
                conn.query_row(
                    "SELECT body_text, fetched_at, expires_at FROM raw_http_cache WHERE cache_key = ?1",
                    params![key],
                    |r| {
                        Ok(CachedHttpBody {
                            body_text: r.get(0)?,
                            fetched_at: r.get(1)?,
                            expires_at: r.get(2)?,
                        })
                    },
                )
                .optional()?
            } else {
                conn.query_row(
                    "SELECT body_text, fetched_at, expires_at FROM raw_http_cache WHERE cache_key = ?1 AND expires_at > ?2",
                    params![key, now],
                    |r| {
                        Ok(CachedHttpBody {
                            body_text: r.get(0)?,
                            fetched_at: r.get(1)?,
                            expires_at: r.get(2)?,
                        })
                    },
                )
                .optional()?
            };
            Ok(row)
        })
        .await
    }

    pub async fn cache_put(&self, key: &str, body_text: &str, ttl_secs: i64) -> Result<()> {
        let key = key.to_string();
        let body_text = body_text.to_string();
        let now = Utc::now().timestamp();
        let expires_at = now + ttl_secs;
        self.with_conn(move |conn| {
            conn.execute(
                r#"
                INSERT INTO raw_http_cache (cache_key, etag, body_text, fetched_at, expires_at)
                VALUES (?1, NULL, ?2, ?3, ?4)
                ON CONFLICT(cache_key) DO UPDATE SET
                    body_text = excluded.body_text,
                    fetched_at = excluded.fetched_at,
                    expires_at = excluded.expires_at
                "#,
                params![key, body_text, now, expires_at],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn cache_stats(&self) -> Result<(i64, i64)> {
        let now = Utc::now().timestamp();
        self.with_conn(move |conn| {
            let total: i64 =
                conn.query_row("SELECT COUNT(*) FROM raw_http_cache", [], |r| r.get(0))?;
            let active: i64 = conn.query_row(
                "SELECT COUNT(*) FROM raw_http_cache WHERE expires_at > ?1",
                params![now],
                |r| r.get(0),
            )?;
            Ok((total, active))
        })
        .await
    }

    pub async fn quota_increment(&self, source: &str, period_key: &str) -> Result<i64> {
        let source = source.to_string();
        let period_key = period_key.to_string();
        self.with_conn(move |conn| {
            conn.execute(
                r#"
                INSERT INTO api_quota_ledger (source, period_key, call_count)
                VALUES (?1, ?2, 1)
                ON CONFLICT(source, period_key) DO UPDATE SET
                    call_count = api_quota_ledger.call_count + 1
                "#,
                params![source, period_key],
            )?;
            let count: i64 = conn.query_row(
                "SELECT call_count FROM api_quota_ledger WHERE source = ?1 AND period_key = ?2",
                params![source, period_key],
                |r| r.get(0),
            )?;
            Ok(count)
        })
        .await
    }

    pub async fn quota_list(&self) -> Result<Vec<(String, String, i64)>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT source, period_key, call_count FROM api_quota_ledger ORDER BY period_key DESC, source ASC",
            )?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }
}
