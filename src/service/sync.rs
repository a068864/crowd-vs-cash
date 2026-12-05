use chrono::{DateTime, Duration, Utc};

use crate::config::{DEFAULT_DB_FILENAME, MACRO_REGIME_SYMBOL};
use crate::db::repo::{TextEvidenceRecord, TickerRecord};
use crate::error::{Result, SourceErrorRecord};
use crate::sources::{
    apewisdom, cftc, clean_snippet, edgar, finnhub, finra, kalshi, polymarket, social, wikipedia,
};
use crate::stats::{MetricStatus, compute_cftc_cot_stats, compute_wiki_stats};

use super::{
    CvcService, EvidenceItem, MacroRegimeReport, SyncStatusReport, UNTRUSTED_TEXT_BOUNDARY,
    normalize_symbol,
};

impl CvcService {
    pub async fn macro_regime(&self, force_refresh: bool) -> Result<MacroRegimeReport> {
        let mut errors = Vec::new();
        let macro_symbol = MACRO_REGIME_SYMBOL;

        if self.db.get_ticker(macro_symbol).await?.is_none() {
            let rec = TickerRecord {
                symbol: macro_symbol.to_string(),
                name: "US Macro Regime".to_string(),
                cik: None,
                wiki_slug: Some("Recession".to_string()),
                added_at: Utc::now().timestamp(),
            };
            self.db.upsert_ticker(&rec).await?;
        }

        let (poly_res, kalshi_res, gnews_res, cot_results) = tokio::join!(
            polymarket::search_markets(&self.clients, &self.db, "Fed recession inflation", 8),
            kalshi::search_markets(&self.clients, &self.db, "KXFED", 8),
            social::sync_google_news_rss(
                &self.clients,
                &self.db,
                macro_symbol,
                "Federal Reserve OR US recession OR inflation",
                force_refresh,
            ),
            async {
                let mut res = Vec::with_capacity(cftc::MACRO_COT_CONTRACTS.len());
                for (code, name) in cftc::MACRO_COT_CONTRACTS {
                    let r = cftc::sync_cftc_cot(&self.clients, &self.db, code, force_refresh).await;
                    res.push((*code, *name, r));
                }
                res
            }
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
        if let Err(e) = gnews_res {
            errors.push(SourceErrorRecord::new("google_news", e.to_string()));
        }
        let mut cftc_macro_cot = Vec::new();
        for (code, name, res) in cot_results {
            if let Err(e) = res {
                errors.push(SourceErrorRecord::new(
                    format!("cftc_cot:{code}"),
                    format!("{name}: {e}"),
                ));
            }
            if let Ok(rows) = self.db.get_cftc_cot_reports(code, 52).await
                && !rows.is_empty()
            {
                cftc_macro_cot.push(compute_cftc_cot_stats(&rows, code, name));
            }
        }

        let raw_headlines = self
            .db
            .get_recent_text_evidence(macro_symbol, &["google_news"], 8)
            .await?;

        let mut inactive = Vec::new();
        if self.config.finnhub_api_key.is_none() {
            inactive.push("finnhub (set FINNHUB_API_KEY for analyst ratings, earnings forecasts/surprises, quotes, valuation ratios/5y multiples, and company news)");
        }

        Ok(MacroRegimeReport {
            as_of_utc: Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            polymarket_macro,
            kalshi_macro,
            cftc_macro_cot,
            trust_boundary: UNTRUSTED_TEXT_BOUNDARY.to_string(),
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
            // Always refresh market-wide daily snapshots (ApeWisdom top-200 + Finnhub earnings calendar)
            // even when the local watchlist is empty, so ad-hoc tickers accumulate history automatically.
            let (ape_res, mkt_eps_res) = tokio::join!(
                apewisdom::sync_apewisdom_retail_chatter(&self.clients, &self.db, false),
                finnhub::sync_market_earnings_calendar_snapshots(&self.clients, &self.db, false),
            );
            if let Err(e) = ape_res {
                errors.push(SourceErrorRecord::new("apewisdom", e.to_string()));
            }
            if let Err(e) = mkt_eps_res {
                errors.push(SourceErrorRecord::new("finnhub_calendar", e.to_string()));
            }

            let targets: Vec<TickerRecord> = match symbols {
                Some(list) if !list.is_empty() => {
                    let wanted: Vec<String> = list
                        .into_iter()
                        .map(|s| normalize_symbol(&s))
                        .collect::<Result<Vec<_>>>()?;
                    let mut out = Vec::new();
                    for sym in wanted {
                        if let Some(t) = self.db.get_ticker(&sym).await? {
                            out.push(t);
                        } else {
                            out.push(self.add_or_update_ticker(&sym, None).await?);
                        }
                    }
                    out
                }
                _ => user_tickers.clone(),
            };

            if !targets.is_empty() {
                let sym_names: Vec<String> = targets.iter().map(|t| t.symbol.clone()).collect();
                if let Err(e) =
                    finra::sync_finra_short_volume(&self.clients, &self.db, &sym_names, false).await
                {
                    errors.push(SourceErrorRecord::new("finra", e.to_string()));
                }

                for t in &targets {
                    self.sync_ticker_sources_without_finra(t, false, &mut errors)
                        .await;
                    synced.push(t.symbol.clone());
                }
            }
            if let Err(e) = self.db.prune_expired_cache().await {
                tracing::warn!(error = %e, "failed pruning expired HTTP cache entries");
            }
        }

        let (cache_total, cache_active) = self.db.cache_stats().await?;
        let quota_ledger = self.db.quota_list().await?;

        Ok(SyncStatusReport {
            db_path: self
                .config
                .db_path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| DEFAULT_DB_FILENAME.to_string()),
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

    pub(super) async fn sync_ticker_sources(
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
        let gnews_query = if ticker.name != ticker.symbol {
            if ticker.symbol.len() < 3 {
                format!(
                    "\"{}\" ({} OR stock OR earnings)",
                    ticker.name, ticker.symbol
                )
            } else {
                format!("{} {}", ticker.name, ticker.symbol)
            }
        } else {
            format!("{} stock", ticker.symbol)
        };

        let enable_sa = self.config.enable_seeking_alpha;

        let (wiki_res, edgar_res, xbrl_res, gnews_res, yahoo_res, sa_res, ape_res, finnhub_errs) = tokio::join!(
            async {
                if let Some(slug) = &ticker.wiki_slug {
                    let pv_res = wikipedia::sync_wiki_pageviews(
                        &self.clients,
                        &self.db,
                        &ticker.symbol,
                        slug,
                        force_refresh,
                    )
                    .await;
                    if pv_res.is_ok() {
                        // Conditional single-call MediaWiki audit only when pageviews are elevated
                        let since = (Utc::now() - Duration::days(95))
                            .format("%Y-%m-%d")
                            .to_string();
                        if let Ok(daily) = self.db.get_daily_metrics(&ticker.symbol, &since).await {
                            let st = compute_wiki_stats(
                                &daily,
                                Some(slug.clone()),
                                &ticker.symbol,
                                &ticker.name,
                            );
                            let spiking = st.status == MetricStatus::Ok
                                && (st.percentile_90d.unwrap_or(0.0) >= 90.0
                                    || st.ratio_7d_to_90d_median.unwrap_or(0.0) >= 1.75);
                            if spiking
                                && let Err(e) = wikipedia::sync_wiki_spike_audit(
                                    &self.clients,
                                    &self.db,
                                    &ticker.symbol,
                                    slug,
                                    force_refresh,
                                )
                                .await
                            {
                                tracing::warn!(
                                    symbol = %ticker.symbol,
                                    error = %e,
                                    "failed persisting Wikipedia spike audit"
                                );
                            }
                        }
                    }
                    Some(pv_res)
                } else {
                    None
                }
            },
            async {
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
            },
            async {
                if let Some(cik) = &ticker.cik {
                    Some(
                        edgar::sync_xbrl_company_facts(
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
            },
            social::sync_google_news_rss(
                &self.clients,
                &self.db,
                &ticker.symbol,
                &gnews_query,
                force_refresh,
            ),
            social::sync_yahoo_finance_rss(&self.clients, &self.db, &ticker.symbol, force_refresh,),
            async {
                if enable_sa {
                    Some(
                        social::sync_seeking_alpha_rss(
                            &self.clients,
                            &self.db,
                            &ticker.symbol,
                            force_refresh,
                        )
                        .await,
                    )
                } else {
                    None
                }
            },
            apewisdom::sync_apewisdom_retail_chatter(&self.clients, &self.db, force_refresh),
            finnhub::sync_finnhub_for_ticker(
                &self.clients,
                &self.db,
                &ticker.symbol,
                &ticker.name,
                force_refresh,
            )
        );

        if let Some(Err(e)) = wiki_res {
            errors.push(SourceErrorRecord::new("wikipedia", e.to_string()));
        }
        if let Some(Err(e)) = edgar_res {
            errors.push(SourceErrorRecord::new("edgar", e.to_string()));
        }
        if let Some(Err(e)) = xbrl_res {
            errors.push(SourceErrorRecord::new("edgar_xbrl", e.to_string()));
        }
        if let Err(e) = gnews_res {
            errors.push(SourceErrorRecord::new("google_news", e.to_string()));
        }
        if let Err(e) = yahoo_res {
            errors.push(SourceErrorRecord::new("yahoo", e.to_string()));
        }
        if let Some(Err(e)) = sa_res {
            errors.push(SourceErrorRecord::new("seeking_alpha", e.to_string()));
        }
        if let Err(e) = ape_res {
            errors.push(SourceErrorRecord::new("apewisdom", e.to_string()));
        }
        errors.extend(finnhub_errs);
    }
}

fn to_evidence_items(rows: Vec<TextEvidenceRecord>) -> Vec<EvidenceItem> {
    rows.into_iter()
        .map(|r| {
            let date = DateTime::from_timestamp(r.published_at, 0)
                .map(|dt| dt.format("%Y-%m-%d").to_string())
                .unwrap_or_else(|| "unknown".to_string());
            EvidenceItem {
                date,
                source: r.source,
                text: clean_snippet(&r.title_or_text, 220),
                url: None,
            }
        })
        .collect()
}
