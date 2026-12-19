use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::db::Db;
use crate::error::Result;
use crate::sources::finra::FinraShortRow;
use crate::stats::IssuerClass;

use super::{
    DailyMetricRow, RetailChatterRecord, TickerMetadata, TickerRecord, WikiSpikeAuditRecord,
};

pub(crate) fn set_issuer_class_conn(
    conn: &Connection,
    symbol: &str,
    issuer_class: Option<IssuerClass>,
) -> rusqlite::Result<()> {
    conn.prepare_cached("UPDATE tickers SET issuer_class = ?1 WHERE symbol = ?2")?
        .execute(params![issuer_class, symbol])?;
    Ok(())
}

pub(crate) fn get_issuer_class_conn(
    conn: &Connection,
    symbol: &str,
) -> rusqlite::Result<Option<IssuerClass>> {
    conn.prepare_cached("SELECT issuer_class FROM tickers WHERE symbol = ?1")?
        .query_row(params![symbol], |row| row.get(0))
        .optional()
        .map(Option::flatten)
}

pub(crate) fn upsert_cached_ticker_conn(
    conn: &Connection,
    t: &TickerMetadata,
) -> rusqlite::Result<()> {
    conn.prepare_cached(
        r"
        INSERT INTO tickers (symbol, name, cik, wiki_slug, added_at, watched_at)
        VALUES (?1, ?2, ?3, ?4, ?5, NULL)
        ON CONFLICT(symbol) DO UPDATE SET
            name = excluded.name,
            cik = COALESCE(excluded.cik, tickers.cik),
            wiki_slug = COALESCE(excluded.wiki_slug, tickers.wiki_slug)
        ",
    )?
    .execute(params![t.symbol, t.name, t.cik, t.wiki_slug, t.added_at])?;
    Ok(())
}

pub(crate) fn watch_ticker_conn(
    conn: &Connection,
    t: &TickerMetadata,
    watched_at_utc: &str,
) -> rusqlite::Result<TickerRecord> {
    conn.prepare_cached(
        r"
        INSERT INTO tickers (symbol, name, cik, wiki_slug, added_at, watched_at)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6)
        ON CONFLICT(symbol) DO UPDATE SET
            name = excluded.name,
            cik = COALESCE(excluded.cik, tickers.cik),
            wiki_slug = COALESCE(excluded.wiki_slug, tickers.wiki_slug),
            watched_at = COALESCE(tickers.watched_at, excluded.watched_at)
        ",
    )?
    .execute(params![
        t.symbol,
        t.name,
        t.cik,
        t.wiki_slug,
        t.added_at,
        watched_at_utc
    ])?;
    get_ticker_conn(conn, &t.symbol)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

pub(crate) fn unwatch_ticker_conn(conn: &Connection, symbol: &str) -> rusqlite::Result<bool> {
    let updated = conn
        .prepare_cached(
            "UPDATE tickers SET watched_at = NULL WHERE symbol = ?1 AND watched_at IS NOT NULL",
        )?
        .execute(params![symbol])?;
    Ok(updated > 0)
}

pub(crate) fn get_ticker_conn(
    conn: &Connection,
    symbol: &str,
) -> rusqlite::Result<Option<TickerRecord>> {
    conn.prepare_cached(
        "SELECT symbol, name, cik, wiki_slug, added_at, watched_at FROM tickers WHERE symbol = ?1",
    )?
    .query_row(params![symbol], row_to_ticker)
    .optional()
}

pub(crate) fn list_watched_tickers_conn(conn: &Connection) -> rusqlite::Result<Vec<TickerRecord>> {
    let mut stmt = conn.prepare_cached(
        r"
        SELECT symbol, name, cik, wiki_slug, added_at, watched_at
        FROM tickers
        WHERE watched_at IS NOT NULL AND symbol NOT LIKE '\_\_%' ESCAPE '\'
        ORDER BY symbol ASC
        ",
    )?;
    stmt.query_map([], row_to_ticker)?.collect()
}

pub(crate) fn list_cached_tickers_conn(conn: &Connection) -> rusqlite::Result<Vec<TickerRecord>> {
    let mut stmt = conn.prepare_cached(
        "SELECT symbol, name, cik, wiki_slug, added_at, watched_at FROM tickers ORDER BY symbol ASC",
    )?;
    stmt.query_map([], row_to_ticker)?.collect()
}

pub(crate) fn upsert_wiki_views_tx(
    tx: &Transaction<'_>,
    symbol: &str,
    points: &[(String, i64)],
    now: i64,
) -> rusqlite::Result<()> {
    if points.is_empty() {
        return Ok(());
    }
    let mut stmt = tx.prepare_cached(
        r"
        INSERT INTO daily_metrics (symbol, trade_date, wiki_views, updated_at)
        VALUES (?1, ?2, ?3, ?4)
        ON CONFLICT(symbol, trade_date) DO UPDATE SET
            wiki_views = excluded.wiki_views,
            updated_at = excluded.updated_at
        ",
    )?;
    for (date, views) in points {
        stmt.execute(params![symbol, date, views, now])?;
    }
    Ok(())
}

