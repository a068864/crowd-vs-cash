mod dossier;
mod markets;
mod models;
mod sync;

use std::sync::Arc;

use chrono::Utc;

use crate::config::AppConfig;
use crate::db::Db;
use crate::db::repo::{TickerRecord, clear_wiki_history_tx, upsert_ticker_conn};
use crate::error::{CvcError, Result};
use sync::SourceCircuitBreaker;

pub use dossier::{build_untrusted_text_table, validate_snapshot_since};
pub use sync::MACRO_RELEASES_CACHE_KEY;
pub use markets::{
    MarketSearchOptions, filter_macro_market_candidates, rank_and_dedupe_candidates,
    rank_and_dedupe_candidates_by,
};
pub use models::{
    AttentionDimension, DegradedSource, DimensionCaveat, DimensionDegradation, DossierCompleteness,
    EquityDivergenceContext, EvidenceItem, FilingTextDiffSummary, ForensicSummary,
    FredSeriesSummary, FundamentalContext, MacroCacheFreshness, MacroDataCompleteness,
    MacroRegimeOptions, MacroRegimeReport, MacroSection, MarketContext, NarrativeDimension,
    SnapshotMetrics, SourceFailureKind, SyncStatusReport, TICKER_DOSSIER_SCHEMA,
    TickerCacheFreshness, TickerDossier, TickerSnapshot, UNTRUSTED_TEXT_BOUNDARY,
    UntrustedTextBlock, WatchlistCacheFreshness, WatchlistScanRow, summarize_fred_series,
};

use crate::sources::{SourceClients, edgar, wikipedia};

#[derive(Clone)]
pub struct CvcService {
    pub config: AppConfig,
    pub db: Db,
    pub clients: SourceClients,
    pub circuit_breaker: Arc<SourceCircuitBreaker>,
}

impl CvcService {
    pub async fn new(config: AppConfig) -> Result<Self> {
        let db = Db::open(&config.db_path).await?;
        let clients = SourceClients::new(&config)?;
        Ok(Self {
            config,
            db,
            clients,
            circuit_breaker: Arc::new(SourceCircuitBreaker::default()),
        })
    }

    #[must_use]
    pub fn from_parts(config: AppConfig, db: Db, clients: SourceClients) -> Self {
        Self {
            config,
            db,
            clients,
            circuit_breaker: Arc::new(SourceCircuitBreaker::default()),
        }
    }

    pub async fn add_or_update_ticker(
        &self,
        raw_symbol: &str,
        wiki_slug_override: Option<String>,
    ) -> Result<TickerRecord> {
        let symbol = normalize_symbol(raw_symbol)?;
        let existing = self.db.get_ticker(&symbol).await?;
        let wiki_override = wiki_slug_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.replace(' ', "_"));

        let (mut cik, mut name) = match &existing {
            Some(t) => (t.cik.clone(), t.name.clone()),
            None => (None, symbol.clone()),
        };

        let edgar_res = if cik.is_none() {
            Some(edgar::resolve_cik_and_name(&self.clients, &self.db, &symbol).await)
        } else {
            None
        };
        if let Some(Ok(Some((found_cik, found_name)))) = &edgar_res {
            cik = Some(found_cik.clone());
            name = clean_company_name(found_name);
        }

        let mut confirmed_wiki_slug: Option<String> = None;
        if existing.is_none() && wiki_override.is_none() && cik.is_none() {
            match &edgar_res {
                Some(Err(err)) => {
                    return Err(CvcError::SymbolResolutionUnavailable {
                        symbol,
                        reason: err.to_string(),
                    });
                }
                Some(Ok(None)) => {
                    match wikipedia::resolve_corporate_wiki_slug(&self.clients, &self.db, &symbol)
                        .await
                    {
                        Ok(Some(slug)) => confirmed_wiki_slug = Some(slug),
                        Ok(None) => return Err(CvcError::UnresolvedSymbol { symbol }),
                        Err(err) => {
                            return Err(CvcError::SymbolResolutionUnavailable {
                                symbol,
                                reason: err.to_string(),
                            });
                        }
                    }
                }
                _ => {}
            }
        }

