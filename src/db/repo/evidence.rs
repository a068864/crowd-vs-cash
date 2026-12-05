use std::collections::BTreeSet;

use chrono::Utc;
use rusqlite::{OptionalExtension, params};

use crate::db::Db;
use crate::error::Result;

use super::{DossierSnapshotRecord, TextEvidenceRecord};

impl Db {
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
                    INSERT INTO text_evidence (id, symbol, source, published_at, title_or_text, url)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                    ON CONFLICT(symbol, id) DO UPDATE SET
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
                    ])?;
                }
            }
            let now = Utc::now().timestamp();
            let news_cutoff = now - 120 * 86_400;
            let filing_cutoff = now - 180 * 86_400;
            let symbols: BTreeSet<&str> = items.iter().map(|item| item.symbol.as_str()).collect();
            for symbol in symbols {
                tx.execute(
                    "DELETE FROM text_evidence
                     WHERE symbol = ?1
                       AND published_at < CASE WHEN source = 'sec_filing' THEN ?2 ELSE ?3 END",
                    params![symbol, filing_cutoff, news_cutoff],
                )?;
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
        self.query_text_evidence(symbol, sources, None, limit).await
    }

    pub async fn get_text_evidence_since(
        &self,
        symbol: &str,
        sources: &[&str],
        since_ts: i64,
        limit: i64,
    ) -> Result<Vec<TextEvidenceRecord>> {
        self.query_text_evidence(symbol, sources, Some(since_ts), limit)
            .await
    }

    async fn query_text_evidence(
        &self,
        symbol: &str,
        sources: &[&str],
        since_ts: Option<i64>,
        limit: i64,
    ) -> Result<Vec<TextEvidenceRecord>> {
        if sources.is_empty() {
            return Ok(Vec::new());
        }
        let symbol = symbol.to_string();
        let owned_sources: Vec<String> = sources.iter().map(|s| s.to_string()).collect();
        self.with_conn(move |conn| {
            let placeholders = vec!["?"; owned_sources.len()].join(", ");
            let since_clause = if since_ts.is_some() {
                "AND published_at >= ? "
            } else {
                ""
            };
            let sql = format!(
                "SELECT id, symbol, source, published_at, title_or_text, url FROM text_evidence WHERE symbol = ? {since_clause}AND source IN ({placeholders}) ORDER BY published_at DESC LIMIT ?"
            );
            let mut dyn_params: Vec<&dyn rusqlite::ToSql> =
                Vec::with_capacity(owned_sources.len() + 3);
            dyn_params.push(&symbol);
            if let Some(ts) = since_ts.as_ref() {
                dyn_params.push(ts);
            }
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
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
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
