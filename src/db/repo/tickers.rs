use chrono::Utc;
use rusqlite::{OptionalExtension, params};

use crate::db::Db;
use crate::error::Result;

use super::{DailyMetricRow, RetailChatterRecord, TickerRecord, WikiSpikeAuditRecord};

impl Db {
    /// Stores the SIC-derived issuer classification for a symbol (NULL clears it).
    pub async fn set_issuer_class(&self, symbol: &str, issuer_class: Option<&str>) -> Result<()> {
        let symbol = symbol.to_uppercase();
        let issuer_class = issuer_class.map(str::to_string);
        self.with_conn(move |conn| {
            conn.execute(
                "UPDATE tickers SET issuer_class = ?1 WHERE symbol = ?2",
                params![issuer_class, symbol],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn get_issuer_class(&self, symbol: &str) -> Result<Option<String>> {
        let symbol = symbol.to_uppercase();
        self.with_conn(move |conn| {
            conn.query_row(
                "SELECT issuer_class FROM tickers WHERE symbol = ?1",
                params![symbol],
                |row| row.get(0),
            )
            .optional()
            .map(|opt: Option<Option<String>>| opt.flatten())
        })
        .await
    }

    pub async fn upsert_ticker(&self, t: &TickerRecord) -> Result<()> {
        let t = t.clone();
        self.with_conn(move |conn| {
            conn.execute(
                r#"
                INSERT INTO tickers (symbol, name, cik, wiki_slug, added_at)
                VALUES (?1, ?2, ?3, ?4, ?5)
                ON CONFLICT(symbol) DO UPDATE SET
                    name = excluded.name,
                    cik = COALESCE(excluded.cik, tickers.cik),
                    wiki_slug = COALESCE(excluded.wiki_slug, tickers.wiki_slug)
                "#,
                params![t.symbol, t.name, t.cik, t.wiki_slug, t.added_at],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn get_ticker(&self, symbol: &str) -> Result<Option<TickerRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            conn.query_row(
                "SELECT symbol, name, cik, wiki_slug, added_at FROM tickers WHERE symbol = ?1",
                params![symbol],
                row_to_ticker,
            )
            .optional()
        })
        .await
    }

    pub async fn list_tickers(&self) -> Result<Vec<TickerRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT symbol, name, cik, wiki_slug, added_at FROM tickers ORDER BY symbol ASC",
            )?;
            let rows = stmt
                .query_map([], row_to_ticker)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }

    pub async fn delete_ticker(&self, symbol: &str) -> Result<bool> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            let n = tx.execute("DELETE FROM tickers WHERE symbol = ?1", params![symbol])?;
            if n == 0 {
                return Ok(false);
            }
            tx.execute(
                "DELETE FROM retail_chatter_daily WHERE symbol = ?1",
                params![symbol],
            )?;
            tx.execute(
                "DELETE FROM eps_estimate_snapshots WHERE symbol = ?1",
                params![symbol],
            )?;
            tx.execute(
                "DELETE FROM ticker_snapshots WHERE symbol = ?1",
                params![symbol],
            )?;
            tx.commit()?;
            Ok(true)
        })
        .await
    }

