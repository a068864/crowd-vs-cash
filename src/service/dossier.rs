use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Duration, Utc};
use serde_json::json;

use crate::db::repo::{TextEvidenceRecord, TickerRecord};
use crate::error::{CvcError, Result, SourceErrorRecord};
use crate::signals::{
    EpsRevisionStats, NewsVelocityStats, RetailChatterStats, ValuationStats,
    append_empirical_flags, apply_wiki_spike_filter, compute_eps_revision_stats,
    compute_news_velocity_stats, compute_retail_chatter_stats, compute_valuation_stats,
};
use crate::sources::clean_snippet;
use crate::sources::polymarket::PredictionMarketCandidate;
use crate::stats::{
    AnalystRatingStats, CompactTable, DossierSnapshot, EarningsStats, FinraShortStats,
    InsiderStats, LinkedMarketStats, MarketQuoteStats, MetricStatus, PredictionMarketsStats,
    RecentFilingsStats, SecFundamentalsStats, WikiStats, append_extended_empirical_flags,
    apply_insider_sync_meta, attach_candidate_markets, compute_analyst_rating_stats,
    compute_earnings_stats, compute_empirical_flags, compute_finra_short_stats,
    compute_insider_stats, compute_prediction_markets_stats, compute_quote_stats,
    compute_scan_changes, compute_sec_fundamentals_stats, compute_wiki_stats, median,
};

use super::markets::MarketDiscoveryOpts;
use super::{
    AttentionDimension, CvcService, MarketContext, NarrativeDimension, TICKER_DOSSIER_SCHEMA,
    TickerDossier, UNTRUSTED_TEXT_BOUNDARY, UntrustedTextBlock, WatchlistScanRow, normalize_symbol,
};

impl CvcService {
    pub async fn analyze_ticker(
        &self,
        raw_symbol: &str,
        force_refresh: bool,
    ) -> Result<TickerDossier> {
        if let Err(e) = self.db.prune_expired_cache().await {
            tracing::warn!(error = %e, "failed pruning expired HTTP cache entries");
        }

        let symbol = normalize_symbol(raw_symbol)?;
        let ticker = match self.db.get_ticker(&symbol).await? {
            Some(t) if t.cik.is_some() && t.wiki_slug.is_some() => t,
            Some(_) | None => self.add_or_update_ticker(&symbol, None).await?,
        };

        let mut errors: Vec<SourceErrorRecord> = Vec::new();
        self.sync_ticker_sources(&ticker, force_refresh, &mut errors)
            .await;

        let mut discovered_candidates: Vec<PredictionMarketCandidate> = Vec::new();
        if self.db.list_event_links(&ticker.symbol).await?.is_empty() {
            let (candidates, pm_errs) = self
                .discover_ticker_prediction_markets(
                    &ticker.symbol,
                    &ticker.name,
                    MarketDiscoveryOpts {
                        venue: "all",
                        limit: 10,
                        min_volume_usd: 1_000.0,
                        max_news_queries: 2,
                        fetch_news_if_empty: false,
                    },
                )
                .await;
            errors.extend(pm_errs);

            discovered_candidates = candidates;
        }

        let mut dossier = self
            .build_ticker_dossier_with_links(&ticker, true, force_refresh, errors)
            .await?;

        if dossier.prediction_markets.linked_count == 0 && !discovered_candidates.is_empty() {
            attach_candidate_markets(&mut dossier.prediction_markets, &discovered_candidates, 5);
        }

        Ok(dossier)
    }

