pub mod cache;
pub mod repo;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::Connection;

use crate::error::{CvcError, Result};

const MIGRATION_0001: &str = include_str!("../../migrations/0001_initial.sql");
const MIGRATION_0002: &str = include_str!("../../migrations/0002_text_evidence_symbol_key.sql");
const MIGRATION_0003: &str = include_str!("../../migrations/0003_performance_indexes.sql");
const MIGRATION_0004: &str = include_str!("../../migrations/0004_event_link_urls.sql");
const MIGRATION_0005: &str = include_str!("../../migrations/0005_macro_series_observations.sql");
const MIGRATION_0006: &str = include_str!("../../migrations/0006_macro_upgrade.sql");
const MIGRATION_0007: &str = include_str!("../../migrations/0007_sync_indexes.sql");
const MIGRATION_0008: &str = include_str!("../../migrations/0008_ticker_snapshots.sql");
const MIGRATION_0009: &str = include_str!("../../migrations/0009_fundamentals_forensics.sql");
const MIGRATION_0010: &str = include_str!("../../migrations/0010_ev_components_equity_p_fcf.sql");
const MIGRATION_0011: &str = include_str!("../../migrations/0011_insider_symbol_pk.sql");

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
        .await
        .map_err(|e| CvcError::Join(e.to_string()))??;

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
        .await
        .map_err(|e| CvcError::Join(e.to_string()))??;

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
        .await
        .map_err(|e| CvcError::Join(e.to_string()))?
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
    }
    conn.pragma_update(None, "foreign_keys", "ON")?;

    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version < 11 {
        conn.execute_batch("BEGIN IMMEDIATE;")?;
        let res = (|| -> rusqlite::Result<()> {
            let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
            if version < 1 {
                conn.execute_batch(MIGRATION_0001)?;
                conn.pragma_update(None, "user_version", 1_i64)?;
            }
            if version < 2 {
                conn.execute_batch(MIGRATION_0002)?;
            }
            if version < 3 {
                conn.execute_batch(MIGRATION_0003)?;
            }
            if version < 4 {
                conn.execute_batch(MIGRATION_0004)?;
            }
            if version < 5 {
                conn.execute_batch(MIGRATION_0005)?;
            }
            if version < 6 {
                conn.execute_batch(MIGRATION_0006)?;
            }
            if version < 7 {
                conn.execute_batch(MIGRATION_0007)?;
            }
            if version < 8 {
                conn.execute_batch(MIGRATION_0008)?;
            }
            if version < 9 {
                conn.execute_batch(MIGRATION_0009)?;
            }
            if version < 10 {
                conn.execute_batch(MIGRATION_0010)?;
            }
            if version < 11 {
                conn.execute_batch(MIGRATION_0011)?;
            }
            Ok(())
        })();
        match res {
            Ok(()) => conn.execute_batch("COMMIT;")?,
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(err);
            }
        }
    }
    Ok(())
}
