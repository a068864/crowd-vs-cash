use rusqlite::{Connection, params};

use crate::error::Result;
use crate::service::{DegradedSource, SourceFailureKind};

pub(crate) fn record_source_success_conn(
    conn: &Connection,
    scope: &str,
    source_name: &str,
    now_utc: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO source_sync_health (
             scope, source_name, last_good_sync_utc, last_failure_utc, failure_kind, failure_detail
         ) VALUES (?1, ?2, ?3, NULL, NULL, NULL)
         ON CONFLICT(scope, source_name) DO UPDATE SET
             last_good_sync_utc = excluded.last_good_sync_utc,
             last_failure_utc = NULL,
             failure_kind = NULL,
             failure_detail = NULL",
        params![scope, source_name, now_utc],
    )?;
    Ok(())
}

pub(crate) fn record_source_failure_conn(
    conn: &Connection,
    scope: &str,
    source_name: &str,
    failure_kind: SourceFailureKind,
    detail: &str,
    now_utc: &str,
) -> rusqlite::Result<()> {
    let truncated_detail: String = detail.chars().take(500).collect();
    conn.execute(
        "INSERT INTO source_sync_health (
             scope, source_name, last_good_sync_utc, last_failure_utc, failure_kind, failure_detail
         ) VALUES (?1, ?2, NULL, ?3, ?4, ?5)
         ON CONFLICT(scope, source_name) DO UPDATE SET
             last_failure_utc = excluded.last_failure_utc,
             failure_kind = excluded.failure_kind,
             failure_detail = excluded.failure_detail",
        params![
            scope,
            source_name,
            now_utc,
            failure_kind.as_str(),
            truncated_detail,
        ],
    )?;
    Ok(())
}

pub(crate) fn list_degraded_sources_conn(
    conn: &Connection,
    scope: Option<&str>,
) -> rusqlite::Result<Vec<DegradedSource>> {
    let mut rows = Vec::new();
    match scope {
        Some(sc) => {
            let mut stmt = conn.prepare(
                "SELECT source_name, last_good_sync_utc, failure_kind
                 FROM source_sync_health
                 WHERE failure_kind IS NOT NULL
                   AND (scope = ?1 OR scope = '__MARKET__')
                 ORDER BY CASE WHEN scope = ?1 THEN 0 ELSE 1 END, last_failure_utc DESC, source_name ASC",
            )?;
            let mut q = stmt.query(params![sc])?;
            while let Some(r) = q.next()? {
                let name: String = r.get(0)?;
                let last_good: Option<String> = r.get(1)?;
                let kind_raw: String = r.get(2)?;
                rows.push(DegradedSource {
                    source_name: name,
                    last_good_sync_utc: last_good,
                    failure_kind: SourceFailureKind::from_str_code(&kind_raw),
                });
            }
        }
        None => {
            let mut stmt = conn.prepare(
                "SELECT source_name, last_good_sync_utc, failure_kind
                 FROM source_sync_health
                 WHERE failure_kind IS NOT NULL
                 ORDER BY last_failure_utc DESC, source_name ASC",
            )?;
            let mut q = stmt.query([])?;
            while let Some(r) = q.next()? {
                let name: String = r.get(0)?;
                let last_good: Option<String> = r.get(1)?;
                let kind_raw: String = r.get(2)?;
                rows.push(DegradedSource {
                    source_name: name,
                    last_good_sync_utc: last_good,
                    failure_kind: SourceFailureKind::from_str_code(&kind_raw),
                });
            }
        }
    }

    let mut seen = std::collections::BTreeSet::new();
    let mut deduped = Vec::new();
    for item in rows {
        if seen.insert(item.source_name.clone()) {
            deduped.push(item);
        }
    }
    deduped.sort_by(|a, b| a.source_name.cmp(&b.source_name));
    Ok(deduped)
}

pub(crate) fn list_degraded_sources_for_all_symbols_conn(
    conn: &Connection,
) -> rusqlite::Result<Vec<(String, DegradedSource)>> {
    let mut stmt = conn.prepare(
        "SELECT scope, source_name, last_good_sync_utc, failure_kind
         FROM source_sync_health
         WHERE failure_kind IS NOT NULL
         ORDER BY scope ASC, source_name ASC",
    )?;
    let mut q = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(r) = q.next()? {
        let scope: String = r.get(0)?;
        let source_name: String = r.get(1)?;
        let last_good_sync_utc: Option<String> = r.get(2)?;
        let kind_raw: String = r.get(3)?;
        out.push((
            scope,
            DegradedSource {
                source_name,
                last_good_sync_utc,
                failure_kind: SourceFailureKind::from_str_code(&kind_raw),
            },
        ));
    }
    Ok(out)
}

#[allow(dead_code)]
pub(crate) async fn record_source_success(
    db: &crate::db::Db,
    scope: String,
    source_name: String,
    now_utc: String,
) -> Result<()> {
    db.with_conn(move |conn| record_source_success_conn(conn, &scope, &source_name, &now_utc))
        .await
}

#[allow(dead_code)]
pub(crate) async fn record_source_failure(
    db: &crate::db::Db,
    scope: String,
    source_name: String,
    failure_kind: SourceFailureKind,
    detail: String,
    now_utc: String,
) -> Result<()> {
    db.with_conn(move |conn| {
        record_source_failure_conn(conn, &scope, &source_name, failure_kind, &detail, &now_utc)
    })
    .await
}