    pub async fn scan_watchlist(
        &self,
        sort_by: &str,
        limit: usize,
    ) -> Result<Vec<WatchlistScanRow>> {
        let tickers = self.list_watchlist().await?;
        let mut rows = Vec::with_capacity(tickers.len());
        let mut scratch_errors = Vec::new();
        let since_date = (Utc::now() - Duration::days(95))
            .format("%Y-%m-%d")
            .to_string();
        let chatter_sync_dates = self
            .db
            .get_retail_chatter_sync_dates("apewisdom", &since_date)
            .await?;
        let ape_synced = !chatter_sync_dates.is_empty()
            || self
                .db
                .cache_get("apewisdom:all-stocks:p1", true)
                .await
                .ok()
                .flatten()
                .is_some();
        let shared = SharedTickerState {
            chatter_sync_dates,
            ape_synced,
        };

        for t in tickers {
            let st = self
                .compute_cached_ticker_state(&t, false, false, &mut scratch_errors, Some(&shared))
                .await?;
            let insider_data_available = st.insiders.status != MetricStatus::Missing;

            rows.push(WatchlistScanRow {
                symbol: t.symbol,
                name: t.name,
                flag_count: st.empirical_flags.len(),
                empirical_flags: st.empirical_flags,
                wiki_status: st.wiki.status,
                wiki_90d_pctl: st.wiki.percentile_90d,
                wiki_7d_vs_90d_ratio: st.wiki.ratio_7d_to_90d_median,
                finra_short_90d_pctl: st.short_volume.percentile_90d,
                finra_short_10d_avg_pct: st.short_volume.avg_10d_short_pct,
                insider_discretionary_buys_usd_90d: insider_data_available
                    .then_some(st.insiders.discretionary_buys.total_usd),
                insider_other_sells_usd_90d: insider_data_available
                    .then_some(st.insiders.other_sells.total_usd),
                insider_10b5_1_sells_usd_90d: insider_data_available
                    .then_some(st.insiders.plan_10b5_1_sells.total_usd),
                analyst_buy_pct: st.analyst_ratings.buy_pct,
                analyst_count: st.analyst_ratings.total_analysts,
                news_vel_90d_pctl: st.news_velocity.percentile_90d,
                retail_chatter_rank: st.retail_chatter.rank,
                pe_ttm: st.valuation.pe_ttm,
                fcf_yield_pct: st.valuation.fcf_yield_pct,
                max_odds_delta_7d_pp: st.prediction_markets.max_abs_delta_7d_pp,
            });
        }

        match sort_by.trim().to_lowercase().as_str() {
            "wiki_pct_desc" => sort_rows_by_f64(&mut rows, |r| r.wiki_90d_pctl, -1.0, true),
            "short_pct_desc" => sort_rows_by_f64(&mut rows, |r| r.finra_short_90d_pctl, -1.0, true),
            "insider_buys_desc" => sort_rows_by_f64(
                &mut rows,
                |r| r.insider_discretionary_buys_usd_90d,
                -1.0,
                true,
            ),
            "odds_move_desc" => sort_rows_by_f64(&mut rows, |r| r.max_odds_delta_7d_pp, -1.0, true),
            "analyst_buy_desc" => sort_rows_by_f64(&mut rows, |r| r.analyst_buy_pct, -1.0, true),
            "analyst_buy_asc" => sort_rows_by_f64(&mut rows, |r| r.analyst_buy_pct, 101.0, false),
            "news_vel_desc" => sort_rows_by_f64(&mut rows, |r| r.news_vel_90d_pctl, -1.0, true),
            "pe_asc" => sort_rows_by_f64(&mut rows, |r| r.pe_ttm, f64::INFINITY, false),
            "fcf_yield_desc" => sort_rows_by_f64(&mut rows, |r| r.fcf_yield_pct, -999.0, true),
            "flag_count" => rows.sort_by(|a, b| {
                b.flag_count
                    .cmp(&a.flag_count)
                    .then_with(|| a.symbol.cmp(&b.symbol))
            }),
            other => {
                return Err(CvcError::InvalidArg(format!(
                    "unsupported sort_by '{other}'; expected flag_count, wiki_pct_desc, news_vel_desc, short_pct_desc, insider_buys_desc, odds_move_desc, analyst_buy_desc, analyst_buy_asc, pe_asc, or fcf_yield_desc"
                )));
            }
        }

        rows.truncate(limit.clamp(1, 100));
        Ok(rows)
    }

