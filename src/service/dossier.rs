use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Days, Duration, NaiveDate, Utc};
use serde_json::json;

use crate::db::repo::{
    FilingTextDiffRecord, MarketQuoteRecord, SecXbrlQuarterRecord, TextEvidenceRecord, TickerRecord,
};
use crate::error::{CvcError, Result, SourceErrorRecord};
use crate::sources::{clean_snippet, headline_matches_ticker};
use crate::stats::{
    AnalystRatingStats, CapitalInput, CapitalStats, CompactTable, EarningsStats,
    EmpiricalFlagInputs, EpsRevisionStats, ExpectationsStats, FinraShortStats, ForensicsInput,
    ForensicsStats, InsiderStats, IssuerClass, LinkedMarketStats, MarketQuoteStats, MetricStatus,
    MetricValue, NewsVelocityStats, PredictionMarketsStats, RecentFilingsStats, RetailChatterStats,
    STORY_CLUSTER_CONTAINMENT_THRESHOLD, STORY_CLUSTER_JACCARD_THRESHOLD, STORY_CLUSTER_MIN_TOKENS,
    STORY_CLUSTER_WINDOW_SECS, SecFundamentalsStats, SnapshotDiff, SnapshotDiffReport,
    SnapshotDiffStatus, ValuationStats, WikiStats, apply_insider_sync_meta,
    apply_wiki_spike_filter, compute_analyst_rating_stats, compute_capital, compute_earnings_stats,
    compute_eps_revision_stats, compute_expectations, compute_finra_short_stats, compute_forensics,
    compute_insider_stats, compute_news_velocity_stats, compute_prediction_markets_stats,
    compute_quote_stats, compute_retail_chatter_stats, compute_sec_fundamentals_stats,
    compute_valuation_stats_for_issuer, compute_wiki_stats, detect_financial_co_movement,
    diff_snapshots, evaluate_empirical_flags, extract_publisher_name, fcf_cagr_5y, fcf_provenance,
    ttm_fcf_usd,
};

use super::{
    AttentionDimension, CvcService, FilingTextDiffSummary, FundamentalContext, MarketContext,
    NarrativeDimension, SnapshotMetrics, TICKER_DOSSIER_SCHEMA, TickerDossier, TickerSnapshot,
    UNTRUSTED_TEXT_BOUNDARY, UntrustedTextBlock, WatchlistScanRow, normalize_symbol,
};

/// Computes the three fundamental stat blocks shared by the dossier and the
/// standalone `get_fundamental_forensics` reader.
fn compute_fundamental_stats(
    market_cap_usd: Option<f64>,
    quote_rec: Option<&MarketQuoteRecord>,
    q_rows: &[SecXbrlQuarterRecord],
    issuer_class: IssuerClass,
    cik: Option<&str>,
    hy_oas_pct: Option<f64>,
    ig_oas_pct: Option<f64>,
) -> (ForensicsStats, MetricValue<ExpectationsStats>, CapitalStats) {
    let forensics = compute_forensics(ForensicsInput {
        rows: q_rows,
        issuer: issuer_class,
        cik,
    });
    // Match equity valuation (market cap) to levered equity FCF (OCF - |CapEx|)
    // and equity hurdle rates (10%/12%).
    let expectations = compute_expectations(
        market_cap_usd,
        ttm_fcf_usd(q_rows),
        fcf_cagr_5y(q_rows),
        issuer_class,
        fcf_provenance(q_rows, cik),
    );
    let capital = compute_capital(CapitalInput {
        quote: quote_rec,
        rows: q_rows,
        issuer: issuer_class,
        cik,
        hy_oas_pct,
        ig_oas_pct,
    });
    (forensics, expectations, capital)
}

fn build_filing_diff_summaries(rows: Vec<FilingTextDiffRecord>) -> Vec<FilingTextDiffSummary> {
    rows.into_iter()
        .map(|r| FilingTextDiffSummary {
            form: r.form,
            period_key: r.period_key,
            item_code: r.item_code,
            filing_date: r.filing_date,
            accession_no: r.accession_no,
            prev_accession: r.prev_accession,
            added_paragraphs: r.added_paragraphs,
            removed_paragraphs: r.removed_paragraphs,
            jaccard_churn: r.jaccard_churn,
            risk_keywords: r.risk_keywords,
            excerpt: r.excerpt,
            extraction_confidence: r.extraction_confidence,
        })
        .collect()
}

