use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params};

use crate::db::Db;
use crate::error::Result;

use super::TickerSnapshotRecord;

const SNAPSHOT_SELECT: &str = "SELECT id, symbol, snapshot_date, captured_at, schema_version, active_flags_json, metrics_json, fingerprint FROM ticker_snapshots";

pub(crate) fn upsert_snapshot_conn(
    conn: &Connection,
    snapshot: &TickerSnapshotRecord,
) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare_cached(
        r"
        INSERT INTO ticker_snapshots (
            symbol, snapshot_date, captured_at, schema_version,
            active_flags_json, metrics_json, fingerprint
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
        ON CONFLICT(symbol, snapshot_date) DO UPDATE SET
            captured_at = excluded.captured_at,
            schema_version = excluded.schema_version,
            active_flags_json = excluded.active_flags_json,
            metrics_json = excluded.metrics_json,
            fingerprint = excluded.fingerprint
        ",
    )?;
    stmt.execute(params![
        snapshot.symbol,
        snapshot.snapshot_date,
        snapshot.captured_at,
        snapshot.schema_version,
        snapshot.active_flags_json,
        snapshot.metrics_json,
        snapshot.fingerprint,
    ])?;
    Ok(())
}

pub(crate) fn get_latest_snapshot_conn(
    conn: &Connection,
    symbol: &str,
) -> rusqlite::Result<Option<TickerSnapshotRecord>> {
    let mut stmt = conn.prepare_cached(&format!(
        "{SNAPSHOT_SELECT} WHERE symbol = ?1 ORDER BY snapshot_date DESC LIMIT 1"
    ))?;
    stmt.query_row(params![symbol], row_to_snapshot).optional()
}

pub(crate) fn get_previous_snapshot_conn(
    conn: &Connection,
    symbol: &str,
    before_date: &str,
) -> rusqlite::Result<Option<TickerSnapshotRecord>> {
    let mut stmt = conn.prepare_cached(&format!(
        "{SNAPSHOT_SELECT} WHERE symbol = ?1 AND snapshot_date < ?2 ORDER BY snapshot_date DESC LIMIT 1"
    ))?;
    stmt.query_row(params![symbol, before_date], row_to_snapshot)
        .optional()
}

pub(crate) fn get_snapshot_on_or_before_conn(
    conn: &Connection,
    symbol: &str,
    target_date: &str,
) -> rusqlite::Result<Option<TickerSnapshotRecord>> {
    let mut stmt = conn.prepare_cached(&format!(
        "{SNAPSHOT_SELECT} WHERE symbol = ?1 AND snapshot_date <= ?2 ORDER BY snapshot_date DESC LIMIT 1"
    ))?;
    stmt.query_row(params![symbol, target_date], row_to_snapshot)
        .optional()
}

/// Loads up to the two most recent snapshots per symbol in one pass for `since=last` watchlist diffs.
pub(crate) fn get_all_latest_two_snapshots_conn(
    conn: &Connection,
) -> rusqlite::Result<HashMap<String, (TickerSnapshotRecord, Option<TickerSnapshotRecord>)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, symbol, snapshot_date, captured_at, schema_version, active_flags_json, metrics_json, fingerprint
         FROM (
             SELECT id, symbol, snapshot_date, captured_at, schema_version, active_flags_json, metrics_json, fingerprint,
                    ROW_NUMBER() OVER (PARTITION BY symbol ORDER BY snapshot_date DESC) AS rn
             FROM ticker_snapshots
         )
         WHERE rn <= 2
         ORDER BY symbol ASC, snapshot_date DESC",
    )?;
    let mut rows = stmt.query([])?;
    let mut out: HashMap<String, (TickerSnapshotRecord, Option<TickerSnapshotRecord>)> =
        HashMap::new();
    while let Some(row) = rows.next()? {
        let rec = row_to_snapshot(row)?;
        match out.get_mut(&rec.symbol) {
            None => {
                out.insert(rec.symbol.clone(), (rec, None));
            }
            Some((_, prev)) if prev.is_none() => {
                *prev = Some(rec);
            }
            Some(_) => {}
        }
    }
    Ok(out)
}

impl Db {
    pub async fn upsert_snapshot(&self, snapshot: &TickerSnapshotRecord) -> Result<()> {
        let snapshot = snapshot.clone();
        self.with_conn(move |conn| upsert_snapshot_conn(conn, &snapshot))
            .await
    }

    pub async fn get_latest_snapshot(&self, symbol: &str) -> Result<Option<TickerSnapshotRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| get_latest_snapshot_conn(conn, &symbol))
            .await
    }

    pub async fn get_previous_snapshot(
        &self,
        symbol: &str,
        before_date: &str,
    ) -> Result<Option<TickerSnapshotRecord>> {
        let symbol = symbol.to_string();
        let before_date = before_date.to_string();
        self.with_conn(move |conn| get_previous_snapshot_conn(conn, &symbol, &before_date))
            .await
    }

    pub async fn get_snapshot_on_or_before(
        &self,
        symbol: &str,
        target_date: &str,
    ) -> Result<Option<TickerSnapshotRecord>> {
        let symbol = symbol.to_string();
        let target_date = target_date.to_string();
        self.with_conn(move |conn| get_snapshot_on_or_before_conn(conn, &symbol, &target_date))
            .await
    }
}

fn row_to_snapshot(row: &rusqlite::Row<'_>) -> rusqlite::Result<TickerSnapshotRecord> {
    Ok(TickerSnapshotRecord {
        id: row.get(0)?,
        symbol: row.get(1)?,
        snapshot_date: row.get(2)?,
        captured_at: row.get(3)?,
        schema_version: row.get(4)?,
        active_flags_json: row.get(5)?,
        metrics_json: row.get(6)?,
        fingerprint: row.get(7)?,
    })
}
