use rusqlite::{Connection, params};

use crate::service::{DegradedSource, SourceFailureKind};

pub(crate) fn record_source_success_conn(
    conn: &Connection,
    scope: &str,
    source_name: &str,
    now_utc: &str,
) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare_cached(
        "INSERT INTO source_sync_health (
             scope, source_name, last_good_sync_utc, last_failure_utc, failure_kind, failure_detail
         ) VALUES (?1, ?2, ?3, NULL, NULL, NULL)
         ON CONFLICT(scope, source_name) DO UPDATE SET
             last_good_sync_utc = excluded.last_good_sync_utc,
             last_failure_utc = NULL,
             failure_kind = NULL,
             failure_detail = NULL",
    )?;
    stmt.execute(params![scope, source_name, now_utc])?;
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
    let mut stmt = conn.prepare_cached(
        "INSERT INTO source_sync_health (
             scope, source_name, last_good_sync_utc, last_failure_utc, failure_kind, failure_detail
         ) VALUES (?1, ?2, NULL, ?3, ?4, ?5)
         ON CONFLICT(scope, source_name) DO UPDATE SET
             last_failure_utc = excluded.last_failure_utc,
             failure_kind = excluded.failure_kind,
             failure_detail = excluded.failure_detail",
    )?;
    stmt.execute(params![
        scope,
        source_name,
        now_utc,
        failure_kind,
        truncated_detail,
    ])?;
    Ok(())
}

fn collect_deduped_degraded(mut q: rusqlite::Rows<'_>) -> rusqlite::Result<Vec<DegradedSource>> {
    let mut seen = std::collections::BTreeSet::new();
    let mut deduped = Vec::new();
    while let Some(r) = q.next()? {
        let source_name: String = r.get(0)?;
        if seen.insert(source_name.clone()) {
            let last_good_sync_utc: Option<String> = r.get(1)?;
            deduped.push(DegradedSource {
                source_name,
                last_good_sync_utc,
                failure_kind: r.get(2)?,
            });
        }
    }
    deduped.sort_by(|a, b| a.source_name.cmp(&b.source_name));
    Ok(deduped)
}

pub(crate) fn list_degraded_sources_conn(
    conn: &Connection,
    scope: Option<&str>,
) -> rusqlite::Result<Vec<DegradedSource>> {
    match scope {
        Some(sc) => {
            let mut stmt = conn.prepare_cached(
                "WITH ranked AS (
                     SELECT source_name, last_good_sync_utc, failure_kind,
                            ROW_NUMBER() OVER (
                                PARTITION BY source_name
                                ORDER BY COALESCE(last_failure_utc, last_good_sync_utc, '') DESC,
                                         CASE WHEN scope = ?1 THEN 0 ELSE 1 END
                            ) AS rn
                     FROM source_sync_health
                     WHERE scope = ?1 OR scope = '__MARKET__'
                 )
                 SELECT source_name, last_good_sync_utc, failure_kind
                 FROM ranked
                 WHERE rn = 1 AND failure_kind IS NOT NULL
                 ORDER BY source_name ASC",
            )?;
            let q = stmt.query(params![sc])?;
            collect_deduped_degraded(q)
        }
        None => {
            let mut stmt = conn.prepare_cached(
                "WITH ranked AS (
                     SELECT source_name, last_good_sync_utc, failure_kind,
                            ROW_NUMBER() OVER (
                                PARTITION BY source_name
                                ORDER BY COALESCE(last_failure_utc, last_good_sync_utc, '') DESC,
                                         failure_kind IS NULL ASC
                            ) AS rn
                     FROM source_sync_health
                 )
                 SELECT source_name, last_good_sync_utc, failure_kind
                 FROM ranked
                 WHERE rn = 1 AND failure_kind IS NOT NULL
                 ORDER BY source_name ASC",
            )?;
            let q = stmt.query([])?;
            collect_deduped_degraded(q)
        }
    }
}

pub(crate) fn list_macro_degraded_sources_conn(
    conn: &Connection,
) -> rusqlite::Result<Vec<DegradedSource>> {
    let mut stmt = conn.prepare_cached(
        "WITH ranked AS (
             SELECT source_name, last_good_sync_utc, failure_kind,
                    ROW_NUMBER() OVER (
                        PARTITION BY source_name
                        ORDER BY COALESCE(last_failure_utc, last_good_sync_utc, '') DESC,
                                 failure_kind IS NULL ASC
                    ) AS rn
             FROM source_sync_health
             WHERE scope = '__MACRO__' OR scope LIKE '__MACRO__:%'
                OR source_name IN ('fred', 'treasury', 'cftc_cot', 'cftc_detailed')
         )
         SELECT source_name, last_good_sync_utc, failure_kind
         FROM ranked
         WHERE rn = 1 AND failure_kind IS NOT NULL
         ORDER BY source_name ASC",
    )?;
    let q = stmt.query([])?;
    collect_deduped_degraded(q)
}