impl CvcService {
    pub async fn analyze_ticker(
        &self,
        raw_symbol: &str,
        force_refresh: bool,
    ) -> Result<TickerDossier> {
        if force_refresh {
            self.prune_stale_rows().await;
        }

        let symbol = normalize_symbol(raw_symbol)?;
        let mut ticker = match self.db.get_ticker(&symbol).await? {
            Some(t) if t.cik.is_some() && t.wiki_slug.is_some() => t,
            Some(_) | None => self.add_or_update_ticker(&symbol, None).await?,
        };

        let mut errors: Vec<SourceErrorRecord> = Vec::new();
        self.sync_ticker_sources(&mut ticker, force_refresh, &mut errors)
            .await;

        self.build_ticker_dossier_with_links(&ticker, true, force_refresh, errors)
            .await
    }

    pub async fn get_ticker_diff(
        &self,
        raw_symbol: &str,
        since: Option<&str>,
    ) -> Result<SnapshotDiffReport> {
        let symbol = normalize_symbol(raw_symbol)?;
        let (since, baseline) = parse_snapshot_since(since)?;
        let Some(current_record) = self.db.get_latest_snapshot(&symbol).await? else {
            return Ok(SnapshotDiffReport {
                symbol,
                since,
                status: SnapshotDiffStatus::NoSnapshots,
                current_snapshot_date: None,
                baseline_snapshot_date: None,
                diff: None,
            });
        };
        let current = TickerSnapshot::from_record(current_record)?;
        let current_date = NaiveDate::parse_from_str(&current.snapshot_date, "%Y-%m-%d")
            .map_err(|_| CvcError::InvalidArg("stored snapshot has an invalid date".to_string()))?;
        let previous_record = match baseline {
            SnapshotSince::Last => {
                self.db
                    .get_previous_snapshot(&symbol, &current.snapshot_date)
                    .await?
            }
            SnapshotSince::Days(days) => {
                if let Some(target_date) = current_date.checked_sub_days(Days::new(days)) {
                    let target = target_date.format("%Y-%m-%d").to_string();
                    self.db.get_snapshot_on_or_before(&symbol, &target).await?
                } else {
                    None
                }
            }
            SnapshotSince::Date(date) if date >= current_date => None,
            SnapshotSince::Date(date) => {
                let target = date.format("%Y-%m-%d").to_string();
                self.db.get_snapshot_on_or_before(&symbol, &target).await?
            }
        };
        let Some(previous_record) = previous_record else {
            return Ok(SnapshotDiffReport {
                symbol,
                since,
                status: SnapshotDiffStatus::NoBaseline,
                current_snapshot_date: Some(current.snapshot_date),
                baseline_snapshot_date: None,
                diff: None,
            });
        };
        let previous = TickerSnapshot::from_record(previous_record)?;
        let baseline_snapshot_date = previous.snapshot_date.clone();
        let diff = diff_snapshots(&previous, &current);
        Ok(SnapshotDiffReport {
            symbol,
            since,
            status: SnapshotDiffStatus::Ready,
            current_snapshot_date: Some(current.snapshot_date),
            baseline_snapshot_date: Some(baseline_snapshot_date),
            diff: Some(diff),
        })
    }

    /// Read-only fundamental forensics reader (DB only, no network): XBRL accounting
    /// forensics, reverse-DCF expectations, capital deployment, and filing text diffs.
    pub async fn get_fundamental_forensics(&self, raw_symbol: &str) -> Result<FundamentalContext> {
        let symbol = normalize_symbol(raw_symbol)?;
        let ticker = self.db.get_ticker(&symbol).await?.ok_or_else(|| {
            CvcError::InvalidArg(format!(
                "unknown ticker '{symbol}'; add it to the watchlist first"
            ))
        })?;
        let q_rows = self.db.get_sec_xbrl_quarters(&ticker.symbol, 32).await?;
        let quote_rec = self.db.get_market_quote(&ticker.symbol).await?;
        let val_cache = self.db.get_company_valuation(&ticker.symbol).await?;
        let issuer_class = self
            .db
            .get_issuer_class(&ticker.symbol)
            .await?
            .and_then(|label| IssuerClass::from_label(&label))
            .unwrap_or_default();
        let valuation = compute_valuation_stats_for_issuer(
            quote_rec.as_ref(),
            val_cache.as_ref(),
            &q_rows,
            issuer_class,
        );
        let (hy_oas_pct, ig_oas_pct) = self.latest_credit_spreads().await?;
        let (forensics, expectations, capital) = compute_fundamental_stats(
            valuation.market_cap_usd,
            quote_rec.as_ref(),
            &q_rows,
            issuer_class,
            ticker.cik.as_deref(),
            hy_oas_pct,
            ig_oas_pct,
        );
        let diff_rows = self.db.list_filing_text_diffs(&ticker.symbol, 6).await?;
        Ok(FundamentalContext {
            issuer_class,
            forensics,
            expectations,
            capital,
            filing_text_diffs: build_filing_diff_summaries(diff_rows),
        })
    }

