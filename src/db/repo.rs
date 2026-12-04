use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::db::Db;
use crate::error::Result;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TickerRecord {
    pub symbol: String,
    pub name: String,
    pub cik: Option<String>,
    pub wiki_slug: Option<String>,
    pub trends_query: Option<String>,
    pub gdelt_query: Option<String>,
    pub is_macro_etf: bool,
    pub added_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventLinkRecord {
    pub id: i64,
    pub symbol: String,
    pub venue: String,
    pub external_id: String,
    pub title: String,
    pub relation: String,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyMetricRow {
    pub symbol: String,
    pub trade_date: String,
    pub wiki_views: Option<i64>,
    pub gdelt_vol_share: Option<f64>,
    pub gdelt_tone: Option<f64>,
    pub finra_short_vol: Option<f64>,
    pub finra_total_vol: Option<f64>,
    pub finra_short_ratio: Option<f64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InsiderTxRecord {
    pub accession_no: String,
    pub line_idx: i64,
    pub symbol: String,
    pub filing_date: String,
    pub trade_date: String,
    pub insider_name: String,
    pub insider_title: String,
    pub tx_code: String,
    pub shares: f64,
    pub price: f64,
    pub usd_value: f64,
    pub is_10b5_1: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PredictionSnapshotRecord {
    pub id: i64,
    pub link_id: i64,
    pub captured_at: i64,
    pub yes_prob: f64,
    pub volume_usd: Option<f64>,
    pub spread: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextEvidenceRecord {
    pub id: String,
    pub symbol: String,
    pub source: String,
    pub published_at: i64,
    pub title_or_text: String,
    pub url: Option<String>,
    pub raw_tone: Option<f64>,
}

impl Db {
    pub async fn upsert_ticker(&self, t: &TickerRecord) -> Result<()> {
        let t = t.clone();
        self.with_conn(move |conn| {
            conn.execute(
                r#"
                INSERT INTO tickers (symbol, name, cik, wiki_slug, trends_query, gdelt_query, is_macro_etf, added_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                ON CONFLICT(symbol) DO UPDATE SET
                    name = excluded.name,
                    cik = COALESCE(excluded.cik, tickers.cik),
                    wiki_slug = COALESCE(excluded.wiki_slug, tickers.wiki_slug),
                    trends_query = COALESCE(excluded.trends_query, tickers.trends_query),
                    gdelt_query = COALESCE(excluded.gdelt_query, tickers.gdelt_query),
                    is_macro_etf = excluded.is_macro_etf
                "#,
                params![
                    t.symbol,
                    t.name,
                    t.cik,
                    t.wiki_slug,
                    t.trends_query,
                    t.gdelt_query,
                    if t.is_macro_etf { 1_i64 } else { 0_i64 },
                    t.added_at,
                ],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn get_ticker(&self, symbol: &str) -> Result<Option<TickerRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            conn.query_row(
                "SELECT symbol, name, cik, wiki_slug, trends_query, gdelt_query, is_macro_etf, added_at FROM tickers WHERE symbol = ?1",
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
                "SELECT symbol, name, cik, wiki_slug, trends_query, gdelt_query, is_macro_etf, added_at FROM tickers ORDER BY symbol ASC",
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
            let n = conn.execute("DELETE FROM tickers WHERE symbol = ?1", params![symbol])?;
            Ok(n > 0)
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

    pub async fn upsert_gdelt_daily(
        &self,
        symbol: &str,
        vol_points: &[(String, f64)],
        tone_points: &[(String, f64)],
    ) -> Result<()> {
        let symbol = symbol.to_string();
        let vol_points = vol_points.to_vec();
        let tone_points = tone_points.to_vec();
        let now = Utc::now().timestamp();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut vol_stmt = tx.prepare(
                    r#"
                    INSERT INTO daily_metrics (symbol, trade_date, gdelt_vol_share, updated_at)
                    VALUES (?1, ?2, ?3, ?4)
                    ON CONFLICT(symbol, trade_date) DO UPDATE SET
                        gdelt_vol_share = excluded.gdelt_vol_share,
                        updated_at = excluded.updated_at
                    "#,
                )?;
                for (date, vol) in &vol_points {
                    vol_stmt.execute(params![symbol, date, vol, now])?;
                }
            }
            {
                let mut tone_stmt = tx.prepare(
                    r#"
                    INSERT INTO daily_metrics (symbol, trade_date, gdelt_tone, updated_at)
                    VALUES (?1, ?2, ?3, ?4)
                    ON CONFLICT(symbol, trade_date) DO UPDATE SET
                        gdelt_tone = excluded.gdelt_tone,
                        updated_at = excluded.updated_at
                    "#,
                )?;
                for (date, tone) in &tone_points {
                    tone_stmt.execute(params![symbol, date, tone, now])?;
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
                SELECT symbol, trade_date, wiki_views, gdelt_vol_share, gdelt_tone,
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
                        gdelt_vol_share: r.get(3)?,
                        gdelt_tone: r.get(4)?,
                        finra_short_vol: r.get(5)?,
                        finra_total_vol: r.get(6)?,
                        finra_short_ratio: r.get(7)?,
                        updated_at: r.get(8)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }

    pub async fn upsert_insider_transactions(&self, txs: &[InsiderTxRecord]) -> Result<()> {
        if txs.is_empty() {
            return Ok(());
        }
        let txs = txs.to_vec();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare(
                    r#"
                    INSERT INTO insider_transactions
                        (accession_no, line_idx, symbol, filing_date, trade_date, insider_name, insider_title, tx_code, shares, price, usd_value, is_10b5_1)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                    ON CONFLICT(accession_no, line_idx) DO UPDATE SET
                        filing_date = excluded.filing_date,
                        trade_date = excluded.trade_date,
                        insider_name = excluded.insider_name,
                        insider_title = excluded.insider_title,
                        tx_code = excluded.tx_code,
                        shares = excluded.shares,
                        price = excluded.price,
                        usd_value = excluded.usd_value,
                        is_10b5_1 = excluded.is_10b5_1
                    "#,
                )?;
                for row in &txs {
                    stmt.execute(params![
                        row.accession_no,
                        row.line_idx,
                        row.symbol,
                        row.filing_date,
                        row.trade_date,
                        row.insider_name,
                        row.insider_title,
                        row.tx_code,
                        row.shares,
                        row.price,
                        row.usd_value,
                        if row.is_10b5_1 { 1_i64 } else { 0_i64 },
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_insider_transactions(
        &self,
        symbol: &str,
        since_date: &str,
    ) -> Result<Vec<InsiderTxRecord>> {
        let symbol = symbol.to_string();
        let since_date = since_date.to_string();
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT accession_no, line_idx, symbol, filing_date, trade_date, insider_name,
                       insider_title, tx_code, shares, price, usd_value, is_10b5_1
                FROM insider_transactions
                WHERE symbol = ?1 AND trade_date >= ?2
                ORDER BY trade_date DESC, usd_value DESC
                "#,
            )?;
            let rows = stmt
                .query_map(params![symbol, since_date], |r| {
                    Ok(InsiderTxRecord {
                        accession_no: r.get(0)?,
                        line_idx: r.get(1)?,
                        symbol: r.get(2)?,
                        filing_date: r.get(3)?,
                        trade_date: r.get(4)?,
                        insider_name: r.get(5)?,
                        insider_title: r.get(6)?,
                        tx_code: r.get(7)?,
                        shares: r.get(8)?,
                        price: r.get(9)?,
                        usd_value: r.get(10)?,
                        is_10b5_1: r.get::<_, i64>(11)? != 0,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }

    pub async fn upsert_event_link(
        &self,
        symbol: &str,
        venue: &str,
        external_id: &str,
        title: &str,
        relation: &str,
    ) -> Result<EventLinkRecord> {
        let symbol = symbol.to_string();
        let venue = venue.to_string();
        let external_id = external_id.to_string();
        let title = title.to_string();
        let relation = relation.to_string();
        self.with_conn(move |conn| {
            conn.execute(
                r#"
                INSERT INTO ticker_event_links (symbol, venue, external_id, title, relation, active)
                VALUES (?1, ?2, ?3, ?4, ?5, 1)
                ON CONFLICT(symbol, venue, external_id) DO UPDATE SET
                    title = excluded.title,
                    relation = excluded.relation,
                    active = 1
                "#,
                params![symbol, venue, external_id, title, relation],
            )?;
            conn.query_row(
                "SELECT id, symbol, venue, external_id, title, relation, active FROM ticker_event_links WHERE symbol = ?1 AND venue = ?2 AND external_id = ?3",
                params![symbol, venue, external_id],
                row_to_event_link,
            )
        })
        .await
    }

    pub async fn list_event_links(&self, symbol: &str) -> Result<Vec<EventLinkRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT id, symbol, venue, external_id, title, relation, active FROM ticker_event_links WHERE symbol = ?1 AND active = 1 ORDER BY id ASC",
            )?;
            let rows = stmt
                .query_map(params![symbol], row_to_event_link)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }

    pub async fn insert_prediction_snapshot(
        &self,
        link_id: i64,
        captured_at: i64,
        yes_prob: f64,
        volume_usd: Option<f64>,
        spread: Option<f64>,
    ) -> Result<()> {
        self.with_conn(move |conn| {
            conn.execute(
                r#"
                INSERT INTO prediction_snapshots (link_id, captured_at, yes_prob, volume_usd, spread)
                VALUES (?1, ?2, ?3, ?4, ?5)
                "#,
                params![link_id, captured_at, yes_prob, volume_usd, spread],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn get_prediction_snapshots(
        &self,
        link_id: i64,
        since_ts: i64,
    ) -> Result<Vec<PredictionSnapshotRecord>> {
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT id, link_id, captured_at, yes_prob, volume_usd, spread
                FROM prediction_snapshots
                WHERE link_id = ?1 AND captured_at >= ?2
                ORDER BY captured_at ASC
                "#,
            )?;
            let rows = stmt
                .query_map(params![link_id, since_ts], |r| {
                    Ok(PredictionSnapshotRecord {
                        id: r.get(0)?,
                        link_id: r.get(1)?,
                        captured_at: r.get(2)?,
                        yes_prob: r.get(3)?,
                        volume_usd: r.get(4)?,
                        spread: r.get(5)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }

    pub async fn upsert_text_evidence(&self, items: &[TextEvidenceRecord]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let items = items.to_vec();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare(
                    r#"
                    INSERT INTO text_evidence (id, symbol, source, published_at, title_or_text, url, raw_tone)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                    ON CONFLICT(id) DO UPDATE SET
                        title_or_text = excluded.title_or_text,
                        url = COALESCE(excluded.url, text_evidence.url)
                    "#,
                )?;
                for item in &items {
                    stmt.execute(params![
                        item.id,
                        item.symbol,
                        item.source,
                        item.published_at,
                        item.title_or_text,
                        item.url,
                        item.raw_tone,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_recent_text_evidence(
        &self,
        symbol: &str,
        sources: &[&str],
        limit: i64,
    ) -> Result<Vec<TextEvidenceRecord>> {
        if sources.is_empty() {
            return Ok(Vec::new());
        }
        let symbol = symbol.to_string();
        let owned_sources: Vec<String> = sources.iter().map(|s| s.to_string()).collect();
        self.with_conn(move |conn| {
            let placeholders = vec!["?"; owned_sources.len()].join(", ");
            let sql = format!(
                "SELECT id, symbol, source, published_at, title_or_text, url, raw_tone FROM text_evidence WHERE symbol = ? AND source IN ({placeholders}) ORDER BY published_at DESC LIMIT ?"
            );
            let mut dyn_params: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(owned_sources.len() + 2);
            dyn_params.push(&symbol);
            for s in &owned_sources {
                dyn_params.push(s);
            }
            dyn_params.push(&limit);

            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt
                .query_map(dyn_params.as_slice(), |r| {
                    Ok(TextEvidenceRecord {
                        id: r.get(0)?,
                        symbol: r.get(1)?,
                        source: r.get(2)?,
                        published_at: r.get(3)?,
                        title_or_text: r.get(4)?,
                        url: r.get(5)?,
                        raw_tone: r.get(6)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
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
        trends_query: r.get(4)?,
        gdelt_query: r.get(5)?,
        is_macro_etf: r.get::<_, i64>(6)? != 0,
        added_at: r.get(7)?,
    })
}

fn row_to_event_link(r: &rusqlite::Row<'_>) -> rusqlite::Result<EventLinkRecord> {
    Ok(EventLinkRecord {
        id: r.get(0)?,
        symbol: r.get(1)?,
        venue: r.get(2)?,
        external_id: r.get(3)?,
        title: r.get(4)?,
        relation: r.get(5)?,
        active: r.get::<_, i64>(6)? != 0,
    })
}
