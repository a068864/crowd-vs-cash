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
            filing_date, acceptance_datetime,
            seller_cik, seller_name, seller_relationship,
            planned_shares, planned_value_usd, approx_sale_date,
            plan_10b5_1_adoption_date, is_10b5_1, xml_parsed,
            obligation_principal_usd, obligation_distress_indicator,
            updated_at
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
        ON CONFLICT(symbol, accession_no, event_kind) DO UPDATE SET
            form = excluded.form,
            item_code = excluded.item_code,
            filing_date = excluded.filing_date,
            acceptance_datetime = COALESCE(excluded.acceptance_datetime, sec_acute_events.acceptance_datetime),
            seller_cik = CASE WHEN excluded.xml_parsed = 1 THEN excluded.seller_cik ELSE sec_acute_events.seller_cik END,
            seller_name = CASE WHEN excluded.xml_parsed = 1 THEN excluded.seller_name ELSE sec_acute_events.seller_name END,
            seller_relationship = CASE WHEN excluded.xml_parsed = 1 THEN excluded.seller_relationship ELSE sec_acute_events.seller_relationship END,
            planned_shares = CASE WHEN excluded.xml_parsed = 1 THEN excluded.planned_shares ELSE sec_acute_events.planned_shares END,
            planned_value_usd = CASE WHEN excluded.xml_parsed = 1 THEN excluded.planned_value_usd ELSE sec_acute_events.planned_value_usd END,
            approx_sale_date = CASE WHEN excluded.xml_parsed = 1 THEN excluded.approx_sale_date ELSE sec_acute_events.approx_sale_date END,
            plan_10b5_1_adoption_date = CASE WHEN excluded.xml_parsed = 1 THEN excluded.plan_10b5_1_adoption_date ELSE sec_acute_events.plan_10b5_1_adoption_date END,
            is_10b5_1 = CASE WHEN excluded.xml_parsed = 1 THEN excluded.is_10b5_1 ELSE sec_acute_events.is_10b5_1 END,
            xml_parsed = MAX(sec_acute_events.xml_parsed, excluded.xml_parsed),
            obligation_principal_usd = COALESCE(excluded.obligation_principal_usd, sec_acute_events.obligation_principal_usd),
            obligation_distress_indicator = COALESCE(excluded.obligation_distress_indicator, sec_acute_events.obligation_distress_indicator),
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
            row.seller_cik,
            row.seller_name,
            row.seller_relationship,
            row.planned_shares,
            row.planned_value_usd,
            row.approx_sale_date,
            row.plan_10b5_1_adoption_date,
            row.is_10b5_1.map(i64::from),
            i64::from(row.xml_parsed),
            row.obligation_principal_usd,
            row.obligation_distress_indicator.map(i64::from),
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
               filing_date, acceptance_datetime,
               seller_cik, seller_name, seller_relationship,
               planned_shares, planned_value_usd, approx_sale_date,
               plan_10b5_1_adoption_date, is_10b5_1, xml_parsed,
               obligation_principal_usd, obligation_distress_indicator,
               updated_at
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
            let is_10b5_1_raw: Option<i64> = row.get(14)?;
            let distress_raw: Option<i64> = row.get(17)?;
            Ok(SecAcuteEventRecord {
                symbol: row.get(0)?,
                accession_no: row.get(1)?,
                event_kind,
                form: row.get(3)?,
                item_code: row.get(4)?,
                filing_date: row.get(5)?,
                acceptance_datetime: row.get(6)?,
                seller_cik: row.get(7)?,
                seller_name: row.get(8)?,
                seller_relationship: row.get(9)?,
                planned_shares: row.get(10)?,
                planned_value_usd: row.get(11)?,
                approx_sale_date: row.get(12)?,
                plan_10b5_1_adoption_date: row.get(13)?,
                is_10b5_1: is_10b5_1_raw.map(|v| v != 0),
                xml_parsed: row.get::<_, i64>(15)? != 0,
                obligation_principal_usd: row.get(16)?,
                obligation_distress_indicator: distress_raw.map(|v| v != 0),
                updated_at: row.get(18)?,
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
