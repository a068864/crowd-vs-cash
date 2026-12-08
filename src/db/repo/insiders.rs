use rusqlite::{OptionalExtension, params};

use crate::db::Db;
use crate::error::Result;

use super::{InsiderSyncMetaRecord, InsiderTxRecord};

impl Db {
    /// Replaces recent insider transactions for a symbol within the sync window,
    /// purging any legacy/non-issuer rows poisoned prior to `<issuerCik>` gating.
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
            if txs.is_empty() {
                let has_rows: bool = conn.query_row(
                    "SELECT EXISTS(
                        SELECT 1 FROM insider_transactions
                        WHERE symbol = ?1 AND filing_date >= ?2
                    )",
                    params![symbol, since_filing_date],
                    |row| row.get(0),
                )?;
                if !has_rows {
                    return Ok(());
                }
            }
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
                         post_tx_shares, rpt_owner_cik, is_amendment,
                         pre_tx_shares, is_plan_flagged, is_footnote_10b5_1, is_tax_withholding)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19,
                            ?20, ?21, ?22, ?23)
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
                        is_amendment = excluded.is_amendment,
                        pre_tx_shares = excluded.pre_tx_shares,
                        is_plan_flagged = excluded.is_plan_flagged,
                        is_footnote_10b5_1 = excluded.is_footnote_10b5_1,
                        is_tax_withholding = excluded.is_tax_withholding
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
                        row.pre_tx_shares,
                        if row.is_plan_flagged { 1_i64 } else { 0_i64 },
                        if row.is_footnote_10b5_1 { 1_i64 } else { 0_i64 },
                        if row.is_tax_withholding { 1_i64 } else { 0_i64 },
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
                       post_tx_shares, rpt_owner_cik, is_amendment,
                       pre_tx_shares, is_plan_flagged, is_footnote_10b5_1, is_tax_withholding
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
                        pre_tx_shares: r.get(19)?,
                        is_plan_flagged: r.get::<_, i64>(20)? != 0,
                        is_footnote_10b5_1: r.get::<_, i64>(21)? != 0,
                        is_tax_withholding: r.get::<_, i64>(22)? != 0,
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

    pub async fn get_insider_sync_meta(
        &self,
        symbol: &str,
    ) -> Result<Option<InsiderSyncMetaRecord>> {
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
}
