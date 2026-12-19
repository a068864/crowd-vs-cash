mod dossier;
mod headlines;
mod markets;
mod models;
mod sync;

use std::sync::Arc;

use chrono::Utc;

use crate::config::AppConfig;
use crate::db::Db;
use crate::db::repo::{
    TickerMetadata, TickerRecord, clear_wiki_history_tx, get_ticker_conn,
    upsert_cached_ticker_conn, watch_ticker_conn,
};
use crate::error::{CvcError, Result};
use sync::SourceCircuitBreaker;

pub use dossier::validate_snapshot_since;
pub use headlines::build_untrusted_text_table;
pub use markets::{
    MarketSearchOptions, filter_macro_market_candidates, rank_and_dedupe_candidates,
    rank_and_dedupe_candidates_by,
};
pub use models::{
    AttentionDimension, CachedDossierBundle, DegradedSource, DimensionCaveat, DimensionDegradation,
    DossierCompleteness, EquityDivergenceContext, EvidenceItem, FilingTextDiffSummary,
    ForensicSummary, FredSeriesSummary, FundamentalContext, MacroCacheFreshness,
    MacroDataCompleteness, MacroRegimeOptions, MacroRegimeReport, MacroSection, MarketContext,
    NarrativeDimension, SnapshotMetrics, SourceCategory, SourceFailureKind, SyncStatusReport, TICKER_DOSSIER_SCHEMA,
    TickerCacheFreshness, TickerDossier, TickerSnapshot, UNTRUSTED_TEXT_BOUNDARY,
    UntrustedTextBlock, UpstreamSource, WatchlistCacheFreshness, WatchlistScanRow,
    WatchlistSortBy, summarize_fred_series,
};
pub use sync::MACRO_RELEASES_CACHE_KEY;

use crate::sources::{SourceClients, edgar, wikipedia};

#[derive(Debug, Clone)]
pub struct CvcService {
    pub config: AppConfig,
    pub db: Db,
    pub clients: SourceClients,
    pub(crate) circuit_breaker: Arc<SourceCircuitBreaker>,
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

    pub async fn ensure_cached_ticker(&self, raw_symbol: &str) -> Result<TickerRecord> {
        let symbol = normalize_symbol(raw_symbol)?;
        let existing = self.db.get_ticker(&symbol).await?;
        let (meta, wiki_slug_changed) = self
            .resolve_ticker_metadata(&symbol, existing.as_ref(), None, ResolvePolicy::CacheOnly)
            .await?;

        self.db
            .with_tx(move |tx| {
                upsert_cached_ticker_conn(tx, &meta)?;
                if wiki_slug_changed {
                    clear_wiki_history_tx(tx, &meta.symbol)?;
                }
                get_ticker_conn(tx, &meta.symbol)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
            })
            .await
    }

    pub async fn add_or_update_ticker(
        &self,
        raw_symbol: &str,
        wiki_slug_override: Option<String>,
    ) -> Result<TickerRecord> {
        let symbol = normalize_symbol(raw_symbol)?;
        let existing = self.db.get_ticker(&symbol).await?;
        let (meta, wiki_slug_changed) = self
            .resolve_ticker_metadata(
                &symbol,
                existing.as_ref(),
                wiki_slug_override,
                ResolvePolicy::WatchlistEnroll,
            )
            .await?;
        let watched_at_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();

        self.db
            .with_tx(move |tx| {
                let record = watch_ticker_conn(tx, &meta, &watched_at_utc)?;
                if wiki_slug_changed {
                    clear_wiki_history_tx(tx, &meta.symbol)?;
                }
                Ok(record)
            })
            .await
    }

    async fn resolve_ticker_metadata(
        &self,
        symbol: &str,
        existing: Option<&TickerRecord>,
        wiki_slug_override: Option<String>,
        policy: ResolvePolicy,
    ) -> Result<(TickerMetadata, bool)> {
        let wiki_override = wiki_slug_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.replace(' ', "_"));

        let (mut cik, mut name) = match existing {
            Some(t) => (t.cik.clone(), t.name.clone()),
            None => (None, symbol.to_string()),
        };

        let edgar_res = if cik.is_none() {
            Some(edgar::resolve_cik_and_name(&self.clients, &self.db, symbol).await)
        } else {
            None
        };
        if let Some(Ok(Some((found_cik, found_name)))) = &edgar_res {
            cik = Some(found_cik.clone());
            name = clean_company_name(found_name);
        }

