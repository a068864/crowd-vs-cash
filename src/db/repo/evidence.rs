use std::collections::BTreeSet;

use chrono::Utc;
use rusqlite::{Connection, Transaction, params};

use crate::db::Db;
use crate::error::Result;

use super::TextEvidenceRecord;

pub(crate) fn upsert_text_evidence_tx(
    tx: &Transaction<'_>,
    items: &[TextEvidenceRecord],
) -> rusqlite::Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    {
        let mut stmt = tx.prepare_cached(
            r"
            INSERT INTO text_evidence (id, symbol, source, published_at, title_or_text, url)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(symbol, id) DO UPDATE SET
                title_or_text = excluded.title_or_text,
                url = COALESCE(excluded.url, text_evidence.url)
            ",
        )?;
        for item in items {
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
    let mut del_stmt = tx.prepare_cached(
        "DELETE FROM text_evidence
         WHERE symbol = ?1
           AND published_at < CASE WHEN source = 'sec_filing' THEN ?2 ELSE ?3 END",
    )?;
    for symbol in symbols {
        del_stmt.execute(params![symbol, filing_cutoff, news_cutoff])?;
    }
    Ok(())
}

pub(crate) fn query_text_evidence_conn(
    conn: &Connection,
    symbol: &str,
    sources: &[&str],
    since_ts: Option<i64>,
    limit: i64,
) -> rusqlite::Result<Vec<TextEvidenceRecord>> {
    if sources.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = vec!["?"; sources.len()].join(", ");
    let since_clause = if since_ts.is_some() {
        "AND published_at >= ? "
    } else {
        ""
    };
    let sql = format!(
        "SELECT id, symbol, source, published_at, title_or_text, url FROM text_evidence WHERE symbol = ? {since_clause}AND source IN ({placeholders}) ORDER BY published_at DESC LIMIT ?"
    );
    let mut dyn_params: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(sources.len() + 3);
    dyn_params.push(&symbol);
    if let Some(ts) = since_ts.as_ref() {
        dyn_params.push(ts);
    }
    for s in sources {
        dyn_params.push(s);
    }
    dyn_params.push(&limit);

    let mut stmt = conn.prepare_cached(&sql)?;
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
}

impl Db {
    pub async fn upsert_text_evidence(&self, items: &[TextEvidenceRecord]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        self.upsert_text_evidence_owned(items.to_vec()).await
    }

    pub(crate) async fn upsert_text_evidence_owned(
        &self,
        items: Vec<TextEvidenceRecord>,
    ) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        self.with_tx(move |tx| upsert_text_evidence_tx(tx, &items))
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
        let owned_sources: Vec<String> = sources
            .iter()
            .map(std::string::ToString::to_string)
            .collect();
        self.with_conn(move |conn| {
            let refs: Vec<&str> = owned_sources.iter().map(String::as_str).collect();
            query_text_evidence_conn(conn, &symbol, &refs, since_ts, limit)
        })
        .await
    }
}
