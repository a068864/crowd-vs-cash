mod circuit;
mod macro_completeness;
mod macro_sync;
#[cfg(test)]
mod tests;
mod ticker;

use std::collections::HashSet;

use crate::config::DEFAULT_DB_FILENAME;
use crate::db::cache::{cache_stats_conn, quota_list_conn};
use crate::db::repo::{list_degraded_sources_conn, list_watched_tickers_conn};
use crate::error::Result;

use super::{CvcService, SyncStatusReport, normalize_symbol};

pub(crate) use circuit::SourceCircuitBreaker;
pub(crate) use circuit::SourceClass;
pub use macro_sync::MACRO_RELEASES_CACHE_KEY;

pub(super) async fn persist_source_result<T, Fut>(
    source: &str,
    res: Result<T>,
    errors: &mut Vec<crate::error::SourceErrorRecord>,
    persist: impl FnOnce(T) -> Fut,
) where
    Fut: std::future::Future<Output = Result<()>>,
{
    match res {
        Ok(data) => {
            if let Err(e) = persist(data).await {
                errors.push(crate::error::SourceErrorRecord::new(source, e.to_string()));
            }
        }
        Err(e) => errors.push(crate::error::SourceErrorRecord::new(source, e.to_string())),
    }
}

pub(super) fn normalize_unique_symbols(list: Vec<String>) -> Result<Vec<String>> {
    let mut seen = HashSet::new();
    let mut wanted = Vec::new();
    for raw in list {
        let sym = normalize_symbol(&raw)?;
        if seen.insert(sym.clone()) {
            wanted.push(sym);
        }
    }
    Ok(wanted)
}

impl CvcService {
    pub async fn sync_and_status(
        &self,
        symbols: Option<Vec<String>>,
        dry_run: bool,
    ) -> Result<SyncStatusReport> {
        self.sync_and_status_inner(symbols, dry_run, false).await
    }

    pub async fn sync_watchlist(&self, force_refresh: bool) -> Result<SyncStatusReport> {
        self.sync_and_status_inner(None, false, force_refresh).await
    }

    async fn sync_and_status_inner(
        &self,
        symbols: Option<Vec<String>>,
        dry_run: bool,
        force_refresh: bool,
    ) -> Result<SyncStatusReport> {
        let mut errors = Vec::new();
        let synced = if dry_run {
            Vec::new()
        } else {
            self.run_watchlist_sync(symbols, force_refresh, &mut errors)
                .await?
        };

        let (tracked_tickers, (cache_total, cache_active), quota_ledger, degraded_sources) = self
            .db
            .with_conn(|conn| {
                let tickers = list_watched_tickers_conn(conn)?.len();
                let stats = cache_stats_conn(conn)?;
                let quotas = quota_list_conn(conn)?;
                let degraded = list_degraded_sources_conn(conn, None)?;
                Ok((tickers, stats, quotas, degraded))
            })
            .await?;

        Ok(SyncStatusReport {
            db_path: self.config.db_path.file_name().map_or_else(
                || DEFAULT_DB_FILENAME.to_string(),
                |name| name.to_string_lossy().into_owned(),
            ),
            tracked_tickers,
            synced_symbols: synced,
            cache_entries_total: cache_total,
            cache_entries_active: cache_active,
            cache_entries_expired: cache_total.saturating_sub(cache_active),
            has_custom_sec_user_agent: self.config.has_custom_sec_ua,
            has_custom_wiki_user_agent: self.config.has_custom_wiki_ua,
            active_optional_sources: self.config.active_optional_sources(),
            quota_ledger,
            source_errors: errors,
            degraded_sources,
        })
    }
}