    /// Latest cached FRED credit spreads feeding refinancing stress tiers (guarded to <=21d fresh).
    async fn latest_credit_spreads(&self) -> Result<(Option<f64>, Option<f64>)> {
        let today = Utc::now().date_naive();
        let since = (today - Duration::days(21))
            .format("%Y-%m-%d")
            .to_string();
        let latest = |rows: Vec<crate::db::repo::MacroSeriesObservationRecord>| {
            rows.last().map(|r| r.value).filter(|v| v.is_finite())
        };
        let hy = self
            .db
            .get_macro_series_observations("BAMLH0A0HYM2", &since)
            .await
            .map_or(None, latest);
        let ig = self
            .db
            .get_macro_series_observations("BAMLC0A0CM", &since)
            .await
            .map_or(None, latest);
        Ok((hy, ig))
    }

    pub async fn get_watchlist_diff(&self, since: Option<&str>) -> Result<Vec<SnapshotDiffReport>> {
        parse_snapshot_since(since)?;
        let tickers = self.list_watchlist().await?;
        let mut reports = Vec::with_capacity(tickers.len());
        for ticker in tickers {
            reports.push(self.get_ticker_diff(&ticker.symbol, since).await?);
        }
        Ok(reports)
    }

    /// Linked prediction-market titles keyed by the snapshot metric key
    /// (`venue:external_id`) so diff views can show full contract questions.
    pub async fn get_market_titles(&self, raw_symbol: &str) -> Result<BTreeMap<String, String>> {
        let symbol = normalize_symbol(raw_symbol)?;
        let links = self.db.list_event_links(&symbol).await?;
        Ok(links
            .into_iter()
            .filter(|link| !link.title.trim().is_empty())
            .map(|link| (format!("{}:{}", link.venue, link.external_id), link.title))
            .collect())
    }