        let wiki_slug = match wiki_override {
            Some(s) => Some(s),
            None => match existing.as_ref().and_then(|t| t.wiki_slug.clone()) {
                Some(s) => Some(s),
                None if confirmed_wiki_slug.is_some() => confirmed_wiki_slug,
                None if cik.is_some() => {
                    wikipedia::resolve_wiki_slug(&self.clients, &self.db, &name)
                        .await
                        .ok()
                        .flatten()
                }
                None => None,
            },
        };

        let wiki_slug_changed = existing.as_ref().is_some_and(|t| t.wiki_slug != wiki_slug);
        let record = TickerRecord {
            symbol,
            name,
            cik,
            wiki_slug,
            added_at: existing.map_or_else(|| Utc::now().timestamp(), |t| t.added_at),
        };

        let record_for_tx = record.clone();
        self.db
            .with_conn(move |conn| {
                let tx = conn.transaction()?;
                upsert_ticker_conn(&tx, &record_for_tx)?;
                if wiki_slug_changed {
                    clear_wiki_history_tx(&tx, &record_for_tx.symbol)?;
                }
                tx.commit()?;
                Ok(())
            })
            .await?;
        Ok(record)
    }

    pub async fn remove_ticker(&self, raw_symbol: &str) -> Result<bool> {
        let symbol = normalize_symbol(raw_symbol)?;
        self.db.delete_ticker(&symbol).await
    }

    pub async fn list_watchlist(&self) -> Result<Vec<TickerRecord>> {
        let all = self.db.list_tickers().await?;
        Ok(all
            .into_iter()
            .filter(|t| !t.symbol.starts_with("__"))
            .collect())
    }
}

pub fn normalize_symbol(raw: &str) -> Result<String> {
    let cleaned = raw.trim().trim_start_matches('$').to_uppercase();
    if cleaned.is_empty()
        || cleaned.len() > 12
        || !cleaned.chars().any(|c| c.is_ascii_alphanumeric())
        || !cleaned
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return Err(CvcError::InvalidArg(format!(
            "invalid ticker symbol '{raw}'"
        )));
    }
    Ok(cleaned)
}

fn clean_company_name(sec_title: &str) -> String {
    let stripped = sec_title.split('/').next().unwrap_or(sec_title).trim();
    let drop_suffixes = [
        ", PBC",
        " PBC",
        ", LLC",
        " LLC",
        ", L.P.",
        " L.P.",
        " LP",
        " CORPORATION",
        " CORP.",
        " CORP",
        " INCORPORATED",
        " INC.",
        " INC",
        " PLC",
        " LTD.",
        " LTD",
        " HOLDINGS",
        " CO.",
        " CO",
        ", INC.",
        ", INC",
    ];
    let mut upper = stripped.to_uppercase();
    for sfx in drop_suffixes {
        if let Some(prefix) = upper.strip_suffix(sfx) {
            upper = prefix.trim_end_matches(',').trim().to_string();
            break;
        }
    }
    upper
        .split_whitespace()
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => {
                    let rest: String = chars.as_str().to_lowercase();
                    format!("{first}{rest}")
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::normalize_symbol;

    #[test]
    fn degenerate_symbols_are_rejected() {
        for bad in ["-", ".", "--", "-.", "$", "   "] {
            assert!(normalize_symbol(bad).is_err(), "accepted {bad:?}");
        }
        for (raw, want) in [
            (" aapl ", "AAPL"),
            ("$BRK.b", "BRK.B"),
            ("BF-b", "BF-B"),
            ("AAPL", "AAPL"),
        ] {
            assert_eq!(normalize_symbol(raw).unwrap(), want, "rejected {raw:?}");
        }
    }
}