    async fn compute_cached_ticker_state(
        &self,
        ticker: &TickerRecord,
        refresh_links: bool,
        force_refresh_links: bool,
        errors: &mut Vec<SourceErrorRecord>,
        shared: Option<&SharedTickerState>,
    ) -> Result<ComputedTickerState> {
        let since_date = (Utc::now() - Duration::days(95))
            .format("%Y-%m-%d")
            .to_string();
        let daily = self
            .db
            .get_daily_metrics(&ticker.symbol, &since_date)
            .await?;

        let now_ts = Utc::now().timestamp();
        let since_90d_ts = now_ts - 90 * 86_400;

        let mut wiki = compute_wiki_stats(
            &daily,
            ticker.wiki_slug.clone(),
            &ticker.symbol,
            &ticker.name,
        );
        let wiki_audit = self.db.get_wiki_spike_audit(&ticker.symbol).await?;
        let short_volume = compute_finra_short_stats(&daily);

        let txs = self
            .db
            .get_insider_transactions(&ticker.symbol, &since_date)
            .await?;
        let mut insiders =
            compute_insider_stats(&txs, ticker.cik.is_some(), short_volume.sample_days);
        let meta = self.db.get_insider_sync_meta(&ticker.symbol).await?;
        apply_insider_sync_meta(&mut insiders, meta.as_ref());

        let links = self.db.list_event_links(&ticker.symbol).await?;
        let mut linked_market_rows = Vec::new();
        for link in &links {
            let opt = if refresh_links {
                self.refresh_single_link(link, force_refresh_links, errors)
                    .await
            } else {
                self.build_cached_link_stats(link).await
            };
            if let Some(st) = opt {
                linked_market_rows.push(st);
            }
        }
        let prediction_markets = compute_prediction_markets_stats(&linked_market_rows);

        let quote_rec = self.db.get_market_quote(&ticker.symbol).await?;
        let quote = compute_quote_stats(quote_rec.as_ref());

        let recs = self
            .db
            .get_analyst_recommendations(&ticker.symbol, 6)
            .await?;
        let analyst_ratings = compute_analyst_rating_stats(&recs);

        let earn_rows = self.db.get_earnings_records(&ticker.symbol).await?;
        let earnings = compute_earnings_stats(&earn_rows);

        let target_period = earnings
            .upcoming
            .as_ref()
            .map(|u| match (u.year, u.quarter) {
                (Some(y), Some(q)) => format!("{y}Q{q}"),
                _ => u.date.clone(),
            });
        let snaps = if let Some(tp) = target_period.as_deref() {
            self.db
                .get_eps_estimate_snapshots(&ticker.symbol, tp)
                .await
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let eps_revisions = compute_eps_revision_stats(&snaps, target_period.as_deref());

        let q_rows = self.db.get_sec_xbrl_quarters(&ticker.symbol, 25).await?;
        let val_cache = self.db.get_company_valuation(&ticker.symbol).await?;
        let sec_fundamentals = compute_sec_fundamentals_stats(&q_rows);
        let valuation = compute_valuation_stats(quote_rec.as_ref(), val_cache.as_ref(), &q_rows);

        let raw_filings = self
            .db
            .get_recent_text_evidence(&ticker.symbol, &["sec_filing"], 8)
            .await?;
        let filing_dates_items: Vec<(String, String)> = raw_filings
            .iter()
            .filter_map(|r| {
                let d = DateTime::from_timestamp(r.published_at, 0)?
                    .format("%Y-%m-%d")
                    .to_string();
                Some((d, r.title_or_text.clone()))
            })
            .collect();
        let recent_filings = build_recent_filings_stats(raw_filings);

        let raw_finnhub_news = self
            .db
            .get_text_evidence_since(&ticker.symbol, &["finnhub"], since_90d_ts, 3000)
            .await?;
        let (vel_rows, vel_source) = if !raw_finnhub_news.is_empty() {
            (raw_finnhub_news, "finnhub")
        } else {
            (
                self.db
                    .get_text_evidence_since(
                        &ticker.symbol,
                        &["yahoo", "seeking_alpha", "google_news"],
                        since_90d_ts,
                        1000,
                    )
                    .await?,
                "rss_local",
            )
        };
        let news_velocity = compute_news_velocity_stats(
            &vel_rows,
            vel_source,
            &ticker.symbol,
            &ticker.name,
            &filing_dates_items,
            now_ts,
        );

        let chatter_rows = self
            .db
            .get_retail_chatter_daily(&ticker.symbol, &since_date)
            .await?;
        let (chatter_sync_dates, ape_synced) = if let Some(shared) = shared {
            (shared.chatter_sync_dates.clone(), shared.ape_synced)
        } else {
            let dates = self
                .db
                .get_retail_chatter_sync_dates("apewisdom", &since_date)
                .await?;
            let synced = !dates.is_empty()
                || self
                    .db
                    .cache_get("apewisdom:all-stocks:p1", true)
                    .await
                    .ok()
                    .flatten()
                    .is_some();
            (dates, synced)
        };
        let retail_chatter =
            compute_retail_chatter_stats(&chatter_rows, &chatter_sync_dates, ape_synced);

        let upcoming_earnings_date = earnings.upcoming.as_ref().map(|u| u.date.as_str());
        let has_fin_comove = detect_financial_co_movement(
            &daily,
            quote_rec.as_ref(),
            &news_velocity,
            &filing_dates_items,
            upcoming_earnings_date,
            wiki.as_of.as_deref(),
        );
        apply_wiki_spike_filter(&mut wiki, wiki_audit.as_ref(), has_fin_comove);

        let mut empirical_flags =
            compute_empirical_flags(&wiki, &short_volume, &insiders, &prediction_markets);
        append_extended_empirical_flags(&mut empirical_flags, Some(&analyst_ratings));
        append_empirical_flags(
            &mut empirical_flags,
            &news_velocity,
            &retail_chatter,
            Some(&valuation),
            Some(&eps_revisions),
        );

        Ok(ComputedTickerState {
            wiki,
            news_velocity,
            retail_chatter,
            insiders,
            short_volume,
            prediction_markets,
            linked_market_rows,
            quote,
            valuation,
            analyst_ratings,
            eps_revisions,
            earnings,
            sec_fundamentals,
            recent_filings,
            empirical_flags,
        })
    }

    pub async fn build_ticker_dossier(
        &self,
        ticker: &TickerRecord,
        force_refresh: bool,
        errors: Vec<SourceErrorRecord>,
    ) -> Result<TickerDossier> {
        self.build_ticker_dossier_with_links(ticker, force_refresh, force_refresh, errors)
            .await
    }

    async fn build_ticker_dossier_with_links(
        &self,
        ticker: &TickerRecord,
        refresh_links: bool,
        force_refresh_links: bool,
        mut errors: Vec<SourceErrorRecord>,
    ) -> Result<TickerDossier> {
        let as_of_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let st = self
            .compute_cached_ticker_state(
                ticker,
                refresh_links,
                force_refresh_links,
                &mut errors,
                None,
            )
            .await?;

        // Dimension 2 (metadata) + Untrusted Text block (placed last)
        let raw_headlines = self
            .db
            .get_recent_text_evidence(
                &ticker.symbol,
                &["finnhub", "yahoo", "seeking_alpha", "google_news"],
                24,
            )
            .await?;

        let (headlines_table, headlines_deduped, latest_text_date, all_sources) =
            build_untrusted_text_table(raw_headlines, "H", 12);

        let total_kept = headlines_table.rows.len();
        let (nar_status, nar_reason) = if total_kept >= 3 {
            (MetricStatus::Ok, None)
        } else if total_kept > 0 {
            (
                MetricStatus::Thin,
                Some(format!("only {total_kept} headlines cached")),
            )
        } else {
            (
                MetricStatus::Missing,
                Some("no headlines cached".to_string()),
            )
        };

        let narrative = NarrativeDimension {
            status: nar_status,
            reason: nar_reason,
            as_of: latest_text_date,
            headlines_count: headlines_table.rows.len(),
            headlines_deduped,
            sources: all_sources.into_iter().collect(),
        };

        let untrusted_text = UntrustedTextBlock {
            trust_boundary: UNTRUSTED_TEXT_BOUNDARY.to_string(),
            headlines: headlines_table,
        };

        let mut linked_prob_map = BTreeMap::new();
        for m in &st.linked_market_rows {
            if let Some(p) = m.yes_prob_pct {
                linked_prob_map.insert(format!("{}:{}", m.venue, m.external_id), p);
            }
        }
        let curr_snapshot = DossierSnapshot {
            scanned_at_utc: as_of_utc.clone(),
            empirical_flags: st.empirical_flags.clone(),
            quote_price_usd: st.quote.price_usd,
            wiki_percentile_90d: st.wiki.percentile_90d,
            wiki_ratio_7d_to_90d_median: st.wiki.ratio_7d_to_90d_median,
            finra_short_percentile_90d: st.short_volume.percentile_90d,
            finra_short_10d_avg_pct: st.short_volume.avg_10d_short_pct,
            insider_discretionary_buys_usd: Some(st.insiders.discretionary_buys.total_usd),
            insider_discretionary_buyers: Some(st.insiders.discretionary_buys.distinct_insiders),
            insider_other_sells_usd: Some(st.insiders.other_sells.total_usd),
            insider_plan_10b5_1_sells_usd: Some(st.insiders.plan_10b5_1_sells.total_usd),
            analyst_buy_pct: st.analyst_ratings.buy_pct,
            news_velocity_pctl_90d: st.news_velocity.percentile_90d,
            pe_ttm: st.valuation.pe_ttm,
            fcf_yield_pct: st.valuation.fcf_yield_pct,
            retail_chatter_rank: st.retail_chatter.rank,
            linked_market_yes_prob_pct: linked_prob_map,
        };

        let changes_since_last_scan =
            match self.db.get_latest_dossier_snapshot(&ticker.symbol).await? {
                Some(prev_rec) => serde_json::from_str::<DossierSnapshot>(&prev_rec.snapshot_json)
                    .ok()
                    .map(|prev_snap| compute_scan_changes(&prev_snap, &curr_snapshot)),
                None => None,
            };

        let should_persist = changes_since_last_scan
            .as_ref()
            .map(|diff| !diff.unchanged)
            .unwrap_or(true);
        if should_persist
            && let Ok(snap_json) = serde_json::to_string(&curr_snapshot)
            && let Err(e) = self
                .db
                .insert_dossier_snapshot(
                    &ticker.symbol,
                    &as_of_utc,
                    TICKER_DOSSIER_SCHEMA,
                    &snap_json,
                )
                .await
        {
            tracing::warn!(symbol = %ticker.symbol, error = %e, "failed persisting dossier snapshot");
        }

        Ok(TickerDossier {
            schema: TICKER_DOSSIER_SCHEMA.to_string(),
            symbol: ticker.symbol.clone(),
            name: ticker.name.clone(),
            cik: ticker.cik.clone(),
            as_of_utc,
            empirical_flags: st.empirical_flags,
            changes_since_last_scan,
            attention: AttentionDimension {
                wikipedia: st.wiki,
                news_velocity: st.news_velocity,
                retail_chatter: st.retail_chatter,
            },
            narrative,
            insiders: st.insiders,
            short_volume: st.short_volume,
            prediction_markets: st.prediction_markets,
            market_context: MarketContext {
                quote: st.quote,
                valuation: st.valuation,
                analyst_ratings: st.analyst_ratings,
                eps_revisions: st.eps_revisions,
                earnings: st.earnings,
                sec_fundamentals: st.sec_fundamentals,
                recent_filings: st.recent_filings,
            },
            source_errors: errors,
            untrusted_text,
        })
    }
}

fn build_recent_filings_stats(rows: Vec<TextEvidenceRecord>) -> RecentFilingsStats {
    if rows.is_empty() {
        return RecentFilingsStats {
            status: MetricStatus::Missing,
            reason: Some("no recent material SEC filings cached".to_string()),
            as_of: None,
            items: None,
        };
    }

    let mut table_rows = Vec::with_capacity(rows.len());
    let mut latest_date: Option<String> = None;
    for r in rows {
        let date = DateTime::from_timestamp(r.published_at, 0)
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| "unknown".to_string());
        if latest_date.is_none() && date != "unknown" {
            latest_date = Some(date.clone());
        }
        table_rows.push(vec![
            json!(date),
            json!(clean_snippet(&r.title_or_text, 200)),
        ]);
    }

