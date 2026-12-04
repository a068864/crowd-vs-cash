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
    pub close_price: Option<f64>,
    pub analyst_buy_pct: Option<f64>,
    pub analyst_count: Option<i64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecXbrlQuarterRecord {
    pub symbol: String,
    pub period_end: String,
    pub fiscal_period: String,
    pub form: String,
    pub revenue_usd: Option<f64>,
    pub eps_diluted: Option<f64>,
    pub operating_income_usd: Option<f64>,
    pub da_usd: Option<f64>,
    pub net_income_usd: Option<f64>,
    pub ocf_usd: Option<f64>,
    pub capex_usd: Option<f64>,
    pub buybacks_usd: Option<f64>,
    pub cash_st_inv_usd: Option<f64>,
    pub total_debt_usd: Option<f64>,
    pub equity_usd: Option<f64>,
    pub diluted_shares: Option<f64>,
    pub currency: Option<String>,
    pub filed_date: Option<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalystRecommendationRecord {
    pub symbol: String,
    pub period: String,
    pub strong_buy: i64,
    pub buy: i64,
    pub hold: i64,
    pub sell: i64,
    pub strong_sell: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EarningsRecord {
    pub symbol: String,
    pub period: String,
    pub record_type: String,
    pub quarter: Option<i64>,
    pub year: Option<i64>,
    pub actual_eps: Option<f64>,
    pub estimate_eps: Option<f64>,
    pub surprise: Option<f64>,
    pub surprise_pct: Option<f64>,
    pub revenue_estimate: Option<f64>,
    pub revenue_actual: Option<f64>,
    pub hour: Option<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CftcCotRecord {
    pub contract_code: String,
    pub report_date: String,
    pub market_name: String,
    pub open_interest: f64,
    pub noncomm_long: f64,
    pub noncomm_short: f64,
    pub noncomm_net: f64,
    pub comm_long: Option<f64>,
    pub comm_short: Option<f64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketQuoteRecord {
    pub symbol: String,
    pub source: String,
    pub price: f64,
    pub change: Option<f64>,
    pub change_pct: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub open: Option<f64>,
    pub prev_close: Option<f64>,
    pub quote_ts: Option<i64>,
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
    pub is_corporate_insider: bool,
    pub is_ten_pct_owner: bool,
    pub ownership_type: String,
    pub nature_of_ownership: Option<String>,
    pub post_tx_shares: Option<f64>,
    pub rpt_owner_cik: Option<String>,
    pub is_amendment: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InsiderSyncMetaRecord {
    pub symbol: String,
    pub skipped_non_issuer_filings: i64,
    pub truncated_by_fetch_cap: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompanyValuationRecord {
    pub symbol: String,
    pub source: String,
    pub currency: Option<String>,
    pub finnhub_industry: Option<String>,
    pub market_cap_usd: Option<f64>,
    pub shares_outstanding: Option<f64>,
    pub pe_ttm: Option<f64>,
    pub forward_pe: Option<f64>,
    pub pb_annual: Option<f64>,
    pub ev_to_fcf_ttm: Option<f64>,
    pub ev_to_ebitda_ttm: Option<f64>,
    pub operating_margin_ttm_pct: Option<f64>,
    pub week_52_high: Option<f64>,
    pub week_52_low: Option<f64>,
    pub series_json: Option<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpsEstimateSnapshotRecord {
    pub symbol: String,
    pub target_period: String,
    pub captured_date: String,
    pub eps_estimate: f64,
    pub revenue_est: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetailChatterRecord {
    pub symbol: String,
    pub trade_date: String,
    pub source: String,
    pub rank: Option<i64>,
    pub rank_24h_ago: Option<i64>,
    pub mentions_24h: Option<i64>,
    pub mentions_24h_ago: Option<i64>,
    pub upvotes_24h: Option<i64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WikiSpikeAuditRecord {
    pub symbol: String,
    pub slug: String,
    pub is_obituary_or_bio: bool,
    pub is_non_company_page: bool,
    pub has_cultural_edits: bool,
    pub has_financial_edits: bool,
    pub edits_7d: i64,
    pub detail: Option<String>,
    pub updated_at: i64,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DossierSnapshotRecord {
    pub id: i64,
    pub symbol: String,
    pub scanned_at_utc: String,
    pub schema_version: String,
    pub snapshot_json: String,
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

    pub async fn upsert_daily_close_price(
        &self,
        symbol: &str,
        trade_date: &str,
        close_price: f64,
    ) -> Result<()> {
        let symbol = symbol.to_string();
        let trade_date = trade_date.to_string();
        let now = Utc::now().timestamp();
        self.with_conn(move |conn| {
            conn.execute(
                r#"
                INSERT INTO daily_metrics (symbol, trade_date, close_price, updated_at)
                VALUES (?1, ?2, ?3, ?4)
                ON CONFLICT(symbol, trade_date) DO UPDATE SET
                    close_price = excluded.close_price,
                    updated_at = excluded.updated_at
                "#,
                params![symbol, trade_date, close_price, now],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn upsert_daily_analyst_summary(
        &self,
        symbol: &str,
        trade_date: &str,
        buy_pct: f64,
        analyst_count: i64,
    ) -> Result<()> {
        let symbol = symbol.to_string();
        let trade_date = trade_date.to_string();
        let now = Utc::now().timestamp();
        self.with_conn(move |conn| {
            conn.execute(
                r#"
                INSERT INTO daily_metrics (symbol, trade_date, analyst_buy_pct, analyst_count, updated_at)
                VALUES (?1, ?2, ?3, ?4, ?5)
                ON CONFLICT(symbol, trade_date) DO UPDATE SET
                    analyst_buy_pct = excluded.analyst_buy_pct,
                    analyst_count = excluded.analyst_count,
                    updated_at = excluded.updated_at
                "#,
                params![symbol, trade_date, buy_pct, analyst_count, now],
            )?;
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
                       finra_short_vol, finra_total_vol, finra_short_ratio,
                       close_price, analyst_buy_pct, analyst_count, updated_at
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
                        close_price: r.get(8)?,
                        analyst_buy_pct: r.get(9)?,
                        analyst_count: r.get(10)?,
                        updated_at: r.get(11)?,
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
                        (accession_no, line_idx, symbol, filing_date, trade_date, insider_name, insider_title,
                         tx_code, shares, price, usd_value, is_10b5_1,
                         is_corporate_insider, is_ten_pct_owner, ownership_type, nature_of_ownership,
                         post_tx_shares, rpt_owner_cik, is_amendment)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
                    ON CONFLICT(accession_no, line_idx) DO UPDATE SET
                        symbol = excluded.symbol,
                        filing_date = excluded.filing_date,
                        trade_date = excluded.trade_date,
                        insider_name = excluded.insider_name,
                        insider_title = excluded.insider_title,
                        tx_code = excluded.tx_code,
                        shares = excluded.shares,
                        price = excluded.price,
                        usd_value = excluded.usd_value,
                        is_10b5_1 = excluded.is_10b5_1,
                        is_corporate_insider = excluded.is_corporate_insider,
                        is_ten_pct_owner = excluded.is_ten_pct_owner,
                        ownership_type = excluded.ownership_type,
                        nature_of_ownership = excluded.nature_of_ownership,
                        post_tx_shares = excluded.post_tx_shares,
                        rpt_owner_cik = excluded.rpt_owner_cik,
                        is_amendment = excluded.is_amendment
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
                        if row.is_corporate_insider { 1_i64 } else { 0_i64 },
                        if row.is_ten_pct_owner { 1_i64 } else { 0_i64 },
                        row.ownership_type,
                        row.nature_of_ownership,
                        row.post_tx_shares,
                        row.rpt_owner_cik,
                        if row.is_amendment { 1_i64 } else { 0_i64 },
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    /// Replaces recent insider transactions for a symbol within the sync window,
    /// purging any legacy/non-issuer rows poisoned prior to v3 `<issuerCik>` gating.
    pub async fn replace_insider_transactions_for_symbol(
        &self,
        symbol: &str,
        since_filing_date: &str,
        txs: &[InsiderTxRecord],
    ) -> Result<()> {
        let symbol = symbol.to_uppercase();
        let since_filing_date = since_filing_date.to_string();
        let txs = txs.to_vec();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "DELETE FROM insider_transactions WHERE symbol = ?1 AND filing_date >= ?2",
                params![symbol, since_filing_date],
            )?;
            {
                let mut stmt = tx.prepare(
                    r#"
                    INSERT INTO insider_transactions
                        (accession_no, line_idx, symbol, filing_date, trade_date, insider_name, insider_title,
                         tx_code, shares, price, usd_value, is_10b5_1,
                         is_corporate_insider, is_ten_pct_owner, ownership_type, nature_of_ownership,
                         post_tx_shares, rpt_owner_cik, is_amendment)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
                    ON CONFLICT(accession_no, line_idx) DO UPDATE SET
                        symbol = excluded.symbol,
                        filing_date = excluded.filing_date,
                        trade_date = excluded.trade_date,
                        insider_name = excluded.insider_name,
                        insider_title = excluded.insider_title,
                        tx_code = excluded.tx_code,
                        shares = excluded.shares,
                        price = excluded.price,
                        usd_value = excluded.usd_value,
                        is_10b5_1 = excluded.is_10b5_1,
                        is_corporate_insider = excluded.is_corporate_insider,
                        is_ten_pct_owner = excluded.is_ten_pct_owner,
                        ownership_type = excluded.ownership_type,
                        nature_of_ownership = excluded.nature_of_ownership,
                        post_tx_shares = excluded.post_tx_shares,
                        rpt_owner_cik = excluded.rpt_owner_cik,
                        is_amendment = excluded.is_amendment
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
                        if row.is_corporate_insider { 1_i64 } else { 0_i64 },
                        if row.is_ten_pct_owner { 1_i64 } else { 0_i64 },
                        row.ownership_type,
                        row.nature_of_ownership,
                        row.post_tx_shares,
                        row.rpt_owner_cik,
                        if row.is_amendment { 1_i64 } else { 0_i64 },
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
                       insider_title, tx_code, shares, price, usd_value, is_10b5_1,
                       is_corporate_insider, is_ten_pct_owner, ownership_type, nature_of_ownership,
                       post_tx_shares, rpt_owner_cik, is_amendment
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
                        is_corporate_insider: r.get::<_, i64>(12)? != 0,
                        is_ten_pct_owner: r.get::<_, i64>(13)? != 0,
                        ownership_type: r.get(14)?,
                        nature_of_ownership: r.get(15)?,
                        post_tx_shares: r.get(16)?,
                        rpt_owner_cik: r.get(17)?,
                        is_amendment: r.get::<_, i64>(18)? != 0,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }

    pub async fn upsert_insider_sync_meta(&self, meta: &InsiderSyncMetaRecord) -> Result<()> {
        let meta = meta.clone();
        self.with_conn(move |conn| {
            conn.execute(
                r#"
                INSERT INTO insider_sync_meta (symbol, skipped_non_issuer_filings, truncated_by_fetch_cap, updated_at)
                VALUES (?1, ?2, ?3, ?4)
                ON CONFLICT(symbol) DO UPDATE SET
                    skipped_non_issuer_filings = excluded.skipped_non_issuer_filings,
                    truncated_by_fetch_cap = excluded.truncated_by_fetch_cap,
                    updated_at = excluded.updated_at
                "#,
                params![
                    meta.symbol,
                    meta.skipped_non_issuer_filings,
                    if meta.truncated_by_fetch_cap { 1_i64 } else { 0_i64 },
                    meta.updated_at,
                ],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn get_insider_sync_meta(&self, symbol: &str) -> Result<Option<InsiderSyncMetaRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            conn.query_row(
                "SELECT symbol, skipped_non_issuer_filings, truncated_by_fetch_cap, updated_at FROM insider_sync_meta WHERE symbol = ?1",
                params![symbol],
                |r| {
                    Ok(InsiderSyncMetaRecord {
                        symbol: r.get(0)?,
                        skipped_non_issuer_filings: r.get(1)?,
                        truncated_by_fetch_cap: r.get::<_, i64>(2)? != 0,
                        updated_at: r.get(3)?,
                    })
                },
            )
            .optional()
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

    pub async fn get_text_evidence_since(
        &self,
        symbol: &str,
        sources: &[&str],
        since_ts: i64,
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
                "SELECT id, symbol, source, published_at, title_or_text, url, raw_tone FROM text_evidence WHERE symbol = ? AND published_at >= ? AND source IN ({placeholders}) ORDER BY published_at DESC LIMIT ?"
            );
            let mut dyn_params: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(owned_sources.len() + 3);
            dyn_params.push(&symbol);
            dyn_params.push(&since_ts);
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

    pub async fn upsert_sec_xbrl_quarters(&self, rows: &[SecXbrlQuarterRecord]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let rows = rows.to_vec();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare(
                    r#"
                    INSERT INTO sec_xbrl_quarters
                        (symbol, period_end, fiscal_period, form, revenue_usd, eps_diluted,
                         operating_income_usd, da_usd, net_income_usd, ocf_usd, capex_usd, buybacks_usd,
                         cash_st_inv_usd, total_debt_usd, equity_usd, diluted_shares, currency,
                         filed_date, updated_at)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
                    ON CONFLICT(symbol, period_end, fiscal_period) DO UPDATE SET
                        form = excluded.form,
                        revenue_usd = COALESCE(excluded.revenue_usd, sec_xbrl_quarters.revenue_usd),
                        eps_diluted = COALESCE(excluded.eps_diluted, sec_xbrl_quarters.eps_diluted),
                        operating_income_usd = COALESCE(excluded.operating_income_usd, sec_xbrl_quarters.operating_income_usd),
                        da_usd = COALESCE(excluded.da_usd, sec_xbrl_quarters.da_usd),
                        net_income_usd = COALESCE(excluded.net_income_usd, sec_xbrl_quarters.net_income_usd),
                        ocf_usd = COALESCE(excluded.ocf_usd, sec_xbrl_quarters.ocf_usd),
                        capex_usd = COALESCE(excluded.capex_usd, sec_xbrl_quarters.capex_usd),
                        buybacks_usd = COALESCE(excluded.buybacks_usd, sec_xbrl_quarters.buybacks_usd),
                        cash_st_inv_usd = COALESCE(excluded.cash_st_inv_usd, sec_xbrl_quarters.cash_st_inv_usd),
                        total_debt_usd = COALESCE(excluded.total_debt_usd, sec_xbrl_quarters.total_debt_usd),
                        equity_usd = COALESCE(excluded.equity_usd, sec_xbrl_quarters.equity_usd),
                        diluted_shares = COALESCE(excluded.diluted_shares, sec_xbrl_quarters.diluted_shares),
                        currency = COALESCE(excluded.currency, sec_xbrl_quarters.currency),
                        filed_date = COALESCE(excluded.filed_date, sec_xbrl_quarters.filed_date),
                        updated_at = excluded.updated_at
                    "#,
                )?;
                for row in &rows {
                    stmt.execute(params![
                        row.symbol,
                        row.period_end,
                        row.fiscal_period,
                        row.form,
                        row.revenue_usd,
                        row.eps_diluted,
                        row.operating_income_usd,
                        row.da_usd,
                        row.net_income_usd,
                        row.ocf_usd,
                        row.capex_usd,
                        row.buybacks_usd,
                        row.cash_st_inv_usd,
                        row.total_debt_usd,
                        row.equity_usd,
                        row.diluted_shares,
                        row.currency,
                        row.filed_date,
                        row.updated_at,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_sec_xbrl_quarters(
        &self,
        symbol: &str,
        limit: i64,
    ) -> Result<Vec<SecXbrlQuarterRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT symbol, period_end, fiscal_period, form, revenue_usd, eps_diluted,
                       operating_income_usd, da_usd, net_income_usd, ocf_usd, capex_usd, buybacks_usd,
                       cash_st_inv_usd, total_debt_usd, equity_usd, diluted_shares, currency,
                       filed_date, updated_at
                FROM sec_xbrl_quarters
                WHERE symbol = ?1
                ORDER BY period_end DESC, fiscal_period DESC
                LIMIT ?2
                "#,
            )?;
            let rows = stmt
                .query_map(params![symbol, limit], |r| {
                    Ok(SecXbrlQuarterRecord {
                        symbol: r.get(0)?,
                        period_end: r.get(1)?,
                        fiscal_period: r.get(2)?,
                        form: r.get(3)?,
                        revenue_usd: r.get(4)?,
                        eps_diluted: r.get(5)?,
                        operating_income_usd: r.get(6)?,
                        da_usd: r.get(7)?,
                        net_income_usd: r.get(8)?,
                        ocf_usd: r.get(9)?,
                        capex_usd: r.get(10)?,
                        buybacks_usd: r.get(11)?,
                        cash_st_inv_usd: r.get(12)?,
                        total_debt_usd: r.get(13)?,
                        equity_usd: r.get(14)?,
                        diluted_shares: r.get(15)?,
                        currency: r.get(16)?,
                        filed_date: r.get(17)?,
                        updated_at: r.get(18)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }

    pub async fn upsert_company_valuation(&self, rec: &CompanyValuationRecord) -> Result<()> {
        let rec = rec.clone();
        self.with_conn(move |conn| {
            conn.execute(
                r#"
                INSERT INTO company_valuation_cache
                    (symbol, source, currency, finnhub_industry, market_cap_usd, shares_outstanding,
                     pe_ttm, forward_pe, pb_annual, ev_to_fcf_ttm, ev_to_ebitda_ttm,
                     operating_margin_ttm_pct, week_52_high, week_52_low, series_json, updated_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
                ON CONFLICT(symbol) DO UPDATE SET
                    source = excluded.source,
                    currency = COALESCE(excluded.currency, company_valuation_cache.currency),
                    finnhub_industry = COALESCE(excluded.finnhub_industry, company_valuation_cache.finnhub_industry),
                    market_cap_usd = COALESCE(excluded.market_cap_usd, company_valuation_cache.market_cap_usd),
                    shares_outstanding = COALESCE(excluded.shares_outstanding, company_valuation_cache.shares_outstanding),
                    pe_ttm = COALESCE(excluded.pe_ttm, company_valuation_cache.pe_ttm),
                    forward_pe = COALESCE(excluded.forward_pe, company_valuation_cache.forward_pe),
                    pb_annual = COALESCE(excluded.pb_annual, company_valuation_cache.pb_annual),
                    ev_to_fcf_ttm = COALESCE(excluded.ev_to_fcf_ttm, company_valuation_cache.ev_to_fcf_ttm),
                    ev_to_ebitda_ttm = COALESCE(excluded.ev_to_ebitda_ttm, company_valuation_cache.ev_to_ebitda_ttm),
                    operating_margin_ttm_pct = COALESCE(excluded.operating_margin_ttm_pct, company_valuation_cache.operating_margin_ttm_pct),
                    week_52_high = COALESCE(excluded.week_52_high, company_valuation_cache.week_52_high),
                    week_52_low = COALESCE(excluded.week_52_low, company_valuation_cache.week_52_low),
                    series_json = COALESCE(excluded.series_json, company_valuation_cache.series_json),
                    updated_at = excluded.updated_at
                "#,
                params![
                    rec.symbol,
                    rec.source,
                    rec.currency,
                    rec.finnhub_industry,
                    rec.market_cap_usd,
                    rec.shares_outstanding,
                    rec.pe_ttm,
                    rec.forward_pe,
                    rec.pb_annual,
                    rec.ev_to_fcf_ttm,
                    rec.ev_to_ebitda_ttm,
                    rec.operating_margin_ttm_pct,
                    rec.week_52_high,
                    rec.week_52_low,
                    rec.series_json,
                    rec.updated_at,
                ],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn get_company_valuation(
        &self,
        symbol: &str,
    ) -> Result<Option<CompanyValuationRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            conn.query_row(
                r#"
                SELECT symbol, source, currency, finnhub_industry, market_cap_usd, shares_outstanding,
                       pe_ttm, forward_pe, pb_annual, ev_to_fcf_ttm, ev_to_ebitda_ttm,
                       operating_margin_ttm_pct, week_52_high, week_52_low, series_json, updated_at
                FROM company_valuation_cache
                WHERE symbol = ?1
                "#,
                params![symbol],
                |r| {
                    Ok(CompanyValuationRecord {
                        symbol: r.get(0)?,
                        source: r.get(1)?,
                        currency: r.get(2)?,
                        finnhub_industry: r.get(3)?,
                        market_cap_usd: r.get(4)?,
                        shares_outstanding: r.get(5)?,
                        pe_ttm: r.get(6)?,
                        forward_pe: r.get(7)?,
                        pb_annual: r.get(8)?,
                        ev_to_fcf_ttm: r.get(9)?,
                        ev_to_ebitda_ttm: r.get(10)?,
                        operating_margin_ttm_pct: r.get(11)?,
                        week_52_high: r.get(12)?,
                        week_52_low: r.get(13)?,
                        series_json: r.get(14)?,
                        updated_at: r.get(15)?,
                    })
                },
            )
            .optional()
        })
        .await
    }

    pub async fn upsert_eps_estimate_snapshots(
        &self,
        rows: &[EpsEstimateSnapshotRecord],
    ) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let rows = rows.to_vec();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare(
                    r#"
                    INSERT INTO eps_estimate_snapshots
                        (symbol, target_period, captured_date, eps_estimate, revenue_est)
                    VALUES (?1, ?2, ?3, ?4, ?5)
                    ON CONFLICT(symbol, target_period, captured_date) DO UPDATE SET
                        eps_estimate = excluded.eps_estimate,
                        revenue_est = COALESCE(excluded.revenue_est, eps_estimate_snapshots.revenue_est)
                    "#,
                )?;
                for row in &rows {
                    stmt.execute(params![
                        row.symbol,
                        row.target_period,
                        row.captured_date,
                        row.eps_estimate,
                        row.revenue_est,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_eps_estimate_snapshots(
        &self,
        symbol: &str,
        target_period: &str,
    ) -> Result<Vec<EpsEstimateSnapshotRecord>> {
        let symbol = symbol.to_string();
        let target_period = target_period.to_string();
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT symbol, target_period, captured_date, eps_estimate, revenue_est
                FROM eps_estimate_snapshots
                WHERE symbol = ?1 AND target_period = ?2
                ORDER BY captured_date ASC
                "#,
            )?;
            let rows = stmt
                .query_map(params![symbol, target_period], |r| {
                    Ok(EpsEstimateSnapshotRecord {
                        symbol: r.get(0)?,
                        target_period: r.get(1)?,
                        captured_date: r.get(2)?,
                        eps_estimate: r.get(3)?,
                        revenue_est: r.get(4)?,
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
                    if rec.is_non_company_page { 1_i64 } else { 0_i64 },
                    if rec.has_cultural_edits { 1_i64 } else { 0_i64 },
                    if rec.has_financial_edits { 1_i64 } else { 0_i64 },
                    rec.edits_7d,
                    rec.detail,
                    rec.updated_at,
                ],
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

    pub async fn upsert_analyst_recommendations(
        &self,
        rows: &[AnalystRecommendationRecord],
    ) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let rows = rows.to_vec();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare(
                    r#"
                    INSERT INTO analyst_recommendations
                        (symbol, period, strong_buy, buy, hold, sell, strong_sell, updated_at)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                    ON CONFLICT(symbol, period) DO UPDATE SET
                        strong_buy = excluded.strong_buy,
                        buy = excluded.buy,
                        hold = excluded.hold,
                        sell = excluded.sell,
                        strong_sell = excluded.strong_sell,
                        updated_at = excluded.updated_at
                    "#,
                )?;
                for row in &rows {
                    stmt.execute(params![
                        row.symbol,
                        row.period,
                        row.strong_buy,
                        row.buy,
                        row.hold,
                        row.sell,
                        row.strong_sell,
                        row.updated_at,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_analyst_recommendations(
        &self,
        symbol: &str,
        limit: i64,
    ) -> Result<Vec<AnalystRecommendationRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT symbol, period, strong_buy, buy, hold, sell, strong_sell, updated_at
                FROM analyst_recommendations
                WHERE symbol = ?1
                ORDER BY period DESC
                LIMIT ?2
                "#,
            )?;
            let rows = stmt
                .query_map(params![symbol, limit], |r| {
                    Ok(AnalystRecommendationRecord {
                        symbol: r.get(0)?,
                        period: r.get(1)?,
                        strong_buy: r.get(2)?,
                        buy: r.get(3)?,
                        hold: r.get(4)?,
                        sell: r.get(5)?,
                        strong_sell: r.get(6)?,
                        updated_at: r.get(7)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }

    pub async fn upsert_earnings_records(&self, rows: &[EarningsRecord]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let rows = rows.to_vec();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare(
                    r#"
                    INSERT INTO earnings_records
                        (symbol, period, record_type, quarter, year, actual_eps, estimate_eps, surprise, surprise_pct, revenue_estimate, revenue_actual, hour, updated_at)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                    ON CONFLICT(symbol, period, record_type) DO UPDATE SET
                        quarter = COALESCE(excluded.quarter, earnings_records.quarter),
                        year = COALESCE(excluded.year, earnings_records.year),
                        actual_eps = COALESCE(excluded.actual_eps, earnings_records.actual_eps),
                        estimate_eps = COALESCE(excluded.estimate_eps, earnings_records.estimate_eps),
                        surprise = COALESCE(excluded.surprise, earnings_records.surprise),
                        surprise_pct = COALESCE(excluded.surprise_pct, earnings_records.surprise_pct),
                        revenue_estimate = COALESCE(excluded.revenue_estimate, earnings_records.revenue_estimate),
                        revenue_actual = COALESCE(excluded.revenue_actual, earnings_records.revenue_actual),
                        hour = COALESCE(excluded.hour, earnings_records.hour),
                        updated_at = excluded.updated_at
                    "#,
                )?;
                for row in &rows {
                    stmt.execute(params![
                        row.symbol,
                        row.period,
                        row.record_type,
                        row.quarter,
                        row.year,
                        row.actual_eps,
                        row.estimate_eps,
                        row.surprise,
                        row.surprise_pct,
                        row.revenue_estimate,
                        row.revenue_actual,
                        row.hour,
                        row.updated_at,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_earnings_records(&self, symbol: &str) -> Result<Vec<EarningsRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT symbol, period, record_type, quarter, year, actual_eps, estimate_eps,
                       surprise, surprise_pct, revenue_estimate, revenue_actual, hour, updated_at
                FROM earnings_records
                WHERE symbol = ?1
                ORDER BY period DESC
                "#,
            )?;
            let rows = stmt
                .query_map(params![symbol], |r| {
                    Ok(EarningsRecord {
                        symbol: r.get(0)?,
                        period: r.get(1)?,
                        record_type: r.get(2)?,
                        quarter: r.get(3)?,
                        year: r.get(4)?,
                        actual_eps: r.get(5)?,
                        estimate_eps: r.get(6)?,
                        surprise: r.get(7)?,
                        surprise_pct: r.get(8)?,
                        revenue_estimate: r.get(9)?,
                        revenue_actual: r.get(10)?,
                        hour: r.get(11)?,
                        updated_at: r.get(12)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }

    pub async fn upsert_cftc_cot_reports(&self, rows: &[CftcCotRecord]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let rows = rows.to_vec();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare(
                    r#"
                    INSERT INTO cftc_cot_reports
                        (contract_code, report_date, market_name, open_interest, noncomm_long, noncomm_short, noncomm_net, comm_long, comm_short, updated_at)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                    ON CONFLICT(contract_code, report_date) DO UPDATE SET
                        market_name = excluded.market_name,
                        open_interest = excluded.open_interest,
                        noncomm_long = excluded.noncomm_long,
                        noncomm_short = excluded.noncomm_short,
                        noncomm_net = excluded.noncomm_net,
                        comm_long = excluded.comm_long,
                        comm_short = excluded.comm_short,
                        updated_at = excluded.updated_at
                    "#,
                )?;
                for row in &rows {
                    stmt.execute(params![
                        row.contract_code,
                        row.report_date,
                        row.market_name,
                        row.open_interest,
                        row.noncomm_long,
                        row.noncomm_short,
                        row.noncomm_net,
                        row.comm_long,
                        row.comm_short,
                        row.updated_at,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_cftc_cot_reports(
        &self,
        contract_code: &str,
        limit: i64,
    ) -> Result<Vec<CftcCotRecord>> {
        let contract_code = contract_code.to_string();
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT contract_code, report_date, market_name, open_interest, noncomm_long,
                       noncomm_short, noncomm_net, comm_long, comm_short, updated_at
                FROM (
                    SELECT contract_code, report_date, market_name, open_interest, noncomm_long,
                           noncomm_short, noncomm_net, comm_long, comm_short, updated_at
                    FROM cftc_cot_reports
                    WHERE contract_code = ?1
                    ORDER BY report_date DESC
                    LIMIT ?2
                )
                ORDER BY report_date ASC
                "#,
            )?;
            let rows = stmt
                .query_map(params![contract_code, limit], |r| {
                    Ok(CftcCotRecord {
                        contract_code: r.get(0)?,
                        report_date: r.get(1)?,
                        market_name: r.get(2)?,
                        open_interest: r.get(3)?,
                        noncomm_long: r.get(4)?,
                        noncomm_short: r.get(5)?,
                        noncomm_net: r.get(6)?,
                        comm_long: r.get(7)?,
                        comm_short: r.get(8)?,
                        updated_at: r.get(9)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }

    pub async fn upsert_market_quote(&self, q: &MarketQuoteRecord) -> Result<()> {
        let q = q.clone();
        self.with_conn(move |conn| {
            conn.execute(
                r#"
                INSERT INTO market_quotes
                    (symbol, source, price, change, change_pct, high, low, open, prev_close, quote_ts, updated_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                ON CONFLICT(symbol) DO UPDATE SET
                    source = excluded.source,
                    price = excluded.price,
                    change = excluded.change,
                    change_pct = excluded.change_pct,
                    high = excluded.high,
                    low = excluded.low,
                    open = excluded.open,
                    prev_close = excluded.prev_close,
                    quote_ts = excluded.quote_ts,
                    updated_at = excluded.updated_at
                "#,
                params![
                    q.symbol,
                    q.source,
                    q.price,
                    q.change,
                    q.change_pct,
                    q.high,
                    q.low,
                    q.open,
                    q.prev_close,
                    q.quote_ts,
                    q.updated_at,
                ],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn get_market_quote(&self, symbol: &str) -> Result<Option<MarketQuoteRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            conn.query_row(
                r#"
                SELECT symbol, source, price, change, change_pct, high, low, open, prev_close, quote_ts, updated_at
                FROM market_quotes
                WHERE symbol = ?1
                "#,
                params![symbol],
                |r| {
                    Ok(MarketQuoteRecord {
                        symbol: r.get(0)?,
                        source: r.get(1)?,
                        price: r.get(2)?,
                        change: r.get(3)?,
                        change_pct: r.get(4)?,
                        high: r.get(5)?,
                        low: r.get(6)?,
                        open: r.get(7)?,
                        prev_close: r.get(8)?,
                        quote_ts: r.get(9)?,
                        updated_at: r.get(10)?,
                    })
                },
            )
            .optional()
        })
        .await
    }

    pub async fn get_latest_dossier_snapshot(
        &self,
        symbol: &str,
    ) -> Result<Option<DossierSnapshotRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            conn.query_row(
                r#"
                SELECT id, symbol, scanned_at_utc, schema_version, snapshot_json
                FROM dossier_snapshots
                WHERE symbol = ?1
                ORDER BY id DESC
                LIMIT 1
                "#,
                params![symbol],
                |r| {
                    Ok(DossierSnapshotRecord {
                        id: r.get(0)?,
                        symbol: r.get(1)?,
                        scanned_at_utc: r.get(2)?,
                        schema_version: r.get(3)?,
                        snapshot_json: r.get(4)?,
                    })
                },
            )
            .optional()
        })
        .await
    }

    pub async fn insert_dossier_snapshot(
        &self,
        symbol: &str,
        scanned_at_utc: &str,
        schema_version: &str,
        snapshot_json: &str,
    ) -> Result<()> {
        let symbol = symbol.to_string();
        let scanned_at_utc = scanned_at_utc.to_string();
        let schema_version = schema_version.to_string();
        let snapshot_json = snapshot_json.to_string();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            tx.execute(
                r#"
                INSERT INTO dossier_snapshots (symbol, scanned_at_utc, schema_version, snapshot_json)
                VALUES (?1, ?2, ?3, ?4)
                "#,
                params![symbol, scanned_at_utc, schema_version, snapshot_json],
            )?;
            // Retain only the 20 most recent snapshots per symbol
            tx.execute(
                r#"
                DELETE FROM dossier_snapshots
                WHERE symbol = ?1
                  AND id NOT IN (
                      SELECT id FROM dossier_snapshots
                      WHERE symbol = ?1
                      ORDER BY id DESC
                      LIMIT 20
                  )
                "#,
                params![symbol],
            )?;
            tx.commit()?;
            Ok(())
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