    pub async fn upsert_wiki_views(&self, symbol: &str, points: &[(String, i64)]) -> Result<()> {
        if points.is_empty() {
            return Ok(());
        }
        let symbol = symbol.to_string();
        let points = points.to_vec();
        let now = Utc::now().timestamp();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare(
                    r#"
                    INSERT INTO daily_metrics (symbol, trade_date, wiki_views, updated_at)
                    VALUES (?1, ?2, ?3, ?4)
                    ON CONFLICT(symbol, trade_date) DO UPDATE SET
                        wiki_views = excluded.wiki_views,
                        updated_at = excluded.updated_at
                    "#,
                )?;
                for (date, views) in &points {
                    stmt.execute(params![symbol, date, views, now])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn upsert_finra_short_rows(
        &self,
        rows: &[(String, String, f64, f64, f64)],
    ) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let rows = rows.to_vec();
        let now = Utc::now().timestamp();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare(
                    r#"
                    INSERT INTO daily_metrics (symbol, trade_date, finra_short_vol, finra_total_vol, finra_short_ratio, updated_at)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                    ON CONFLICT(symbol, trade_date) DO UPDATE SET
                        finra_short_vol = excluded.finra_short_vol,
                        finra_total_vol = excluded.finra_total_vol,
                        finra_short_ratio = excluded.finra_short_ratio,
                        updated_at = excluded.updated_at
                    "#,
                )?;
                for (symbol, date, short_vol, total_vol, ratio) in &rows {
                    stmt.execute(params![symbol, date, short_vol, total_vol, ratio, now])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_daily_metrics(
        &self,
        symbol: &str,
        since_date: &str,
    ) -> Result<Vec<DailyMetricRow>> {
        let symbol = symbol.to_string();
        let since_date = since_date.to_string();
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT symbol, trade_date, wiki_views,
                       finra_short_vol, finra_total_vol, finra_short_ratio, updated_at
                FROM daily_metrics
                WHERE symbol = ?1 AND trade_date >= ?2
                ORDER BY trade_date ASC
                "#,
            )?;
            let rows = stmt
                .query_map(params![symbol, since_date], |r| {
                    Ok(DailyMetricRow {
                        symbol: r.get(0)?,
                        trade_date: r.get(1)?,
                        wiki_views: r.get(2)?,
                        finra_short_vol: r.get(3)?,
                        finra_total_vol: r.get(4)?,
                        finra_short_ratio: r.get(5)?,
                        updated_at: r.get(6)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }

    pub async fn upsert_retail_chatter_daily(&self, rows: &[RetailChatterRecord]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let rows = rows.to_vec();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare(
                    r#"
                    INSERT INTO retail_chatter_daily
                        (symbol, trade_date, source, rank, rank_24h_ago, mentions_24h, mentions_24h_ago, upvotes_24h, updated_at)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                    ON CONFLICT(symbol, trade_date, source) DO UPDATE SET
                        rank = excluded.rank,
                        rank_24h_ago = excluded.rank_24h_ago,
                        mentions_24h = excluded.mentions_24h,
                        mentions_24h_ago = excluded.mentions_24h_ago,
                        upvotes_24h = excluded.upvotes_24h,
                        updated_at = excluded.updated_at
                    "#,
                )?;
                for row in &rows {
                    stmt.execute(params![
                        row.symbol,
                        row.trade_date,
                        row.source,
                        row.rank,
                        row.rank_24h_ago,
                        row.mentions_24h,
                        row.mentions_24h_ago,
                        row.upvotes_24h,
                        row.updated_at,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_retail_chatter_daily(
        &self,
        symbol: &str,
        since_date: &str,
    ) -> Result<Vec<RetailChatterRecord>> {
        let symbol = symbol.to_string();
        let since_date = since_date.to_string();
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT symbol, trade_date, source, rank, rank_24h_ago, mentions_24h, mentions_24h_ago, upvotes_24h, updated_at
                FROM retail_chatter_daily
                WHERE symbol = ?1 AND trade_date >= ?2
                ORDER BY trade_date ASC
                "#,
            )?;
            let rows = stmt
                .query_map(params![symbol, since_date], |r| {
                    Ok(RetailChatterRecord {
                        symbol: r.get(0)?,
                        trade_date: r.get(1)?,
                        source: r.get(2)?,
                        rank: r.get(3)?,
                        rank_24h_ago: r.get(4)?,
                        mentions_24h: r.get(5)?,
                        mentions_24h_ago: r.get(6)?,
                        upvotes_24h: r.get(7)?,
                        updated_at: r.get(8)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }

    pub async fn get_retail_chatter_sync_dates(
        &self,
        source: &str,
        since_date: &str,
    ) -> Result<Vec<String>> {
        let source = source.to_string();
        let since_date = since_date.to_string();
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT DISTINCT trade_date
                FROM retail_chatter_daily
                WHERE source = ?1 AND trade_date >= ?2
                ORDER BY trade_date ASC
                "#,
            )?;
            let dates = stmt
                .query_map(params![source, since_date], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(dates)
        })
        .await
    }

    pub async fn upsert_wiki_spike_audit(&self, rec: &WikiSpikeAuditRecord) -> Result<()> {
        let rec = rec.clone();
        self.with_conn(move |conn| {
            conn.execute(
                r#"
                INSERT INTO wiki_spike_audits
                    (symbol, slug, is_obituary_or_bio, is_non_company_page, has_cultural_edits,
                     has_financial_edits, edits_7d, detail, updated_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                ON CONFLICT(symbol) DO UPDATE SET
                    slug = excluded.slug,
                    is_obituary_or_bio = excluded.is_obituary_or_bio,
                    is_non_company_page = excluded.is_non_company_page,
                    has_cultural_edits = excluded.has_cultural_edits,
                    has_financial_edits = excluded.has_financial_edits,
                    edits_7d = excluded.edits_7d,
                    detail = excluded.detail,
                    updated_at = excluded.updated_at
                "#,
                params![
                    rec.symbol,
                    rec.slug,
                    if rec.is_obituary_or_bio { 1_i64 } else { 0_i64 },
                    if rec.is_non_company_page {
                        1_i64
                    } else {
                        0_i64
                    },
                    if rec.has_cultural_edits { 1_i64 } else { 0_i64 },
                    if rec.has_financial_edits {
                        1_i64
                    } else {
                        0_i64
                    },
                    rec.edits_7d,
                    rec.detail,
                    rec.updated_at,
                ],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn clear_wiki_history(&self, symbol: &str) -> Result<()> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            conn.execute(
                "UPDATE daily_metrics SET wiki_views = NULL WHERE symbol = ?1",
                params![symbol],
            )?;
            conn.execute(
                "DELETE FROM wiki_spike_audits WHERE symbol = ?1",
                params![symbol],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn get_wiki_spike_audit(&self, symbol: &str) -> Result<Option<WikiSpikeAuditRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            conn.query_row(
                r#"
                SELECT symbol, slug, is_obituary_or_bio, is_non_company_page, has_cultural_edits,
                       has_financial_edits, edits_7d, detail, updated_at
                FROM wiki_spike_audits
                WHERE symbol = ?1
                "#,
                params![symbol],
                |r| {
                    Ok(WikiSpikeAuditRecord {
                        symbol: r.get(0)?,
                        slug: r.get(1)?,
                        is_obituary_or_bio: r.get::<_, i64>(2)? != 0,
                        is_non_company_page: r.get::<_, i64>(3)? != 0,
                        has_cultural_edits: r.get::<_, i64>(4)? != 0,
                        has_financial_edits: r.get::<_, i64>(5)? != 0,
                        edits_7d: r.get(6)?,
                        detail: r.get(7)?,
                        updated_at: r.get(8)?,
                    })
                },
            )
            .optional()
        })
        .await
    }
}

fn row_to_ticker(r: &rusqlite::Row<'_>) -> rusqlite::Result<TickerRecord> {
    Ok(TickerRecord {
        symbol: r.get(0)?,
        name: r.get(1)?,
        cik: r.get(2)?,
        wiki_slug: r.get(3)?,
        added_at: r.get(4)?,
    })
}