    pub async fn scan_watchlist(
        &self,
        sort_by: &str,
        limit: usize,
    ) -> Result<Vec<WatchlistScanRow>> {
        let tickers = self.list_watchlist().await?;
        let mut rows = Vec::with_capacity(tickers.len());
        let mut scratch_errors = Vec::new();
        let shared = self.load_shared_ticker_state().await?;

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
            "wiki_pct_desc" => sort_rows_by_f64(&mut rows, |r| r.wiki_90d_pctl, true),
            "short_pct_desc" => sort_rows_by_f64(&mut rows, |r| r.finra_short_90d_pctl, true),
            "insider_buys_desc" => {
                sort_rows_by_f64(&mut rows, |r| r.insider_discretionary_buys_usd_90d, true);
            }
            "odds_move_desc" => sort_rows_by_f64(&mut rows, |r| r.max_odds_delta_7d_pp, true),
            "analyst_buy_desc" => sort_rows_by_f64(&mut rows, |r| r.analyst_buy_pct, true),
            "analyst_buy_asc" => sort_rows_by_f64(&mut rows, |r| r.analyst_buy_pct, false),
            "news_vel_desc" => sort_rows_by_f64(&mut rows, |r| r.news_vel_90d_pctl, true),
            "pe_asc" => sort_rows_by_f64(&mut rows, |r| r.pe_ttm, false),
            "fcf_yield_desc" => sort_rows_by_f64(&mut rows, |r| r.fcf_yield_pct, true),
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

    async fn load_apewisdom_sync_state(&self, since_date: &str) -> Result<(Vec<String>, bool)> {
        let dates = self
            .db
            .get_retail_chatter_sync_dates("apewisdom", since_date)
            .await?;
        let today = Utc::now().format("%Y-%m-%d").to_string();
        let synced = !dates.is_empty()
            || self
                .db
                .cache_get(&format!("apewisdom:all-stocks:{today}:p1"), false)
                .await
                .ok()
                .flatten()
                .is_some();
        Ok((dates, synced))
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

        let insider_since_date = (Utc::now() - Duration::days(90))
            .format("%Y-%m-%d")
            .to_string();
        let txs = self
            .db
            .get_insider_transactions(&ticker.symbol, &insider_since_date)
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

        let q_rows = self.db.get_sec_xbrl_quarters(&ticker.symbol, 32).await?;
        let val_cache = self.db.get_company_valuation(&ticker.symbol).await?;
        let sec_fundamentals = compute_sec_fundamentals_stats(&q_rows);
        let issuer_class = self
            .db
            .get_issuer_class(&ticker.symbol)
            .await?
            .and_then(|label| IssuerClass::from_label(&label))
            .unwrap_or_default();
        let valuation = compute_valuation_stats_for_issuer(
            quote_rec.as_ref(),
            val_cache.as_ref(),
            &q_rows,
            issuer_class,
        );
        let (hy_oas_pct, ig_oas_pct) = self.latest_credit_spreads().await?;
        let (forensics, expectations, capital) = compute_fundamental_stats(
            valuation.market_cap_usd,
            quote_rec.as_ref(),
            &q_rows,
            issuer_class,
            ticker.cik.as_deref(),
            hy_oas_pct,
            ig_oas_pct,
        );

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
        let rss_sources = self.config.rss_news_sources();
        let (raw_vel_rows, vel_source) = if raw_finnhub_news.is_empty() {
            (
                self.db
                    .get_text_evidence_since(&ticker.symbol, rss_sources, since_90d_ts, 1000)
                    .await?,
                "rss_local",
            )
        } else {
            (raw_finnhub_news, "finnhub")
        };
        let vel_rows: Vec<TextEvidenceRecord> = raw_vel_rows
            .into_iter()
            .filter(|r| {
                headline_matches_ticker(&r.title_or_text, &ticker.symbol, Some(&ticker.name))
            })
            .collect();
        let news_velocity = compute_news_velocity_stats(
            &vel_rows,
            vel_source,
            &ticker.symbol,
            &ticker.name,
            &filing_dates_items,
            now_ts,
            Some(ticker.added_at),
        );

        let chatter_rows = self
            .db
            .get_retail_chatter_daily(&ticker.symbol, &since_date)
            .await?;
        let (chatter_sync_dates, ape_synced) = if let Some(shared) = shared {
            (shared.chatter_sync_dates.clone(), shared.ape_synced)
        } else {
            self.load_apewisdom_sync_state(&since_date).await?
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

        let today_str = Utc::now().date_naive().format("%Y-%m-%d").to_string();
        let insider_flag_reference = daily
            .last()
            .map(|row| row.trade_date.clone())
            .map(|d| if d > today_str { d } else { today_str.clone() })
            .or(Some(today_str));
        let empirical_flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
            wiki: Some(&wiki),
            finra: Some(&short_volume),
            insiders: Some(&insiders),
            prediction_markets: Some(&prediction_markets),
            analyst_ratings: Some(&analyst_ratings),
            news_velocity: Some(&news_velocity),
            retail_chatter: Some(&retail_chatter),
            valuation: Some(&valuation),
            eps_revisions: Some(&eps_revisions),
            forensics: Some(&forensics),
            as_of: insider_flag_reference.as_deref(),
        });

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
            issuer_class,
            forensics,
            expectations,
            capital,
            empirical_flags,
        })
    }

    async fn capture_ticker_snapshot(
        &self,
        ticker: &TickerRecord,
        state: &ComputedTickerState,
        captured_at: &str,
    ) -> Result<Option<SnapshotDiff>> {
        let snapshot_date = captured_at.get(..10).unwrap_or(captured_at).to_string();
        let current = TickerSnapshot::new(
            ticker.symbol.clone(),
            snapshot_date,
            captured_at.to_string(),
            state.empirical_flags.iter().cloned().collect(),
            build_snapshot_metrics(state),
        );
        let previous = self
            .db
            .get_previous_snapshot(&ticker.symbol, &current.snapshot_date)
            .await?
            .map(TickerSnapshot::from_record)
            .transpose()?;
        let diff = previous
            .as_ref()
            .map(|previous| diff_snapshots(previous, &current));
        self.db.upsert_snapshot(&current.to_record()).await?;
        Ok(diff)
    }

    pub(super) async fn load_shared_ticker_state(&self) -> Result<SharedTickerState> {
        let since_date = (Utc::now() - Duration::days(95))
            .format("%Y-%m-%d")
            .to_string();
        let (chatter_sync_dates, ape_synced) = self.load_apewisdom_sync_state(&since_date).await?;
        Ok(SharedTickerState {
            chatter_sync_dates,
            ape_synced,
        })
    }

    pub(super) async fn capture_synced_ticker_snapshot(
        &self,
        ticker: &TickerRecord,
        refresh_links: bool,
        errors: &mut Vec<SourceErrorRecord>,
        shared: Option<&SharedTickerState>,
    ) -> Result<()> {
        let as_of_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let state = self
            .compute_cached_ticker_state(ticker, refresh_links, false, errors, shared)
            .await?;
        self.capture_ticker_snapshot(ticker, &state, &as_of_utc)
            .await?;
        Ok(())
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
        let changes_since_last_scan = self
            .capture_ticker_snapshot(ticker, &st, &as_of_utc)
            .await?;

        // Dimension 2 (metadata) + Untrusted Text block (placed last)
        let news_sources = self.config.all_news_sources();
        let raw_headlines: Vec<TextEvidenceRecord> = self
            .db
            .get_recent_text_evidence(&ticker.symbol, news_sources, 48)
            .await?
            .into_iter()
            .filter(|r| {
                headline_matches_ticker(&r.title_or_text, &ticker.symbol, Some(&ticker.name))
            })
            .collect();

        let (headlines_table, headlines_deduped, latest_text_date, all_sources) =
            build_untrusted_text_table_with_company(raw_headlines, "H", 12, Some(&ticker.name));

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

        let diff_rows = self.db.list_filing_text_diffs(&ticker.symbol, 6).await?;
        let fundamental_context = FundamentalContext {
            issuer_class: st.issuer_class,
            forensics: st.forensics,
            expectations: st.expectations,
            capital: st.capital,
            filing_text_diffs: build_filing_diff_summaries(diff_rows),
        };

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
            fundamental_context,
            source_errors: errors,
            untrusted_text,
        })
    }
}

