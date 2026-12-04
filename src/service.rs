use chrono::{Duration, Utc};
use serde::Serialize;

use crate::config::AppConfig;
use crate::db::repo::{EventLinkRecord, TextEvidenceRecord, TickerRecord};
use crate::db::Db;
use crate::error::{CvcError, Result, SourceErrorRecord};
use crate::sources::polymarket::PredictionMarketCandidate;
use crate::sources::{edgar, finra, gdelt, kalshi, polymarket, social, wikipedia, SourceClients};
use crate::stats::{
    compute_empirical_flags, compute_finra_short_stats, compute_gdelt_stats, compute_insider_stats,
    compute_wiki_stats, FinraShortStats, GdeltStats, InsiderStats, LinkedMarketStats, WikiStats,
};

const KNOWN_MACRO_ETFS: &[&str] = &[
    "SPY", "QQQ", "IWM", "DIA", "TLT", "IEF", "SHY", "GLD", "SLV", "USO", "UNG", "HYG", "JNK",
    "LQD", "XLE", "XLF", "XLK", "XLV", "XLI", "XLU", "XLP", "XLY", "XLC", "XLB", "XLRE", "VTI",
    "VOO", "EEM", "FXI", "ARKK", "SMH", "SOXX", "IBIT",
];

#[derive(Clone)]
pub struct CvcService {
    pub config: AppConfig,
    pub db: Db,
    pub clients: SourceClients,
}

