use rusqlite::{Connection, Transaction, params};

use crate::db::Db;
use crate::error::Result;

use super::{SecAcuteEventKind, SecAcuteEventRecord};

pub(crate) fn upsert_sec_acute_events_tx(
    tx: &Transaction<'_>,
    rows: &[SecAcuteEventRecord],
) -> rusqlite::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let mut stmt = tx.prepare_cached(
        r"
        INSERT INTO sec_acute_events (
            symbol, accession_no, event_kind, form, item_code,
            filing_date, acceptance_datetime, updated_at
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
        ON CONFLICT(symbol, accession_no, event_kind) DO UPDATE SET
            form = excluded.form,
            item_code = excluded.item_code,
            filing_date = excluded.filing_date,
            acceptance_datetime = COALESCE(excluded.acceptance_datetime, sec_acute_events.acceptance_datetime),
            updated_at = excluded.updated_at
        ",
    )?;
    for row in rows {
        stmt.execute(params![
            row.symbol,
            row.accession_no,
            row.event_kind.as_str(),
            row.form,
            row.item_code,
            row.filing_date,
            row.acceptance_datetime,
            row.updated_at,
        ])?;
    }
    Ok(())
}

pub(crate) fn list_sec_acute_events_conn(
    conn: &Connection,
    symbol: &str,
    since_filing_date: &str,
    limit: usize,
) -> rusqlite::Result<Vec<SecAcuteEventRecord>> {
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut stmt = conn.prepare_cached(
        r"
        SELECT symbol, accession_no, event_kind, form, item_code,
               filing_date, acceptance_datetime, updated_at
        FROM sec_acute_events
        WHERE symbol = ?1 AND filing_date >= ?2
        ORDER BY filing_date DESC, event_kind ASC
        LIMIT ?3
        ",
    )?;
    let rows = stmt
        .query_map(params![symbol, since_filing_date, limit], |row| {
            let kind_raw: String = row.get(2)?;
            let event_kind = SecAcuteEventKind::from_db_str(&kind_raw).ok_or_else(|| {
                rusqlite::Error::FromSqlConversionFailure(
                    2,
                    rusqlite::types::Type::Text,
                    format!("unknown sec_acute_events.event_kind '{kind_raw}'").into(),
                )
            })?;
            Ok(SecAcuteEventRecord {
                symbol: row.get(0)?,
                accession_no: row.get(1)?,
                event_kind,
                form: row.get(3)?,
                item_code: row.get(4)?,
                filing_date: row.get(5)?,
                acceptance_datetime: row.get(6)?,
                updated_at: row.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

impl Db {
    pub async fn upsert_sec_acute_events(&self, rows: &[SecAcuteEventRecord]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let rows = rows.to_vec();
        self.with_tx(move |tx| upsert_sec_acute_events_tx(tx, &rows))
            .await
    }

    pub async fn list_sec_acute_events(
        &self,
        symbol: &str,
        since_filing_date: &str,
        limit: usize,
    ) -> Result<Vec<SecAcuteEventRecord>> {
        let symbol = symbol.to_uppercase();
        let since_filing_date = since_filing_date.to_string();
        self.with_conn(move |conn| {
            list_sec_acute_events_conn(conn, &symbol, &since_filing_date, limit)
        })
        .await
    }
}