enum SnapshotSince {
    Last,
    Days(u64),
    Date(NaiveDate),
}

pub fn validate_snapshot_since(raw: Option<&str>) -> Result<()> {
    parse_snapshot_since(raw).map(|_| ())
}

fn parse_snapshot_since(raw: Option<&str>) -> Result<(String, SnapshotSince)> {
    let raw = raw.unwrap_or("last").trim();
    if raw.eq_ignore_ascii_case("last") {
        return Ok(("last".to_string(), SnapshotSince::Last));
    }
    if let Some(days) = raw.strip_suffix('d').or_else(|| raw.strip_suffix('D')) {
        let days = days
            .parse::<u64>()
            .ok()
            .filter(|days| *days > 0)
            .ok_or_else(|| {
                CvcError::InvalidArg(format!(
                    "invalid since '{raw}'; expected last, 7d, 30d, or YYYY-MM-DD"
                ))
            })?;
        return Ok((format!("{days}d"), SnapshotSince::Days(days)));
    }
    let date = NaiveDate::parse_from_str(raw, "%Y-%m-%d").map_err(|_| {
        CvcError::InvalidArg(format!(
            "invalid since '{raw}'; expected last, 7d, 30d, or YYYY-MM-DD"
        ))
    })?;
    Ok((raw.to_string(), SnapshotSince::Date(date)))
}

fn build_snapshot_metrics(state: &ComputedTickerState) -> SnapshotMetrics {
    let prediction_probabilities = state
        .linked_market_rows
        .iter()
        .filter_map(|market| {
            market
                .yes_prob_pct
                .filter(|value| value.is_finite())
                .map(|value| {
                    (
                        format!("{}:{}", market.venue, market.external_id),
                        if value == 0.0 { 0.0 } else { value },
                    )
                })
        })
        .collect();
    SnapshotMetrics {
        pe_ttm: state.valuation.pe_ttm,
        ev_ebitda: state.valuation.ev_ebitda,
        fcf_yield_pct: state.valuation.fcf_yield_pct,
        operating_margin_ttm_pct: state.valuation.operating_margin_ttm_pct,
        net_cash_pct_mcap: state.valuation.net_cash_pct_mcap,
        yoy_revenue_growth_pct: state.sec_fundamentals.yoy_revenue_growth_pct,
        insider_net_30d_usd: state.insiders.net_30d_usd,
        latest_form4_accession: state.insiders.latest_accession_no.clone(),
        latest_10q_accession: state.recent_filings.latest_10q_accession.clone(),
        latest_10k_accession: state.recent_filings.latest_10k_accession.clone(),
        attention_z_score: state.wiki.log_mad_z,
        retail_chatter_z_score: state.retail_chatter.mentions_log_mad_z,
        news_velocity_z_score: state.news_velocity.log_mad_z,
        prediction_probabilities,
    }
}