    RecentFilingsStats {
        status: MetricStatus::Ok,
        reason: None,
        as_of: latest_date,
        items: Some(CompactTable::new(&["date", "summary"], table_rows)),
    }
}

/// Deterministically sanitizes (strips HTML & URLs), deduplicates, and assigns stable IDs (`H1..`)
/// to untrusted headlines, returning a columnar `CompactTable`.
pub fn build_untrusted_text_table(
    mut rows: Vec<TextEvidenceRecord>,
    id_prefix: &str,
    max_items: usize,
) -> (CompactTable, usize, Option<String>, BTreeSet<String>) {
    // Deterministic ordering: newest first, preferring direct feeds over Google News syndication, then id
    rows.sort_by(|a, b| {
        b.published_at
            .cmp(&a.published_at)
            .then_with(|| source_rank(&a.source).cmp(&source_rank(&b.source)))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut kept_rows: Vec<Vec<serde_json::Value>> = Vec::new();
    let mut seen_token_sets: Vec<(String, BTreeSet<String>)> = Vec::new();
    let mut deduped = 0usize;
    let mut latest_date: Option<String> = None;
    let mut sources: BTreeSet<String> = BTreeSet::new();

    for r in rows {
        let cleaned = clean_snippet(&r.title_or_text, 220);
        if cleaned.is_empty() {
            continue;
        }

        let (norm, tok_set) =
            crate::sources::normalize_headline_tokens(&cleaned, None, None, false);
        if norm.is_empty() {
            continue;
        }

        let is_dup = seen_token_sets.iter().any(|(prev_norm, prev_set)| {
            crate::sources::is_duplicate_headline(
                prev_norm, prev_set, &norm, &tok_set, 0.75, 1, None,
            )
        });
        if is_dup {
            deduped += 1;
            continue;
        }

        if kept_rows.len() >= max_items {
            break;
        }

        let date = DateTime::from_timestamp(r.published_at, 0)
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| "unknown".to_string());
        if date != "unknown" {
            latest_date = match latest_date {
                Some(cur) if cur >= date => Some(cur),
                _ => Some(date.clone()),
            };
        }
        sources.insert(r.source.clone());
        seen_token_sets.push((norm, tok_set));

        let stable_id = format!("{id_prefix}{}", kept_rows.len() + 1);
        kept_rows.push(vec![
            json!(stable_id),
            json!(date),
            json!(r.source),
            json!(cleaned),
        ]);
    }

    let table = CompactTable::new(&["id", "date", "source", "text"], kept_rows);
    (table, deduped, latest_date, sources)
}

fn source_rank(src: &str) -> u8 {
    match src {
        "finnhub" => 0,
        "yahoo" => 1,
        "seeking_alpha" => 2,
        "google_news" => 3,
        _ => 4,
    }
}

struct SharedTickerState {
    chatter_sync_dates: Vec<String>,
    ape_synced: bool,
}

struct ComputedTickerState {
    wiki: WikiStats,
    news_velocity: NewsVelocityStats,
    retail_chatter: RetailChatterStats,
    insiders: InsiderStats,
    short_volume: FinraShortStats,
    prediction_markets: PredictionMarketsStats,
    linked_market_rows: Vec<LinkedMarketStats>,
    quote: MarketQuoteStats,
    valuation: ValuationStats,
    analyst_ratings: AnalystRatingStats,
    eps_revisions: EpsRevisionStats,
    earnings: EarningsStats,
    sec_fundamentals: SecFundamentalsStats,
    recent_filings: RecentFilingsStats,
    empirical_flags: Vec<String>,
}

fn detect_financial_co_movement(
    daily: &[crate::db::repo::DailyMetricRow],
    quote: Option<&crate::db::repo::MarketQuoteRecord>,
    news_vel: &NewsVelocityStats,
    filing_dates_items: &[(String, String)],
    upcoming_earnings_date: Option<&str>,
    wiki_as_of: Option<&str>,
) -> bool {
    let Some(anchor_date) =
        wiki_as_of.and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
    else {
        return false;
    };
    let near_anchor = |date: chrono::NaiveDate| (anchor_date - date).num_days().abs() <= 3;

    // 1. Trading volume surge: latest FINRA total volume >= 1.5x 90d median
    let vols: Vec<f64> = daily
        .iter()
        .filter_map(|r| r.finra_total_vol.filter(|v| *v > 0.0))
        .collect();
    let latest_vol = daily
        .iter()
        .rev()
        .find(|r| r.finra_total_vol.is_some_and(|v| v > 0.0));
    if let (Some(latest), Some(med_vol)) = (latest_vol, median(&vols))
        && chrono::NaiveDate::parse_from_str(&latest.trade_date, "%Y-%m-%d").is_ok_and(near_anchor)
        && med_vol > 0.0
        && latest.finra_total_vol.unwrap_or(0.0) >= 1.5 * med_vol
    {
        return true;
    }

    // 2. Price volatility move: |change_pct| >= 3.0%
    if quote.is_some_and(|q| {
        q.change_pct.is_some_and(|c| c.abs() >= 3.0)
            && q.quote_ts
                .and_then(|ts| DateTime::from_timestamp(ts, 0))
                .is_some_and(|ts| near_anchor(ts.date_naive()))
    }) {
        return true;
    }

    // 3. Elevated catalyst-driven financial news velocity (ignore pure obituary/cultural or non-catalyst chatter)
    if news_vel.percentile_90d.map(|p| p >= 85.0).unwrap_or(false)
        && news_vel.dominant_event_type.as_deref() != Some("executive_obituary_cultural")
        && news_vel.catalyst_share_pct.unwrap_or(0.0) >= 40.0
        && news_vel
            .as_of
            .as_deref()
            .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
            .is_some_and(near_anchor)
    {
        return true;
    }

    // 4. Material 8-K filed within ±3 days
    for (f_date, text) in filing_dates_items {
        if text.starts_with("8-K")
            && let Ok(fd) = chrono::NaiveDate::parse_from_str(f_date, "%Y-%m-%d")
            && (anchor_date - fd).num_days().abs() <= 3
        {
            return true;
        }
    }

    // 5. Upcoming earnings release within 7 calendar days
    if let Some(ed_str) = upcoming_earnings_date
        && let Ok(ed) = chrono::NaiveDate::parse_from_str(ed_str, "%Y-%m-%d")
    {
        let diff = (ed - anchor_date).num_days();
        if (0..=7).contains(&diff) {
            return true;
        }
    }

    false
}

fn sort_rows_by_f64(
    rows: &mut [WatchlistScanRow],
    key: impl Fn(&WatchlistScanRow) -> Option<f64>,
    missing_sentinel: f64,
    descending: bool,
) {
    rows.sort_by(|a, b| {
        let av = key(a).unwrap_or(missing_sentinel);
        let bv = key(b).unwrap_or(missing_sentinel);
        let ord = av.partial_cmp(&bv).unwrap_or(std::cmp::Ordering::Equal);
        if descending { ord.reverse() } else { ord }
    });
}
