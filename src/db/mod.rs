pub mod cache;
pub mod repo;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::Connection;

use crate::error::{CvcError, Result};

const INITIAL_SCHEMA: &str = include_str!("../../migrations/0001_initial.sql");
const MIGRATION_0002: &str = include_str!("../../migrations/0002_high_precision_monitor.sql");
const MIGRATION_0003: &str = include_str!("../../migrations/0003_filing_diff_index.sql");
const MIGRATION_0004: &str = include_str!("../../migrations/0004_watchlist_separation.sql");
const MIGRATION_0005: &str = include_str!("../../migrations/0005_audit_repairs.sql");
const MIGRATION_0006: &str = include_str!("../../migrations/0006_daily_prices.sql");
const MIGRATION_0007: &str = include_str!("../../migrations/0007_pit_valuation_inputs.sql");
const MIGRATION_0008: &str =
    include_str!("../../migrations/0008_item_203_obligation_principal.sql");
const MIGRATION_0009: &str = include_str!("../../migrations/0009_accounting_pit_integrity.sql");
const MIGRATION_0010: &str = include_str!("../../migrations/0010_bitemporal_xbrl_pit.sql");
const MIGRATION_0011: &str = include_str!("../../migrations/0011_priority_8k_acute_events.sql");

#[derive(Debug, Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

impl Db {
    pub async fn open(path: &Path) -> Result<Self> {
        let path_buf = path.to_path_buf();
        let conn = tokio::task::spawn_blocking(move || -> Result<Connection> {
            if let Some(parent) = path_buf.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)?;
            }
            let conn = Connection::open(&path_buf)?;
            configure_and_migrate(&conn, true)?;
            Ok(conn)
        })
        .await??;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub async fn open_in_memory() -> Result<Self> {
        let conn = tokio::task::spawn_blocking(|| -> Result<Connection> {
            let conn = Connection::open_in_memory()?;
            configure_and_migrate(&conn, false)?;
            Ok(conn)
        })
        .await??;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub async fn with_conn<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let mut guard = conn.lock().map_err(|_| CvcError::LockPoisoned)?;
            f(&mut guard).map_err(CvcError::from)
        })
        .await?
    }

    pub(crate) async fn with_tx<T, F>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&rusqlite::Transaction<'_>) -> rusqlite::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        self.with_conn(move |conn| {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let out = f(&tx)?;
            tx.commit()?;
            Ok(out)
        })
        .await
    }
}

fn configure_and_migrate(conn: &Connection, enable_wal: bool) -> rusqlite::Result<()> {
    conn.busy_timeout(Duration::from_millis(5000))?;
    if enable_wal {
        // Switching a fresh DB to WAL concurrently can return SQLITE_BUSY immediately
        // when two connections try to upgrade from SHARED to EXCLUSIVE at once.
        for attempt in 0..25 {
            match conn.pragma_update(None, "journal_mode", "WAL") {
                Ok(()) => break,
                Err(rusqlite::Error::SqliteFailure(err, _))
                    if err.code == rusqlite::ErrorCode::DatabaseBusy && attempt < 24 =>
                {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(err) => return Err(err),
            }
        }
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "mmap_size", 67_108_864_i64)?;
        conn.pragma_update(None, "journal_size_limit", 67_108_864_i64)?;
    }
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.pragma_update(None, "cache_size", -16_384_i64)?;
    conn.set_prepared_statement_cache_capacity(64);

    apply_migration(conn, 1, INITIAL_SCHEMA)?;
    apply_migration(conn, 2, MIGRATION_0002)?;
    apply_migration(conn, 3, MIGRATION_0003)?;
    apply_migration(conn, 4, MIGRATION_0004)?;
    apply_migration(conn, 5, MIGRATION_0005)?;
    apply_migration(conn, 6, MIGRATION_0006)?;
    apply_migration(conn, 7, MIGRATION_0007)?;
    apply_migration(conn, 8, MIGRATION_0008)?;
    apply_migration(conn, 9, MIGRATION_0009)?;
    apply_migration(conn, 10, MIGRATION_0010)?;
    apply_migration(conn, 11, MIGRATION_0011)?;
    Ok(())
}

fn apply_migration(conn: &Connection, target_version: i64, sql: &str) -> rusqlite::Result<()> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version >= target_version {
        return Ok(());
    }
    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let res = (|| -> rusqlite::Result<()> {
        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version < target_version {
            conn.execute_batch(sql)?;
        }
        Ok(())
    })();
    match res {
        Ok(()) => conn.execute_batch("COMMIT;"),
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}