fn build_recent_filings_stats(rows: Vec<TextEvidenceRecord>) -> RecentFilingsStats {
    if rows.is_empty() {
        return RecentFilingsStats {
            status: MetricStatus::Missing,
            reason: Some("no recent material SEC filings cached".to_string()),
            as_of: None,
            latest_10q_accession: None,
            latest_10k_accession: None,
            items: None,
        };
    }

    let latest_10q_accession = latest_filing_identifier(&rows, "10-Q");
    let latest_10k_accession = latest_filing_identifier(&rows, "10-K");
    let mut table_rows = Vec::with_capacity(rows.len());
    let mut latest_date: Option<String> = None;
    for r in rows {
        let date = DateTime::from_timestamp(r.published_at, 0).map_or_else(
            || "unknown".to_string(),
            |dt| dt.format("%Y-%m-%d").to_string(),
        );
        if latest_date.is_none() && date != "unknown" {
            latest_date = Some(date.clone());
        }
        table_rows.push(vec![
            json!(date),
            json!(clean_snippet(&r.title_or_text, 200)),
            json!(r.url),
        ]);
    }

    RecentFilingsStats {
        status: MetricStatus::Ok,
        reason: None,
        as_of: latest_date,
        latest_10q_accession,
        latest_10k_accession,
        items: Some(CompactTable::new(&["date", "summary", "url"], table_rows)),
    }
}

fn latest_filing_identifier(rows: &[TextEvidenceRecord], form: &str) -> Option<String> {
    rows.iter()
        .filter(|row| row.source == "sec_filing")
        .find(|row| {
            row.title_or_text
                .get(..form.len())
                .is_some_and(|prefix| prefix == form)
        })
        .map(|row| row.id.clone())
}

/// Deterministically strips HTML and inline URLs from text, groups retained articles into story
/// clusters, selects one representative per cluster, ranks clusters by parameter-free Borda Count
/// (`rank_publishers + rank_recency`), and assigns sequential IDs (`H1..`) to untrusted headlines.
/// Original article URLs remain in the separate `url` column.
#[must_use]
pub fn build_untrusted_text_table(
    rows: Vec<TextEvidenceRecord>,
    id_prefix: &str,
    max_items: usize,
) -> (CompactTable, usize, Option<String>, BTreeSet<String>) {
    build_untrusted_text_table_with_company(rows, id_prefix, max_items, None)
}

