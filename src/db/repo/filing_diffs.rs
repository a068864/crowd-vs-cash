use std::collections::BTreeSet;

use rusqlite::{Connection, Transaction, params};

use crate::db::Db;
use crate::error::Result;

use super::FilingTextDiffRecord;

pub(crate) fn upsert_filing_text_diffs_tx(
    tx: &Transaction<'_>,
    rows: &[FilingTextDiffRecord],
) -> rusqlite::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let keys: BTreeSet<(&str, &str, &str)> = rows
        .iter()
        .map(|r| (r.symbol.as_str(), r.form.as_str(), r.accession_no.as_str()))
        .collect();
    {
        let mut del_stmt = tx.prepare_cached(
            "DELETE FROM edgar_filing_text_diffs WHERE symbol = ?1 AND form = ?2 AND accession_no = ?3",
        )?;
        for (symbol, form, accession_no) in keys {
            del_stmt.execute(params![symbol, form, accession_no])?;
        }
    }
    let mut stmt = tx.prepare_cached(
        r"
        INSERT INTO edgar_filing_text_diffs (
            symbol, form, period_key, item_code, accession_no, prev_accession,
            filing_date, added_paragraphs, removed_paragraphs, jaccard_churn,
            risk_keywords, excerpt, extraction_confidence, provenance_json,
            modal_hardening_count, priority_score, thesis_drift_excerpt, updated_at
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
        ON CONFLICT(symbol, form, period_key, item_code) DO UPDATE SET
            accession_no = excluded.accession_no,
            prev_accession = excluded.prev_accession,
            filing_date = excluded.filing_date,
            added_paragraphs = excluded.added_paragraphs,
            removed_paragraphs = excluded.removed_paragraphs,
            jaccard_churn = excluded.jaccard_churn,
            risk_keywords = excluded.risk_keywords,
            excerpt = excluded.excerpt,
            extraction_confidence = excluded.extraction_confidence,
            provenance_json = excluded.provenance_json,
            modal_hardening_count = excluded.modal_hardening_count,
            priority_score = excluded.priority_score,
            thesis_drift_excerpt = excluded.thesis_drift_excerpt,
            updated_at = excluded.updated_at
        ",
    )?;
    for r in rows {
        stmt.execute(params![
            r.symbol,
            r.form,
            r.period_key,
            r.item_code,
            r.accession_no,
            r.prev_accession,
            r.filing_date,
            r.added_paragraphs,
            r.removed_paragraphs,
            r.jaccard_churn,
            r.risk_keywords,
            r.excerpt,
            r.extraction_confidence,
            r.provenance_json,
            r.modal_hardening_count,
            r.priority_score,
            r.thesis_drift_excerpt,
            r.updated_at,
        ])?;
    }
    Ok(())
}

pub(crate) fn list_filing_text_diffs_conn(
    conn: &Connection,
    symbol: &str,
    limit: usize,
) -> rusqlite::Result<Vec<FilingTextDiffRecord>> {
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut stmt = conn.prepare_cached(
        r"
        WITH ranked AS (
            SELECT symbol, form, period_key, item_code, accession_no, prev_accession,
                   filing_date, added_paragraphs, removed_paragraphs, jaccard_churn,
                   risk_keywords, excerpt, extraction_confidence, provenance_json,
                   modal_hardening_count, priority_score, thesis_drift_excerpt, updated_at,
                   DENSE_RANK() OVER (
                       PARTITION BY form
                       ORDER BY filing_date DESC, accession_no DESC
                   ) AS form_rank
            FROM edgar_filing_text_diffs
            WHERE symbol = ?1
        ),
        selected AS (
            SELECT symbol, form, period_key, item_code, accession_no, prev_accession,
                   filing_date, added_paragraphs, removed_paragraphs, jaccard_churn,
                   risk_keywords, excerpt, extraction_confidence, provenance_json,
                   modal_hardening_count, priority_score, thesis_drift_excerpt, updated_at
            FROM ranked
            ORDER BY CASE WHEN form_rank = 1 THEN 0 ELSE 1 END,
                     filing_date DESC, priority_score DESC, form ASC, item_code ASC
            LIMIT ?2
        )
        SELECT symbol, form, period_key, item_code, accession_no, prev_accession,
               filing_date, added_paragraphs, removed_paragraphs, jaccard_churn,
               risk_keywords, excerpt, extraction_confidence, provenance_json,
               modal_hardening_count, priority_score, thesis_drift_excerpt, updated_at
        FROM selected
        ORDER BY filing_date DESC, priority_score DESC, form ASC, item_code ASC
        ",
    )?;
    let rows = stmt
        .query_map(params![symbol, limit], |row| {
            Ok(FilingTextDiffRecord {
                symbol: row.get(0)?,
                form: row.get(1)?,
                period_key: row.get(2)?,
                item_code: row.get(3)?,
                accession_no: row.get(4)?,
                prev_accession: row.get(5)?,
                filing_date: row.get(6)?,
                added_paragraphs: row.get(7)?,
                removed_paragraphs: row.get(8)?,
                jaccard_churn: row.get(9)?,
                risk_keywords: row.get(10)?,
                excerpt: row.get(11)?,
                extraction_confidence: row.get(12)?,
                provenance_json: row.get(13)?,
                modal_hardening_count: row.get(14)?,
                priority_score: row.get(15)?,
                thesis_drift_excerpt: row.get(16)?,
                updated_at: row.get(17)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

impl Db {
    pub async fn upsert_filing_text_diffs(&self, rows: &[FilingTextDiffRecord]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        self.upsert_filing_text_diffs_owned(rows.to_vec()).await
    }

    pub(crate) async fn upsert_filing_text_diffs_owned(
        &self,
        rows: Vec<FilingTextDiffRecord>,
    ) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        self.with_tx(move |tx| upsert_filing_text_diffs_tx(tx, &rows))
            .await
    }

    /// Newest diff rows for a symbol, any form, ordered by filing date desc.
    pub async fn list_filing_text_diffs(
        &self,
        symbol: &str,
        limit: usize,
    ) -> Result<Vec<FilingTextDiffRecord>> {
        let symbol = symbol.to_uppercase();
        self.with_conn(move |conn| list_filing_text_diffs_conn(conn, &symbol, limit))
            .await
    }
}