pub(crate) fn get_daily_metrics_conn(
    conn: &Connection,
    symbol: &str,
    since_date: &str,
) -> rusqlite::Result<Vec<DailyMetricRow>> {
    let mut stmt = conn.prepare_cached(
        r"
        SELECT symbol, trade_date, wiki_views,
               finra_short_vol, finra_total_vol, finra_short_ratio, updated_at
        FROM daily_metrics
        WHERE symbol = ?1 AND trade_date >= ?2
        ORDER BY trade_date ASC
        ",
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
}

pub(crate) fn upsert_retail_chatter_daily_tx(
    tx: &Transaction<'_>,
    rows: &[RetailChatterRecord],
) -> rusqlite::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let mut stmt = tx.prepare_cached(
        r"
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
        ",
    )?;
    for row in rows {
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
    Ok(())
}

pub(crate) fn get_retail_chatter_daily_conn(
    conn: &Connection,
    symbol: &str,
    since_date: &str,
) -> rusqlite::Result<Vec<RetailChatterRecord>> {
    let mut stmt = conn.prepare_cached(
        r"
        SELECT symbol, trade_date, source, rank, rank_24h_ago, mentions_24h, mentions_24h_ago, upvotes_24h, updated_at
        FROM retail_chatter_daily
        WHERE symbol = ?1 AND trade_date >= ?2
        ORDER BY trade_date ASC
        ",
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
}

pub(crate) fn get_retail_chatter_sync_dates_conn(
    conn: &Connection,
    source: &str,
    since_date: &str,
) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(
        r"
        SELECT DISTINCT trade_date
        FROM retail_chatter_daily
        WHERE source = ?1 AND trade_date >= ?2
        ORDER BY trade_date ASC
        ",
    )?;
    let dates = stmt
        .query_map(params![source, since_date], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(dates)
}

pub(crate) fn upsert_wiki_spike_audit_conn(
    conn: &Connection,
    rec: &WikiSpikeAuditRecord,
) -> rusqlite::Result<()> {
    conn.prepare_cached(
        r"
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
        ",
    )?
    .execute(params![
        rec.symbol,
        rec.slug,
        i64::from(rec.is_obituary_or_bio),
        i64::from(rec.is_non_company_page),
        i64::from(rec.has_cultural_edits),
        i64::from(rec.has_financial_edits),
        rec.edits_7d,
        rec.detail,
        rec.updated_at,
    ])?;
    Ok(())
}

pub(crate) fn clear_wiki_history_tx(tx: &Transaction<'_>, symbol: &str) -> rusqlite::Result<()> {
    tx.prepare_cached("UPDATE daily_metrics SET wiki_views = NULL WHERE symbol = ?1")?
        .execute(params![symbol])?;
    tx.prepare_cached("DELETE FROM wiki_spike_audits WHERE symbol = ?1")?
        .execute(params![symbol])?;
    Ok(())
}

pub(crate) fn get_wiki_spike_audit_conn(
    conn: &Connection,
    symbol: &str,
) -> rusqlite::Result<Option<WikiSpikeAuditRecord>> {
    conn.prepare_cached(
        r"
        SELECT symbol, slug, is_obituary_or_bio, is_non_company_page, has_cultural_edits,
               has_financial_edits, edits_7d, detail, updated_at
        FROM wiki_spike_audits
        WHERE symbol = ?1
        ",
    )?
    .query_row(params![symbol], |r| {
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
    })
    .optional()
}

impl Db {
    /// Stores the SIC-derived issuer classification for a symbol (NULL clears it).
    pub async fn set_issuer_class(&self, symbol: &str, issuer_class: Option<&str>) -> Result<()> {
        let symbol = symbol.to_uppercase();
        let issuer_class = issuer_class
            .map(|raw| {
                IssuerClass::from_label(raw).ok_or_else(|| {
                    crate::error::CvcError::InvalidArg(format!("unknown issuer_class '{raw}'"))
                })
            })
            .transpose()?;
        self.with_conn(move |conn| set_issuer_class_conn(conn, &symbol, issuer_class))
            .await
    }

    pub async fn upsert_cached_ticker(&self, t: &TickerMetadata) -> Result<()> {
        let t = t.clone();
        self.with_conn(move |conn| upsert_cached_ticker_conn(conn, &t))
            .await
    }

    pub async fn watch_ticker(
        &self,
        t: &TickerMetadata,
        watched_at_utc: &str,
    ) -> Result<TickerRecord> {
        let t = t.clone();
        let watched_at_utc = watched_at_utc.to_string();
        self.with_conn(move |conn| watch_ticker_conn(conn, &t, &watched_at_utc))
            .await
    }

    pub async fn unwatch_ticker(&self, symbol: &str) -> Result<bool> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| unwatch_ticker_conn(conn, &symbol))
            .await
    }

    pub async fn get_ticker(&self, symbol: &str) -> Result<Option<TickerRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| get_ticker_conn(conn, &symbol))
            .await
    }

    pub async fn list_watched_tickers(&self) -> Result<Vec<TickerRecord>> {
        self.with_conn(|c| list_watched_tickers_conn(c)).await
    }

    pub async fn list_cached_tickers(&self) -> Result<Vec<TickerRecord>> {
        self.with_conn(|c| list_cached_tickers_conn(c)).await
    }

    pub async fn delete_ticker(&self, symbol: &str) -> Result<bool> {
        let symbol = symbol.to_string();
        self.with_tx(move |tx| {
            let n = tx
                .prepare_cached("DELETE FROM tickers WHERE symbol = ?1")?
                .execute(params![symbol])?;
            if n == 0 {
                return Ok(false);
            }
            tx.prepare_cached("DELETE FROM retail_chatter_daily WHERE symbol = ?1")?
                .execute(params![symbol])?;
            tx.prepare_cached("DELETE FROM eps_estimate_snapshots WHERE symbol = ?1")?
                .execute(params![symbol])?;
            tx.prepare_cached("DELETE FROM ticker_snapshots WHERE symbol = ?1")?
                .execute(params![symbol])?;
            tx.prepare_cached("DELETE FROM equity_daily_prices WHERE symbol = ?1")?
                .execute(params![symbol])?;
            tx.prepare_cached("DELETE FROM source_sync_health WHERE scope = ?1")?
                .execute(params![symbol])?;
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
        self.with_tx(move |tx| upsert_wiki_views_tx(tx, &symbol, &points, now))
            .await
    }

    pub async fn upsert_finra_short_rows(
        &self,
        rows: &[(String, String, f64, f64, f64)],
    ) -> Result<()> {
        let owned = rows
            .iter()
            .map(|(sym, dt, sv, tv, r)| FinraShortRow {
                symbol: sym.clone(),
                trade_date: dt.clone(),
                short_vol: *sv,
                short_exempt_vol: 0.0,
                total_vol: *tv,
                short_ratio: *r,
            })
            .collect();
        self.upsert_finra_rows_owned(owned).await
    }

    pub(crate) async fn upsert_finra_rows_owned(&self, rows: Vec<FinraShortRow>) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let now = Utc::now().timestamp();
        self.with_tx(move |tx| {
            let mut stmt = tx.prepare_cached(
                r"
                INSERT INTO daily_metrics (symbol, trade_date, finra_short_vol, finra_total_vol, finra_short_ratio, updated_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                ON CONFLICT(symbol, trade_date) DO UPDATE SET
                    finra_short_vol = excluded.finra_short_vol,
                    finra_total_vol = excluded.finra_total_vol,
                    finra_short_ratio = excluded.finra_short_ratio,
                    updated_at = excluded.updated_at
                ",
            )?;
            for row in &rows {
                stmt.execute(params![
                    row.symbol,
                    row.trade_date,
                    row.short_vol,
                    row.total_vol,
                    row.short_ratio,
                    now
                ])?;
            }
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
        self.with_conn(move |conn| get_daily_metrics_conn(conn, &symbol, &since_date))
            .await
    }

    pub async fn upsert_retail_chatter_daily(&self, rows: &[RetailChatterRecord]) -> Result<()> {
        self.upsert_retail_chatter_daily_owned(rows.to_vec()).await
    }

    pub(crate) async fn upsert_retail_chatter_daily_owned(
        &self,
        rows: Vec<RetailChatterRecord>,
    ) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        self.with_tx(move |tx| upsert_retail_chatter_daily_tx(tx, &rows))
            .await
    }

    pub async fn get_retail_chatter_daily(
        &self,
        symbol: &str,
        since_date: &str,
    ) -> Result<Vec<RetailChatterRecord>> {
        let symbol = symbol.to_string();
        let since_date = since_date.to_string();
        self.with_conn(move |conn| get_retail_chatter_daily_conn(conn, &symbol, &since_date))
            .await
    }

    pub async fn get_retail_chatter_sync_dates(
        &self,
        source: &str,
        since_date: &str,
    ) -> Result<Vec<String>> {
        let source = source.to_string();
        let since_date = since_date.to_string();
        self.with_conn(move |conn| get_retail_chatter_sync_dates_conn(conn, &source, &since_date))
            .await
    }

    pub async fn upsert_wiki_spike_audit(&self, rec: &WikiSpikeAuditRecord) -> Result<()> {
        let rec = rec.clone();
        self.with_conn(move |conn| upsert_wiki_spike_audit_conn(conn, &rec))
            .await
    }

    pub async fn get_wiki_spike_audit(&self, symbol: &str) -> Result<Option<WikiSpikeAuditRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| get_wiki_spike_audit_conn(conn, &symbol))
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
        watched_at: r.get(5)?,
    })
}