fn build_untrusted_text_table_with_company(
    rows: Vec<TextEvidenceRecord>,
    id_prefix: &str,
    max_items: usize,
    company_name: Option<&str>,
) -> (CompactTable, usize, Option<String>, BTreeSet<String>) {
    struct RetainedHeadline {
        record: TextEvidenceRecord,
        cleaned: String,
        raw_norm: String,
        raw_tokens: BTreeSet<String>,
        cluster_norm: String,
        cluster_tokens: BTreeSet<String>,
        canonical_url: Option<String>,
        publisher: String,
        google_syndicated: bool,
    }

    struct HeadlineCluster {
        latest_published_at: i64,
        canonical_urls: BTreeSet<String>,
        cluster_norm: String,
        cluster_tokens: BTreeSet<String>,
        publishers: BTreeSet<String>,
        raw_count: usize,
        representative: RetainedHeadline,
    }

    if rows.is_empty() || max_items == 0 {
        return (
            CompactTable::new(&["id", "date", "source", "text", "url"], Vec::new()),
            0,
            None,
            BTreeSet::new(),
        );
    }

    let company_tokens: Option<BTreeSet<String>> = company_name
        .map(|name| {
            name.to_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|t| t.len() >= 3)
                .map(String::from)
                .collect::<BTreeSet<String>>()
        })
        .filter(|set| !set.is_empty());

    let mut retained: Vec<RetainedHeadline> = Vec::with_capacity(rows.len());
    for record in rows {
        let stripped = clean_snippet(&record.title_or_text, usize::MAX);
        let cleaned = clean_snippet(&record.title_or_text, 220);
        if cleaned.is_empty() {
            continue;
        }

        let (raw_norm, raw_tokens) =
            crate::sources::normalize_headline_tokens(&cleaned, None, None, false);
        if raw_norm.is_empty() {
            continue;
        }

        let sym_low = record.symbol.trim().to_lowercase();
        let (cluster_norm, cluster_tokens) = {
            let (n, t) = crate::sources::normalize_headline_tokens(
                &cleaned,
                (!sym_low.is_empty()).then_some(sym_low.as_str()),
                company_tokens.as_ref(),
                true,
            );
            if n.is_empty() {
                (raw_norm.clone(), raw_tokens.clone())
            } else {
                (n, t)
            }
        };

        let canonical_url = record
            .url
            .as_deref()
            .and_then(crate::sources::canonicalize_news_url);
        let publisher = extract_publisher_name(&stripped, &record.source);
        let google_syndicated = is_google_syndicated(&record.source, record.url.as_deref());

        retained.push(RetainedHeadline {
            record,
            cleaned,
            raw_norm,
            raw_tokens,
            cluster_norm,
            cluster_tokens,
            canonical_url,
            publisher,
            google_syndicated,
        });
    }

    if retained.is_empty() {
        return (
            CompactTable::new(&["id", "date", "source", "text", "url"], Vec::new()),
            0,
            None,
            BTreeSet::new(),
        );
    }

    // Canonical chronological order so clustering is invariant to input ordering.
    retained.sort_by(|a, b| {
        a.record
            .published_at
            .cmp(&b.record.published_at)
            .then_with(|| a.google_syndicated.cmp(&b.google_syndicated))
            .then_with(|| a.record.source.cmp(&b.record.source))
            .then_with(|| a.record.id.cmp(&b.record.id))
    });

    let rep_priority_cmp = |a: &RetainedHeadline, b: &RetainedHeadline| {
        a.google_syndicated
            .cmp(&b.google_syndicated)
            .then_with(|| b.record.published_at.cmp(&a.record.published_at))
            .then_with(|| a.record.source.cmp(&b.record.source))
            .then_with(|| a.record.id.cmp(&b.record.id))
    };

    let mut clusters: Vec<HeadlineCluster> = Vec::new();
    for item in retained {
        let matched_idx = clusters.iter().rposition(|c| {
            if (item.record.published_at - c.latest_published_at).abs() > STORY_CLUSTER_WINDOW_SECS
            {
                return false;
            }
            if let Some(u) = item.canonical_url.as_deref()
                && c.canonical_urls.contains(u)
            {
                return true;
            }
            crate::sources::is_duplicate_headline(
                &c.cluster_norm,
                &c.cluster_tokens,
                &item.cluster_norm,
                &item.cluster_tokens,
                STORY_CLUSTER_JACCARD_THRESHOLD,
                STORY_CLUSTER_MIN_TOKENS,
                Some(STORY_CLUSTER_CONTAINMENT_THRESHOLD),
            )
        });

        if let Some(idx) = matched_idx {
            let c = &mut clusters[idx];
            c.raw_count += 1;
            c.latest_published_at = c.latest_published_at.max(item.record.published_at);
            c.publishers.insert(item.publisher.clone());
            if let Some(u) = item.canonical_url.clone() {
                c.canonical_urls.insert(u);
            }
            if rep_priority_cmp(&item, &c.representative) == std::cmp::Ordering::Less {
                c.representative = item;
            }
        } else {
            let mut publishers = BTreeSet::new();
            publishers.insert(item.publisher.clone());
            let mut canonical_urls = BTreeSet::new();
            if let Some(u) = item.canonical_url.clone() {
                canonical_urls.insert(u);
            }
            clusters.push(HeadlineCluster {
                latest_published_at: item.record.published_at,
                canonical_urls,
                cluster_norm: item.cluster_norm.clone(),
                cluster_tokens: item.cluster_tokens.clone(),
                publishers,
                raw_count: 1,
                representative: item,
            });
        }
    }

    let publisher_counts: Vec<usize> = clusters.iter().map(|c| c.publishers.len()).collect();
    let latest_timestamps: Vec<i64> = clusters.iter().map(|c| c.latest_published_at).collect();
    let rank_publishers = competition_ranks_desc(&publisher_counts);
    let rank_recency = competition_ranks_desc(&latest_timestamps);

    let mut ranked_indices: Vec<usize> = (0..clusters.len()).collect();
    ranked_indices.sort_by(|&a, &b| {
        let borda_a = rank_publishers[a] + rank_recency[a];
        let borda_b = rank_publishers[b] + rank_recency[b];
        borda_a
            .cmp(&borda_b)
            .then_with(|| {
                clusters[b]
                    .latest_published_at
                    .cmp(&clusters[a].latest_published_at)
            })
            .then_with(|| {
                clusters[a]
                    .representative
                    .record
                    .source
                    .cmp(&clusters[b].representative.record.source)
            })
            .then_with(|| {
                clusters[a]
                    .representative
                    .record
                    .id
                    .cmp(&clusters[b].representative.record.id)
            })
    });

    let mut kept_rows: Vec<Vec<serde_json::Value>> = Vec::new();
    let mut seen_token_sets: Vec<(String, BTreeSet<String>)> = Vec::new();
    let mut deduped = 0usize;
    let mut latest_date: Option<String> = None;
    let mut sources: BTreeSet<String> = BTreeSet::new();

    for idx in ranked_indices {
        let cluster = &clusters[idx];
        let rep = &cluster.representative;

        let is_dup = seen_token_sets.iter().any(|(prev_norm, prev_set)| {
            crate::sources::is_duplicate_headline(
                prev_norm,
                prev_set,
                &rep.raw_norm,
                &rep.raw_tokens,
                0.75,
                1,
                None,
            )
        });
        if is_dup {
            deduped += cluster.raw_count;
            continue;
        }

        if kept_rows.len() >= max_items {
            break;
        }

        deduped += cluster.raw_count.saturating_sub(1);

        let date = DateTime::from_timestamp(rep.record.published_at, 0).map_or_else(
            || "unknown".to_string(),
            |dt| dt.format("%Y-%m-%d").to_string(),
        );
        if date != "unknown" {
            latest_date = match latest_date {
                Some(cur) if cur >= date => Some(cur),
                _ => Some(date.clone()),
            };
        }
        sources.insert(rep.record.source.clone());
        seen_token_sets.push((rep.raw_norm.clone(), rep.raw_tokens.clone()));

        let stable_id = format!("{id_prefix}{}", kept_rows.len() + 1);
        kept_rows.push(vec![
            json!(stable_id),
            json!(date),
            json!(rep.record.source),
            json!(rep.cleaned),
            json!(rep.record.url),
        ]);
    }

    let table = CompactTable::new(&["id", "date", "source", "text", "url"], kept_rows);
    (table, deduped, latest_date, sources)
}

