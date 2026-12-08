use chrono::Utc;
use rusqlite::{OptionalExtension, params};

use crate::db::Db;
use crate::error::Result;

use super::{
    CftcCotRecord, EventLinkRecord, MacroSeriesObservationRecord, PredictionSnapshotRecord,
};

impl Db {
    pub async fn upsert_event_link(
        &self,
        symbol: &str,
        venue: &str,
        external_id: &str,
        title: &str,
        relation: &str,
        url: Option<&str>,
    ) -> Result<EventLinkRecord> {
        let symbol = symbol.to_string();
        let venue = venue.to_string();
        let external_id = external_id.to_string();
        let title = title.to_string();
        let relation = relation.to_string();
        let url = url.map(str::to_string);
        self.with_conn(move |conn| {
            conn.execute(
                r#"
                INSERT INTO ticker_event_links (symbol, venue, external_id, title, relation, url, active)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1)
                ON CONFLICT(symbol, venue, external_id) DO UPDATE SET
                    title = excluded.title,
                    relation = excluded.relation,
                    url = COALESCE(excluded.url, ticker_event_links.url),
                    active = 1
                "#,
                params![symbol, venue, external_id, title, relation, url],
            )?;
            conn.query_row(
                "SELECT id, symbol, venue, external_id, title, relation, url, active FROM ticker_event_links WHERE symbol = ?1 AND venue = ?2 AND external_id = ?3",
                params![symbol, venue, external_id],
                row_to_event_link,
            )
        })
        .await
    }

    pub async fn deactivate_event_link(
        &self,
        symbol: &str,
        external_id: &str,
    ) -> Result<Option<EventLinkRecord>> {
        let symbol = symbol.to_string();
        let external_id = external_id.to_string();
        self.with_conn(move |conn| {
            let record = conn
                .query_row(
                    "SELECT id, symbol, venue, external_id, title, relation, url, active FROM ticker_event_links WHERE symbol = ?1 AND external_id = ?2 AND active = 1",
                    params![symbol, external_id],
                    row_to_event_link,
                )
                .optional()?;
            if record.is_some() {
                conn.execute(
                    "UPDATE ticker_event_links SET active = 0 WHERE symbol = ?1 AND external_id = ?2 AND active = 1",
                    params![symbol, external_id],
                )?;
            }
            Ok(record)
        })
        .await
    }

    pub async fn list_event_links(&self, symbol: &str) -> Result<Vec<EventLinkRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT id, symbol, venue, external_id, title, relation, url, active FROM ticker_event_links WHERE symbol = ?1 AND active = 1 ORDER BY id ASC",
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
            let tx = conn.transaction()?;
            tx.execute(
                r#"
                INSERT INTO prediction_snapshots (link_id, captured_at, yes_prob, volume_usd, spread)
                VALUES (?1, ?2, ?3, ?4, ?5)
                "#,
                params![link_id, captured_at, yes_prob, volume_usd, spread],
            )?;
            tx.execute(
                "DELETE FROM prediction_snapshots WHERE link_id = ?1 AND captured_at < ?2",
                params![link_id, Utc::now().timestamp() - 30 * 86_400],
            )?;
            tx.commit()?;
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
                        (contract_code, report_date, market_name, open_interest, noncomm_long, noncomm_short, noncomm_net, comm_long, comm_short, report_type, fast_money_long, fast_money_short, fast_money_net, slow_money_long, slow_money_short, slow_money_net, updated_at)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
                    ON CONFLICT(contract_code, report_date) DO UPDATE SET
                        market_name = excluded.market_name,
                        open_interest = excluded.open_interest,
                        noncomm_long = excluded.noncomm_long,
                        noncomm_short = excluded.noncomm_short,
                        noncomm_net = excluded.noncomm_net,
                        comm_long = COALESCE(excluded.comm_long, cftc_cot_reports.comm_long),
                        comm_short = COALESCE(excluded.comm_short, cftc_cot_reports.comm_short),
                        report_type = COALESCE(excluded.report_type, cftc_cot_reports.report_type),
                        fast_money_long = COALESCE(excluded.fast_money_long, cftc_cot_reports.fast_money_long),
                        fast_money_short = COALESCE(excluded.fast_money_short, cftc_cot_reports.fast_money_short),
                        fast_money_net = COALESCE(excluded.fast_money_net, cftc_cot_reports.fast_money_net),
                        slow_money_long = COALESCE(excluded.slow_money_long, cftc_cot_reports.slow_money_long),
                        slow_money_short = COALESCE(excluded.slow_money_short, cftc_cot_reports.slow_money_short),
                        slow_money_net = COALESCE(excluded.slow_money_net, cftc_cot_reports.slow_money_net),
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
                        row.report_type,
                        row.fast_money_long,
                        row.fast_money_short,
                        row.fast_money_net,
                        row.slow_money_long,
                        row.slow_money_short,
                        row.slow_money_net,
                        row.updated_at,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn upsert_macro_series_observations(
        &self,
        rows: &[MacroSeriesObservationRecord],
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
                    INSERT INTO macro_series_observations
                        (series_id, observation_date, value, fetched_at)
                    VALUES (?1, ?2, ?3, ?4)
                    ON CONFLICT(series_id, observation_date) DO UPDATE SET
                        value = excluded.value,
                        fetched_at = excluded.fetched_at
                    "#,
                )?;
                for row in &rows {
                    stmt.execute(params![
                        row.series_id,
                        row.observation_date,
                        row.value,
                        row.fetched_at,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_macro_series_observations(
        &self,
        series_id: &str,
        since_date: &str,
    ) -> Result<Vec<MacroSeriesObservationRecord>> {
        let series_id = series_id.to_string();
        let since_date = since_date.to_string();
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT series_id, observation_date, value, fetched_at
                FROM macro_series_observations
                WHERE series_id = ?1 AND observation_date >= ?2
                ORDER BY observation_date ASC
                "#,
            )?;
            let rows = stmt
                .query_map(params![series_id, since_date], |r| {
                    Ok(MacroSeriesObservationRecord {
                        series_id: r.get(0)?,
                        observation_date: r.get(1)?,
                        value: r.get(2)?,
                        fetched_at: r.get(3)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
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
                       noncomm_short, noncomm_net, comm_long, comm_short, report_type,
                       fast_money_long, fast_money_short, fast_money_net,
                       slow_money_long, slow_money_short, slow_money_net, updated_at
                FROM (
                    SELECT contract_code, report_date, market_name, open_interest, noncomm_long,
                           noncomm_short, noncomm_net, comm_long, comm_short, report_type,
                           fast_money_long, fast_money_short, fast_money_net,
                           slow_money_long, slow_money_short, slow_money_net, updated_at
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
                        report_type: r.get(9)?,
                        fast_money_long: r.get(10)?,
                        fast_money_short: r.get(11)?,
                        fast_money_net: r.get(12)?,
                        slow_money_long: r.get(13)?,
                        slow_money_short: r.get(14)?,
                        slow_money_net: r.get(15)?,
                        updated_at: r.get(16)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }
}

fn row_to_event_link(r: &rusqlite::Row<'_>) -> rusqlite::Result<EventLinkRecord> {
    Ok(EventLinkRecord {
        id: r.get(0)?,
        symbol: r.get(1)?,
        venue: r.get(2)?,
        external_id: r.get(3)?,
        title: r.get(4)?,
        relation: r.get(5)?,
        url: r.get(6)?,
        active: r.get::<_, i64>(7)? != 0,
    })
}
