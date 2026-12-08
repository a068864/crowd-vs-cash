use rusqlite::{OptionalExtension, params};

use crate::db::Db;
use crate::error::Result;

use super::TickerSnapshotRecord;

impl Db {
    pub async fn upsert_snapshot(&self, snapshot: &TickerSnapshotRecord) -> Result<()> {
        let snapshot = snapshot.clone();
        self.with_conn(move |conn| {
            conn.execute(
                r#"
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
                "#,
                params![
                    snapshot.symbol,
                    snapshot.snapshot_date,
                    snapshot.captured_at,
                    snapshot.schema_version,
                    snapshot.active_flags_json,
                    snapshot.metrics_json,
                    snapshot.fingerprint,
                ],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn get_latest_snapshot(&self, symbol: &str) -> Result<Option<TickerSnapshotRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            conn.query_row(
                &snapshot_query("WHERE symbol = ?1 ORDER BY snapshot_date DESC LIMIT 1"),
                params![symbol],
                row_to_snapshot,
            )
            .optional()
        })
        .await
    }

    pub async fn get_previous_snapshot(
        &self,
        symbol: &str,
        before_date: &str,
    ) -> Result<Option<TickerSnapshotRecord>> {
        let symbol = symbol.to_string();
        let before_date = before_date.to_string();
        self.with_conn(move |conn| {
            conn.query_row(
                &snapshot_query(
                    "WHERE symbol = ?1 AND snapshot_date < ?2 ORDER BY snapshot_date DESC LIMIT 1",
                ),
                params![symbol, before_date],
                row_to_snapshot,
            )
            .optional()
        })
        .await
    }

    pub async fn get_snapshot_on_or_before(
        &self,
        symbol: &str,
        target_date: &str,
    ) -> Result<Option<TickerSnapshotRecord>> {
        let symbol = symbol.to_string();
        let target_date = target_date.to_string();
        self.with_conn(move |conn| {
            conn.query_row(
                &snapshot_query(
                    "WHERE symbol = ?1 AND snapshot_date <= ?2 ORDER BY snapshot_date DESC LIMIT 1",
                ),
                params![symbol, target_date],
                row_to_snapshot,
            )
            .optional()
        })
        .await
    }
}

fn snapshot_query(predicate: &str) -> String {
    format!(
        "SELECT id, symbol, snapshot_date, captured_at, schema_version, \
         active_flags_json, metrics_json, fingerprint FROM ticker_snapshots {predicate}"
    )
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