fn is_google_syndicated(source: &str, url: Option<&str>) -> bool {
    source.eq_ignore_ascii_case("google_news")
        || url.is_some_and(|u| u.to_ascii_lowercase().contains("://news.google.com/"))
}

/// Computes 1-based standard competition ranks (e.g. `1, 1, 3`) for values ordered descending.
fn competition_ranks_desc<T: Ord>(values: &[T]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|&a, &b| values[b].cmp(&values[a]));
    let mut ranks = vec![0usize; values.len()];
    for (pos, &idx) in order.iter().enumerate() {
        if pos > 0 && values[idx] == values[order[pos - 1]] {
            ranks[idx] = ranks[order[pos - 1]];
        } else {
            ranks[idx] = pos + 1;
        }
    }
    ranks
}

pub(super) struct SharedTickerState {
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
    issuer_class: IssuerClass,
    forensics: ForensicsStats,
    expectations: MetricValue<ExpectationsStats>,
    capital: CapitalStats,
    empirical_flags: Vec<String>,
}

fn sort_rows_by_f64(
    rows: &mut [WatchlistScanRow],
    key: impl Fn(&WatchlistScanRow) -> Option<f64>,
    descending: bool,
) {
    rows.sort_by(|a, b| match (key(a), key(b)) {
        (Some(av), Some(bv)) => {
            let ord = av.total_cmp(&bv);
            if descending { ord.reverse() } else { ord }
        }
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
}