#[derive(Debug, Clone, Serialize)]
pub struct EvidenceItem {
    pub date: String,
    pub source: String,
    pub text: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TickerDossier {
    pub symbol: String,
    pub name: String,
    pub is_macro_etf: bool,
    pub cik: Option<String>,
    pub as_of_utc: String,
    pub empirical_flags: Vec<String>,
    pub wikipedia: Option<WikiStats>,
    pub gdelt: Option<GdeltStats>,
    pub finra_short: Option<FinraShortStats>,
    pub insiders_90d: Option<InsiderStats>,
    pub linked_markets: Vec<LinkedMarketStats>,
    pub headlines: Vec<EvidenceItem>,
    pub social_snippets: Vec<EvidenceItem>,
    pub source_errors: Vec<SourceErrorRecord>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WatchlistScanRow {
    pub symbol: String,
    pub name: String,
    pub flag_count: usize,
    pub empirical_flags: Vec<String>,
    pub wiki_90d_pct: Option<f64>,
    pub wiki_7d_vs_90d_ratio: Option<f64>,
    pub gdelt_vol_90d_pct: Option<f64>,
    pub gdelt_tone_90d_pct: Option<f64>,
    pub finra_short_90d_pct: Option<f64>,
    pub finra_short_10d_avg: Option<f64>,
    pub insider_buys_usd_90d: Option<f64>,
    pub insider_sells_usd_90d: Option<f64>,
    pub max_odds_delta_7d: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MacroRegimeReport {
    pub as_of_utc: String,
    pub polymarket_macro: Vec<PredictionMarketCandidate>,
    pub kalshi_macro: Vec<PredictionMarketCandidate>,
    pub gdelt_recession_inflation: Option<GdeltStats>,
    pub macro_headlines: Vec<EvidenceItem>,
    pub source_errors: Vec<SourceErrorRecord>,
    pub optional_enhancers_inactive: Vec<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncStatusReport {
    pub db_path: String,
    pub tracked_tickers: usize,
    pub synced_symbols: Vec<String>,
    pub cache_entries_total: i64,
    pub cache_entries_active: i64,
    pub has_custom_sec_user_agent: bool,
    pub has_custom_wiki_user_agent: bool,
    pub active_optional_sources: Vec<&'static str>,
    pub quota_ledger: Vec<(String, String, i64)>,
    pub source_errors: Vec<SourceErrorRecord>,
}

impl CvcService {
    pub async fn new(config: AppConfig) -> Result<Self> {
        let db = Db::open(&config.db_path).await?;
        let clients = SourceClients::new(&config)?;
        Ok(Self {
            config,
            db,
            clients,
        })
    }

    pub fn from_parts(config: AppConfig, db: Db, clients: SourceClients) -> Self {
        Self {
            config,
            db,
            clients,
        }
    }

    pub async fn add_or_update_ticker(
        &self,
        raw_symbol: &str,
        wiki_slug_override: Option<String>,
        gdelt_query_override: Option<String>,
        trends_query_override: Option<String>,
        is_macro_etf_override: Option<bool>,
    ) -> Result<TickerRecord> {
        let symbol = normalize_symbol(raw_symbol)?;
        let existing = self.db.get_ticker(&symbol).await?;
        let is_etf = is_macro_etf_override.unwrap_or_else(|| {
            existing
                .as_ref()
                .map(|t| t.is_macro_etf)
                .unwrap_or_else(|| KNOWN_MACRO_ETFS.contains(&symbol.as_str()))
        });

        let (mut cik, mut name) = match &existing {
            Some(t) => (t.cik.clone(), t.name.clone()),
            None => (None, symbol.clone()),
        };

        if !is_etf && cik.is_none() {
            if let Ok(Some((found_cik, found_name))) =
                edgar::resolve_cik_and_name(&self.clients, &self.db, &symbol).await
            {
                cik = Some(found_cik);
                name = clean_company_name(&found_name);
            }
        }

        let wiki_slug = match wiki_slug_override {
            Some(s) if !s.trim().is_empty() => Some(s.trim().replace(' ', "_")),
            _ => match existing.as_ref().and_then(|t| t.wiki_slug.clone()) {
                Some(s) => Some(s),
                None => {
                    let search_term = if name != symbol {
                        name.clone()
                    } else {
                        default_etf_topic(&symbol).to_string()
                    };
                    wikipedia::resolve_wiki_slug(&self.clients, &self.db, &search_term)
                        .await
                        .ok()
                        .flatten()
                }
            },
        };

        let gdelt_query = match gdelt_query_override {
            Some(q) if !q.trim().is_empty() => Some(q.trim().to_string()),
            _ => existing
                .as_ref()
                .and_then(|t| t.gdelt_query.clone())
                .or_else(|| Some(default_gdelt_query(&symbol, &name))),
        };

        let trends_query = trends_query_override.or_else(|| {
            existing
                .as_ref()
                .and_then(|t| t.trends_query.clone())
                .or_else(|| Some(format!("{name} stock")))
        });

        let record = TickerRecord {
            symbol,
            name,
            cik,
            wiki_slug,
            trends_query,
            gdelt_query,
            is_macro_etf: is_etf,
            added_at: existing
                .map(|t| t.added_at)
                .unwrap_or_else(|| Utc::now().timestamp()),
        };

        self.db.upsert_ticker(&record).await?;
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

    pub async fn search_prediction_markets(
        &self,
        query: &str,
        venue: &str,
        limit: usize,
    ) -> Result<(Vec<PredictionMarketCandidate>, Vec<SourceErrorRecord>)> {
        let limit = limit.clamp(1, 30);
        let venue_low = venue.trim().to_lowercase();
        let mut out = Vec::new();
        let mut errors = Vec::new();

        let want_poly = venue_low.is_empty() || venue_low == "all" || venue_low == "polymarket";
        let want_kalshi = venue_low.is_empty() || venue_low == "all" || venue_low == "kalshi";

        let (poly_res, kalshi_res) = tokio::join!(
            async {
                if want_poly {
                    Some(polymarket::search_markets(&self.clients, &self.db, query, limit).await)
                } else {
                    None
                }
            },
            async {
                if want_kalshi {
                    Some(kalshi::search_markets(&self.clients, &self.db, query, limit).await)
                } else {
                    None
                }
            }
        );

        if let Some(res) = poly_res {
            match res {
                Ok(list) => out.extend(list),
                Err(e) => errors.push(SourceErrorRecord::new("polymarket", e.to_string())),
            }
        }
        if let Some(res) = kalshi_res {
            match res {
                Ok(list) => out.extend(list),
                Err(e) => errors.push(SourceErrorRecord::new("kalshi", e.to_string())),
            }
        }

        out.sort_by(|a, b| {
            b.volume_usd
                .unwrap_or(0.0)
                .partial_cmp(&a.volume_usd.unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        out.truncate(limit);
        Ok((out, errors))
    }

    pub async fn link_prediction_market(
        &self,
        raw_symbol: &str,
        venue: &str,
        external_id: &str,
        title: &str,
        relation: &str,
    ) -> Result<(EventLinkRecord, Option<LinkedMarketStats>, Vec<SourceErrorRecord>)> {
        let symbol = normalize_symbol(raw_symbol)?;
        let venue_clean = venue.trim().to_lowercase();
        if !matches!(venue_clean.as_str(), "polymarket" | "kalshi" | "manifold") {
            return Err(CvcError::InvalidArg(format!(
                "unsupported venue '{venue}'; expected polymarket, kalshi, or manifold"
            )));
        }
        let rel_clean = relation.trim().to_lowercase();
        if !matches!(rel_clean.as_str(), "bullish" | "bearish" | "macro") {
            return Err(CvcError::InvalidArg(format!(
                "unsupported relation '{relation}'; expected bullish, bearish, or macro"
            )));
        }

        if self.db.get_ticker(&symbol).await?.is_none() {
            self.add_or_update_ticker(&symbol, None, None, None, None)
                .await?;
        }

        let link = self
            .db
            .upsert_event_link(&symbol, &venue_clean, external_id.trim(), title.trim(), &rel_clean)
            .await?;

        let mut errors = Vec::new();
        let stats = self
            .refresh_single_link(&link, true, &mut errors)
            .await;

        Ok((link, stats, errors))
    }

    pub async fn analyze_ticker(
        &self,
        raw_symbol: &str,
        force_refresh: bool,
    ) -> Result<TickerDossier> {
        let symbol = normalize_symbol(raw_symbol)?;
        let ticker = match self.db.get_ticker(&symbol).await? {
            Some(t) if t.is_macro_etf || (t.cik.is_some() && t.wiki_slug.is_some()) => t,
            Some(_) | None => {
                self.add_or_update_ticker(&symbol, None, None, None, None)
                    .await?
            }
        };

        let mut errors: Vec<SourceErrorRecord> = Vec::new();
        self.sync_ticker_sources(&ticker, force_refresh, &mut errors)
            .await;

        self.build_ticker_dossier(&ticker, force_refresh, errors)
            .await
    }

    pub async fn scan_watchlist(
        &self,
        sort_by: &str,
        limit: usize,
    ) -> Result<Vec<WatchlistScanRow>> {
        let tickers = self.list_watchlist().await?;
        let since_date = (Utc::now() - Duration::days(95))
            .format("%Y-%m-%d")
            .to_string();
        let mut rows = Vec::with_capacity(tickers.len());

        for t in tickers {
            let daily = self.db.get_daily_metrics(&t.symbol, &since_date).await?;
            let wiki = compute_wiki_stats(&daily, t.wiki_slug.clone());
            let gdelt = compute_gdelt_stats(&daily);
            let finra = compute_finra_short_stats(&daily);
            let insiders = if t.is_macro_etf {
                None
            } else {
                let txs = self.db.get_insider_transactions(&t.symbol, &since_date).await?;
                Some(compute_insider_stats(&txs))
            };
            let links = self.db.list_event_links(&t.symbol).await?;
            let mut mkt_stats = Vec::new();
            for link in &links {
                if let Some(st) = self.build_cached_link_stats(link).await {
                    mkt_stats.push(st);
                }
            }

            let flags = compute_empirical_flags(
                wiki.as_ref(),
                gdelt.as_ref(),
                finra.as_ref(),
                insiders.as_ref(),
                &mkt_stats,
            );
            let max_odds_delta_7d = mkt_stats
                .iter()
                .filter_map(|m| m.delta_7d)
                .max_by(|a, b| a.abs().partial_cmp(&b.abs()).unwrap_or(std::cmp::Ordering::Equal));

            rows.push(WatchlistScanRow {
                symbol: t.symbol,
                name: t.name,
                flag_count: flags.len(),
                empirical_flags: flags,
                wiki_90d_pct: wiki.as_ref().map(|w| w.percentile_90d),
                wiki_7d_vs_90d_ratio: wiki.as_ref().and_then(|w| w.ratio_7d_to_90d_median),
                gdelt_vol_90d_pct: gdelt.as_ref().and_then(|g| g.vol_percentile_90d),
                gdelt_tone_90d_pct: gdelt.as_ref().and_then(|g| g.tone_percentile_90d),
                finra_short_90d_pct: finra.as_ref().map(|f| f.percentile_90d),
                finra_short_10d_avg: finra.as_ref().map(|f| f.avg_10d_short_ratio),
                insider_buys_usd_90d: insiders.as_ref().map(|i| i.buys_usd),
                insider_sells_usd_90d: insiders.as_ref().map(|i| i.sells_usd),
                max_odds_delta_7d,
            });
        }

        match sort_by.trim().to_lowercase().as_str() {
            "wiki_pct_desc" => rows.sort_by(|a, b| {
                b.wiki_90d_pct
                    .unwrap_or(-1.0)
                    .partial_cmp(&a.wiki_90d_pct.unwrap_or(-1.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            }),
            "short_pct_desc" => rows.sort_by(|a, b| {
                b.finra_short_90d_pct
                    .unwrap_or(-1.0)
                    .partial_cmp(&a.finra_short_90d_pct.unwrap_or(-1.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            }),
            "insider_buys_desc" => rows.sort_by(|a, b| {
                b.insider_buys_usd_90d
                    .unwrap_or(-1.0)
                    .partial_cmp(&a.insider_buys_usd_90d.unwrap_or(-1.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            }),
            "odds_move_desc" => rows.sort_by(|a, b| {
                b.max_odds_delta_7d
                    .map(|v| v.abs())
                    .unwrap_or(-1.0)
                    .partial_cmp(&a.max_odds_delta_7d.map(|v| v.abs()).unwrap_or(-1.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            }),
            "gdelt_vol_desc" => rows.sort_by(|a, b| {
                b.gdelt_vol_90d_pct
                    .unwrap_or(-1.0)
                    .partial_cmp(&a.gdelt_vol_90d_pct.unwrap_or(-1.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            }),
            _ => rows.sort_by(|a, b| {
                b.flag_count
                    .cmp(&a.flag_count)
                    .then_with(|| a.symbol.cmp(&b.symbol))
            }),
        }

        rows.truncate(limit.clamp(1, 100));
        Ok(rows)
    }

    pub async fn macro_regime(&self, force_refresh: bool) -> Result<MacroRegimeReport> {
        let mut errors = Vec::new();
        let macro_symbol = "__MACRO__";

        // Ensure hidden macro tracking row exists for storing GDELT macro timeline/headlines
        if self.db.get_ticker(macro_symbol).await?.is_none() {
            let rec = TickerRecord {
                symbol: macro_symbol.to_string(),
                name: "US Macro Regime".to_string(),
                cik: None,
                wiki_slug: Some("Recession".to_string()),
                trends_query: None,
                gdelt_query: Some(
                    "(\"recession\" OR \"federal reserve\" OR \"inflation\")".to_string(),
                ),
                is_macro_etf: true,
                added_at: Utc::now().timestamp(),
            };
            self.db.upsert_ticker(&rec).await?;
        }

        let (poly_res, kalshi_res, gdelt_res, gnews_res) = tokio::join!(
            polymarket::search_markets(&self.clients, &self.db, "Fed recession inflation", 8),
            kalshi::search_markets(&self.clients, &self.db, "KXFED", 8),
            gdelt::sync_gdelt_for_symbol(
                &self.clients,
                &self.db,
                macro_symbol,
                "(\"recession\" OR \"federal reserve\" OR \"inflation\")",
                force_refresh,
            ),
            social::sync_google_news_rss(
                &self.clients,
                &self.db,
                macro_symbol,
                "Federal Reserve OR US recession OR inflation",
                force_refresh,
            )
        );

        let polymarket_macro = match poly_res {
            Ok(list) => list,
            Err(e) => {
                errors.push(SourceErrorRecord::new("polymarket", e.to_string()));
                Vec::new()
            }
        };
        let kalshi_macro = match kalshi_res {
            Ok(list) => list,
            Err(e) => {
                errors.push(SourceErrorRecord::new("kalshi", e.to_string()));
                Vec::new()
            }
        };
        if let Err(e) = gdelt_res {
            errors.push(SourceErrorRecord::new("gdelt", e.to_string()));
        }
        if let Err(e) = gnews_res {
            errors.push(SourceErrorRecord::new("google_news", e.to_string()));
        }

        let since_date = (Utc::now() - Duration::days(95))
            .format("%Y-%m-%d")
            .to_string();
        let daily = self.db.get_daily_metrics(macro_symbol, &since_date).await?;
        let gdelt_stats = compute_gdelt_stats(&daily);
        let raw_headlines = self
            .db
            .get_recent_text_evidence(macro_symbol, &["gdelt", "google_news"], 8)
            .await?;

        let mut inactive = Vec::new();
        if self.config.fred_api_key.is_none() {
            inactive.push("fred (set FRED_API_KEY in v1.1 for VIXCLS/HY OAS/T10Y2Y/UMCSENT)");
        }

        Ok(MacroRegimeReport {
            as_of_utc: Utc::now().to_rfc3339(),
            polymarket_macro,
            kalshi_macro,
            gdelt_recession_inflation: gdelt_stats,
            macro_headlines: to_evidence_items(raw_headlines),
            source_errors: errors,
            optional_enhancers_inactive: inactive,
        })
    }

    pub async fn sync_and_status(
        &self,
        symbols: Option<Vec<String>>,
        dry_run: bool,
    ) -> Result<SyncStatusReport> {
        let mut errors = Vec::new();
        let mut synced = Vec::new();

        let all_tickers = self.db.list_tickers().await?;
        let user_tickers: Vec<TickerRecord> = all_tickers
            .into_iter()
            .filter(|t| !t.symbol.starts_with("__"))
            .collect();

        if !dry_run {
            let targets: Vec<TickerRecord> = match symbols {
                Some(list) if !list.is_empty() => {
                    let wanted: Vec<String> = list
                        .into_iter()
                        .filter_map(|s| normalize_symbol(&s).ok())
                        .collect();
                    let mut out = Vec::new();
                    for sym in wanted {
                        if let Some(t) = self.db.get_ticker(&sym).await? {
                            out.push(t);
                        } else {
                            out.push(self.add_or_update_ticker(&sym, None, None, None, None).await?);
                        }
                    }
                    out
                }
                _ => user_tickers.clone(),
            };

            // Batch FINRA sync across all target symbols in one pass
            let sym_names: Vec<String> = targets.iter().map(|t| t.symbol.clone()).collect();
            if let Err(e) = finra::sync_finra_short_volume(&self.clients, &self.db, &sym_names, false).await {
                errors.push(SourceErrorRecord::new("finra", e.to_string()));
            }

            for t in &targets {
                self.sync_ticker_sources_without_finra(t, false, &mut errors)
                    .await;
                synced.push(t.symbol.clone());
            }
        }

        let (cache_total, cache_active) = self.db.cache_stats().await?;
        let quota_ledger = self.db.quota_list().await?;

        Ok(SyncStatusReport {
            db_path: self.config.db_path.display().to_string(),
            tracked_tickers: user_tickers.len(),
            synced_symbols: synced,
            cache_entries_total: cache_total,
            cache_entries_active: cache_active,
            has_custom_sec_user_agent: self.config.has_custom_sec_ua,
            has_custom_wiki_user_agent: self.config.has_custom_wiki_ua,
            active_optional_sources: self.config.active_optional_sources(),
            quota_ledger,
            source_errors: errors,
        })
    }

    async fn sync_ticker_sources(
        &self,
        ticker: &TickerRecord,
        force_refresh: bool,
        errors: &mut Vec<SourceErrorRecord>,
    ) {
        let sym_slice = vec![ticker.symbol.clone()];
        let (finra_res, ()) = tokio::join!(
            finra::sync_finra_short_volume(&self.clients, &self.db, &sym_slice, force_refresh),
            self.sync_ticker_sources_without_finra(ticker, force_refresh, errors)
        );
        if let Err(e) = finra_res {
            errors.push(SourceErrorRecord::new("finra", e.to_string()));
        }
    }

    async fn sync_ticker_sources_without_finra(
        &self,
        ticker: &TickerRecord,
        force_refresh: bool,
        errors: &mut Vec<SourceErrorRecord>,
    ) {
        let social_query = if ticker.name != ticker.symbol {
            format!("{} OR ${}", ticker.name, ticker.symbol)
        } else {
            ticker.symbol.clone()
        };
        let hn_query = if ticker.name != ticker.symbol {
            ticker.name.clone()
        } else {
            ticker.symbol.clone()
        };
        let gnews_query = if ticker.name != ticker.symbol {
            format!("{} {}", ticker.name, ticker.symbol)
        } else {
            format!("{} stock", ticker.symbol)
        };

        let enable_bsky = std::env::var("CVC_ENABLE_BLUESKY")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);

        let (wiki_res, edgar_res, gdelt_res, gnews_res, hn_res, bsky_res) = tokio::join!(
            async {
                if let Some(slug) = &ticker.wiki_slug {
                    Some(
                        wikipedia::sync_wiki_pageviews(
                            &self.clients,
                            &self.db,
                            &ticker.symbol,
                            slug,
                            force_refresh,
                        )
                        .await,
                    )
                } else {
                    None
                }
            },
            async {
                if !ticker.is_macro_etf {
                    if let Some(cik) = &ticker.cik {
                        Some(
                            edgar::sync_form4_transactions(
                                &self.clients,
                                &self.db,
                                &ticker.symbol,
                                cik,
                                force_refresh,
                            )
                            .await,
                        )
                    } else {
                        None
                    }
                } else {
                    None
                }
            },
            async {
                if let Some(q) = &ticker.gdelt_query {
                    Some(
                        gdelt::sync_gdelt_for_symbol(
                            &self.clients,
                            &self.db,
                            &ticker.symbol,
                            q,
                            force_refresh,
                        )
                        .await,
                    )
                } else {
                    None
                }
            },
            social::sync_google_news_rss(
                &self.clients,
                &self.db,
                &ticker.symbol,
                &gnews_query,
                force_refresh,
            ),
            social::sync_hn_snippets(
                &self.clients,
                &self.db,
                &ticker.symbol,
                &hn_query,
                force_refresh,
            ),
            async {
                if enable_bsky {
                    Some(
                        social::sync_bluesky_snippets(
                            &self.clients,
                            &self.db,
                            &ticker.symbol,
                            &social_query,
                            force_refresh,
                        )
                        .await,
                    )
                } else {
                    None
                }
            }
        );

        if let Some(Err(e)) = wiki_res {
            errors.push(SourceErrorRecord::new("wikipedia", e.to_string()));
        }
        if let Some(Err(e)) = edgar_res {
            errors.push(SourceErrorRecord::new("edgar", e.to_string()));
        }
        if let Some(Err(e)) = gdelt_res {
            errors.push(SourceErrorRecord::new("gdelt", e.to_string()));
        }
        if let Err(e) = gnews_res {
            errors.push(SourceErrorRecord::new("google_news", e.to_string()));
        }
        if let Err(e) = hn_res {
            errors.push(SourceErrorRecord::new("hn", e.to_string()));
        }
        if let Some(Err(e)) = bsky_res {
            errors.push(SourceErrorRecord::new("bluesky", e.to_string()));
        }
    }

    async fn build_ticker_dossier(
        &self,
        ticker: &TickerRecord,
        force_refresh: bool,
        mut errors: Vec<SourceErrorRecord>,
    ) -> Result<TickerDossier> {
        let since_date = (Utc::now() - Duration::days(95))
            .format("%Y-%m-%d")
            .to_string();
        let daily = self.db.get_daily_metrics(&ticker.symbol, &since_date).await?;

        let wiki = compute_wiki_stats(&daily, ticker.wiki_slug.clone());
        let gdelt = compute_gdelt_stats(&daily);
        let finra = compute_finra_short_stats(&daily);
        let insiders = if ticker.is_macro_etf {
            None
        } else {
            let txs = self
                .db
                .get_insider_transactions(&ticker.symbol, &since_date)
                .await?;
            Some(compute_insider_stats(&txs))
        };

        let links = self.db.list_event_links(&ticker.symbol).await?;
        let mut linked_markets = Vec::new();
        for link in &links {
            if let Some(st) = self.refresh_single_link(link, force_refresh, &mut errors).await {
                linked_markets.push(st);
            }
        }

        let raw_headlines = self
            .db
            .get_recent_text_evidence(&ticker.symbol, &["google_news", "gdelt", "finnhub"], 8)
            .await?;
        let raw_social = self
            .db
            .get_recent_text_evidence(&ticker.symbol, &["bluesky", "hn"], 8)
            .await?;

        let empirical_flags = compute_empirical_flags(
            wiki.as_ref(),
            gdelt.as_ref(),
            finra.as_ref(),
            insiders.as_ref(),
            &linked_markets,
        );

        let note = if linked_markets.is_empty() {
            "Raw empirical metrics only (no composite score). No prediction markets linked yet; call search_prediction_markets + link_prediction_market to attach relevant Polymarket/Kalshi contracts.".to_string()
        } else {
            "Raw empirical metrics only (no composite score). Cross-examine text evidence for sarcasm/irony before drawing contrarian conclusions.".to_string()
        };

        Ok(TickerDossier {
            symbol: ticker.symbol.clone(),
            name: ticker.name.clone(),
            is_macro_etf: ticker.is_macro_etf,
            cik: ticker.cik.clone(),
            as_of_utc: Utc::now().to_rfc3339(),
            empirical_flags,
            wikipedia: wiki,
            gdelt,
            finra_short: finra,
            insiders_90d: insiders,
            linked_markets,
            headlines: to_evidence_items(raw_headlines),
            social_snippets: to_evidence_items(raw_social),
            source_errors: errors,
            note,
        })
    }

    async fn refresh_single_link(
        &self,
        link: &EventLinkRecord,
        force_refresh: bool,
        errors: &mut Vec<SourceErrorRecord>,
    ) -> Option<LinkedMarketStats> {
        let quote_res = match link.venue.as_str() {
            "polymarket" => {
                polymarket::fetch_market_quote(&self.clients, &self.db, &link.external_id, force_refresh).await
            }
            "kalshi" => {
                kalshi::fetch_market_quote(&self.clients, &self.db, &link.external_id, force_refresh).await
            }
            other => Err(CvcError::Source {
                source_name: other.to_string(),
                message: "live quote fetcher not implemented for venue".into(),
            }),
        };

        match quote_res {
            Ok(q) => {
                let now = Utc::now().timestamp();
                let _ = self
                    .db
                    .insert_prediction_snapshot(link.id, now, q.yes_prob, q.volume_usd, q.spread)
                    .await;
                Some(LinkedMarketStats {
                    venue: link.venue.clone(),
                    external_id: link.external_id.clone(),
                    title: link.title.clone(),
                    relation: link.relation.clone(),
                    yes_prob: Some(round4(q.yes_prob)),
                    delta_24h: q.delta_24h.map(round4),
                    delta_7d: q.delta_7d.map(round4),
                    delta_14d: q.delta_14d.map(round4),
                    volume_usd: q.volume_usd.map(round2),
                    spread: q.spread.map(round4),
                })
            }
            Err(e) => {
                errors.push(SourceErrorRecord::new(
                    format!("{}:{}", link.venue, link.external_id),
                    e.to_string(),
                ));
                self.build_cached_link_stats(link).await
            }
        }
    }

    async fn build_cached_link_stats(&self, link: &EventLinkRecord) -> Option<LinkedMarketStats> {
        let since = Utc::now().timestamp() - 20 * 86_400;
        let snaps = self.db.get_prediction_snapshots(link.id, since).await.ok()?;
        let latest = snaps.last()?;
        let find_delta = |days: i64| -> Option<f64> {
            let target = latest.captured_at - days * 86_400;
            snaps
                .iter()
                .min_by_key(|s| (s.captured_at - target).abs())
                .filter(|s| (s.captured_at - target).abs() <= 3 * 86_400)
                .map(|s| round4(latest.yes_prob - s.yes_prob))
        };

        Some(LinkedMarketStats {
            venue: link.venue.clone(),
            external_id: link.external_id.clone(),
            title: link.title.clone(),
            relation: link.relation.clone(),
            yes_prob: Some(round4(latest.yes_prob)),
            delta_24h: find_delta(1),
            delta_7d: find_delta(7),
            delta_14d: find_delta(14),
            volume_usd: latest.volume_usd.map(round2),
            spread: latest.spread.map(round4),
        })
    }
}

pub fn normalize_symbol(raw: &str) -> Result<String> {
    let cleaned = raw.trim().trim_start_matches('$').to_uppercase();
    if cleaned.is_empty()
        || cleaned.len() > 12
        || !cleaned
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return Err(CvcError::InvalidArg(format!("invalid ticker symbol '{raw}'")));
    }
    Ok(cleaned)
}

fn clean_company_name(sec_title: &str) -> String {
    let stripped = sec_title
        .split('/')
        .next()
        .unwrap_or(sec_title)
        .trim();
    let drop_suffixes = [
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
    // Convert ALL CAPS SEC name to Title Case for nicer Wikipedia/GDELT matching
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

fn default_gdelt_query(symbol: &str, name: &str) -> String {
    if name.eq_ignore_ascii_case(symbol) {
        format!("\"{symbol}\"")
    } else {
        format!("(\"{name}\" OR \"{symbol}\")")
    }
}

fn default_etf_topic(symbol: &str) -> &'static str {
    match symbol {
        "SPY" | "VOO" | "VTI" => "S&P 500",
        "QQQ" => "Nasdaq-100",
        "TLT" | "IEF" => "United States Treasury security",
        "GLD" => "Gold",
        "SLV" => "Silver",
        "USO" => "Petroleum",
        "HYG" | "JNK" => "High-yield debt",
        "IBIT" => "Bitcoin",
        _ => "Stock market",
    }
}

fn to_evidence_items(rows: Vec<TextEvidenceRecord>) -> Vec<EvidenceItem> {
    rows.into_iter()
        .map(|r| {
            let date = chrono::DateTime::from_timestamp(r.published_at, 0)
                .map(|dt| dt.format("%Y-%m-%d").to_string())
                .unwrap_or_else(|| "unknown".to_string());
            EvidenceItem {
                date,
                source: r.source,
                text: r.title_or_text,
                url: r.url,
            }
        })
        .collect()
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}