        let existing_wiki_slug = existing.and_then(|t| t.wiki_slug.as_ref());
        let needs_confirmation = match policy {
            ResolvePolicy::CacheOnly => {
                existing.is_none() && wiki_override.is_none() && cik.is_none()
            }
            ResolvePolicy::WatchlistEnroll => {
                wiki_override.is_none() && cik.is_none() && existing_wiki_slug.is_none()
            }
        };
        let mut confirmed_wiki_slug: Option<String> = None;
        if needs_confirmation {
            match &edgar_res {
                Some(Err(err)) => {
                    return Err(CvcError::SymbolResolutionUnavailable {
                        symbol: symbol.to_string(),
                        reason: err.to_string(),
                    });
                }
                Some(Ok(None)) => {
                    match wikipedia::resolve_corporate_wiki_slug(&self.clients, &self.db, symbol)
                        .await
                    {
                        Ok(Some(slug)) => confirmed_wiki_slug = Some(slug),
                        Ok(None) => {
                            return Err(CvcError::UnresolvedSymbol {
                                symbol: symbol.to_string(),
                            });
                        }
                        Err(err) => {
                            return Err(CvcError::SymbolResolutionUnavailable {
                                symbol: symbol.to_string(),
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
            None => match existing.and_then(|t| t.wiki_slug.clone()) {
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

        let wiki_slug_changed = existing.is_some_and(|t| t.wiki_slug != wiki_slug);
        let metadata = TickerMetadata {
            symbol: symbol.to_string(),
            name,
            cik,
            wiki_slug,
            added_at: existing.map_or_else(|| Utc::now().timestamp(), |t| t.added_at),
        };
        Ok((metadata, wiki_slug_changed))
    }

    pub async fn remove_ticker(&self, raw_symbol: &str) -> Result<bool> {
        let symbol = normalize_symbol(raw_symbol)?;
        self.db.unwatch_ticker(&symbol).await
    }

    pub async fn list_watchlist(&self) -> Result<Vec<TickerRecord>> {
        self.db.list_watched_tickers().await
    }
}

pub(crate) fn age_hours_from_ts(now_ts: i64, ts: i64) -> f64 {
    let secs = (now_ts - ts).max(0) as f64;
    crate::stats::round1(secs / 3600.0)
}

#[derive(Clone, Copy)]
enum ResolvePolicy {
    CacheOnly,
    WatchlistEnroll,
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
        .map(format_company_token)
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_acronym_token(upper: &str) -> bool {
    const ACRONYMS: &[&str] = &[
        "SPDR", "ETF", "ETN", "ETP", "S&P", "REIT", "LP", "L.P.", "LLC", "LLP", "PLC", "NV",
        "N.V.", "SA", "S.A.", "AG", "SE", "AI", "USA", "US", "U.S.", "UK", "EU", "GDP", "IPO",
        "SPAC", "ADR", "ADS", "QQQ", "SPY", "IWM", "DIA", "VOO", "VTI", "ARK", "IBM", "AMD",
        "TSMC", "ASML", "AT&T", "HP", "GE", "GM", "BP", "CME", "ICE", "CBOE", "MSCI", "NASDAQ",
        "NYSE", "ESG", "EV", "C3.AI", "II", "III", "IV", "VI", "VII", "VIII", "IX", "XI", "XII",
    ];
    if ACRONYMS.contains(&upper) {
        return true;
    }
    // Dotted initials such as "N.V.", "S.A.", "L.P.", "J.P."
    if upper.contains('.') {
        let mut parts = upper.split('.').peekable();
        let mut letter_groups = 0usize;
        let mut valid_dotted = true;
        while let Some(seg) = parts.next() {
            if seg.is_empty() {
                // Allow a single trailing empty segment after final '.'.
                if parts.peek().is_some() {
                    valid_dotted = false;
                    break;
                }
            } else if seg.len() == 1 && seg.chars().all(|c| c.is_ascii_uppercase()) {
                letter_groups += 1;
            } else {
                valid_dotted = false;
                break;
            }
        }
        if valid_dotted && letter_groups >= 2 {
            return true;
        }
    }
    false
}

fn format_company_word(upper: &str) -> String {
    if is_acronym_token(upper) {
        return upper.to_string();
    }
    for delim in ['&', '/', '-'] {
        if upper.contains(delim) {
            return upper
                .split(delim)
                .map(format_company_word)
                .collect::<Vec<_>>()
                .join(&delim.to_string());
        }
    }
    let mut chars = upper.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => {
            let rest: String = chars.as_str().to_lowercase();
            format!("{first}{rest}")
        }
    }
}

fn format_company_token(upper: &str) -> String {
    let lead_len = upper
        .char_indices()
        .find(|(_, c)| !matches!(c, '(' | '[' | '"' | '\''))
        .map_or(upper.len(), |(i, _)| i);
    let (lead, rest) = upper.split_at(lead_len);
    let trim_len = rest
        .trim_end_matches([',', ';', ':', ')', ']', '"', '\''])
        .len();
    let (core, trail) = rest.split_at(trim_len);
    if core.is_empty() {
        return upper.to_string();
    }
    format!("{lead}{}{trail}", format_company_word(core))
}

#[cfg(test)]
mod tests {
    use super::{clean_company_name, normalize_symbol};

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

    #[test]
    fn clean_company_name_preserves_financial_acronyms() {
        for (raw, want) in [
            ("SPDR S&P 500 ETF TRUST", "SPDR S&P 500 ETF Trust"),
            ("INVESCO QQQ TRUST, SERIES 1", "Invesco QQQ Trust, Series 1"),
            ("PROLOGIS REIT INC.", "Prologis REIT"),
            ("C3.AI, INC.", "C3.AI"),
            ("AT&T INC.", "AT&T"),
            ("ASML HOLDING N.V.", "ASML Holding N.V."),
            ("BANCO SANTANDER, S.A.", "Banco Santander, S.A."),
            ("USA RARE EARTH INC.", "USA Rare Earth"),
            ("APPLE INC.", "Apple"),
        ] {
            assert_eq!(clean_company_name(raw), want, "input {raw:?}");
        }
    }
}
