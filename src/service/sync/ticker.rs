use chrono::{Duration, Utc};
use futures::stream::{self, StreamExt};

use crate::db::cache::prune_expired_cache_conn;
use crate::db::repo::{
    CompanyValuationRecord, EPS_SNAPSHOT_RETENTION_DAYS, RetailChatterRecord, TextEvidenceRecord,
    TickerMetadata, TickerRecord, clear_wiki_history_tx, get_daily_metrics_conn,
    record_source_failure_conn, record_source_success_conn, replace_equity_daily_prices_tx,
    replace_insider_transactions_for_symbol_tx, replace_upcoming_earnings_records_tx,
    set_issuer_class_conn, upsert_analyst_recommendations_tx, upsert_cached_ticker_conn,
    upsert_company_valuation_with_mode_conn, upsert_earnings_records_tx,
    upsert_eps_estimate_snapshots_tx, upsert_insider_sync_meta_conn,
    upsert_market_quote_conn, upsert_sec_acute_events_tx, upsert_text_evidence_tx,
    upsert_wiki_views_tx,
};
use crate::error::{Result, SourceErrorRecord};
use crate::service::SourceFailureKind;
use crate::sources::{apewisdom, edgar, finnhub, finra, social, wikipedia, yahoo_prices};
use crate::stats::{IssuerClass, MetricStatus, compute_wiki_stats};

use super::super::{CvcService, UpstreamSource, normalize_symbol};
use super::circuit::{SourceClass, classify_message};
use super::{normalize_unique_symbols, persist_source_result};

const SYNC_TICKER_CONCURRENCY: usize = 4;
pub(super) const FINNHUB_SUBSOURCES: [&str; 7] = [
    UpstreamSource::FinnhubQuote.as_str(),
    UpstreamSource::FinnhubNews.as_str(),
    UpstreamSource::FinnhubRatings.as_str(),
    UpstreamSource::FinnhubEarnings.as_str(),
    UpstreamSource::FinnhubCalendar.as_str(),
    UpstreamSource::FinnhubProfile2.as_str(),
    UpstreamSource::FinnhubMetrics.as_str(),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ApeWisdomSync {
    Skip,
    Fetch,
}

fn gnews_query_for(ticker: &TickerRecord) -> String {
    if ticker.name == ticker.symbol {
        format!("{} stock", ticker.symbol)
    } else if ticker.symbol.len() < 3 {
        format!(
            "\"{}\" ({} OR stock OR earnings)",
            ticker.name, ticker.symbol
        )
    } else {
        format!("{} {}", ticker.name, ticker.symbol)
    }
}

impl CvcService {
    pub(super) async fn run_watchlist_sync(
        &self,
        symbols: Option<Vec<String>>,
        force_refresh: bool,
        errors: &mut Vec<SourceErrorRecord>,
    ) -> Result<Vec<String>> {
        let mut synced = Vec::new();
        let targets_and_finra_fut = async {
            let targets: Vec<TickerRecord> = match symbols {
                Some(list) if !list.is_empty() => {
                    let wanted = normalize_unique_symbols(list)?;
                    let resolved: Vec<Result<TickerRecord>> =
                        stream::iter(wanted.into_iter().map(|sym| async move {
                            if let Some(t) = self.db.get_ticker(&sym).await? {
                                Ok(t)
                            } else {
                                self.ensure_cached_ticker(&sym).await
                            }
                        }))
                        .buffered(SYNC_TICKER_CONCURRENCY)
                        .collect()
                        .await;
                    let mut out = Vec::with_capacity(resolved.len());
                    for item in resolved {
                        out.push(item?);
                    }
                    out
                }
                _ => self.list_watchlist().await?,
            };

            let mut finra_err = None;
            if !targets.is_empty() {
                let sym_names: Vec<String> = targets.iter().map(|t| t.symbol.clone()).collect();
                if let Err(e) = self
                    .run_source_task(
                        "finra",
                        "__MARKET__",
                        SourceClass::Core,
                        self.sync_and_persist_finra(&sym_names, force_refresh),
                    )
                    .await
                {
                    finra_err = Some(SourceErrorRecord::new("finra", e.to_string()));
                }
            }
            Ok::<_, crate::error::CvcError>((targets, finra_err))
        };

        let (ape_res, mkt_eps_res, targets_res) = tokio::join!(
            self.run_source_task(
                "apewisdom",
                "__MARKET__",
                SourceClass::NonCoreCrowd,
                apewisdom::fetch_apewisdom_retail_chatter(&self.clients, &self.db, force_refresh),
            ),
            self.run_source_task(
                "finnhub_calendar",
                "__MARKET__",
                SourceClass::NonCoreCrowd,
                finnhub::fetch_market_earnings_calendar_snapshots(
                    &self.clients,
                    &self.db,
                    force_refresh
                ),
            ),
            targets_and_finra_fut,
        );
        self.persist_apewisdom(ape_res, errors).await;
        persist_source_result("finnhub_calendar", mkt_eps_res, errors, |opt| async move {
            if let Some(snapshots) = opt {
                self.db.upsert_eps_estimate_snapshots(&snapshots).await?;
            }
            Ok(())
        })
        .await;
        let (targets, finra_err) = targets_res?;
        if let Some(err) = finra_err {
            errors.push(err);
        }

        if !targets.is_empty() {
            let shared = self.load_shared_ticker_state().await.ok();
            let shared_ref = shared.as_ref();
            let total = targets.len();
            let mut outcomes = stream::iter(targets.into_iter().enumerate().map(
                |(index, mut ticker)| async move {
                    let mut ticker_errors = Vec::new();
                    self.sync_ticker_sources_with_apewisdom(
                        &mut ticker,
                        force_refresh,
                        ApeWisdomSync::Skip,
                        &mut ticker_errors,
                    )
                    .await;
                    if let Err(e) = self
                        .capture_synced_ticker_snapshot(
                            &ticker,
                            force_refresh,
                            &mut ticker_errors,
                            shared_ref,
                        )
                        .await
                    {
                        ticker_errors.push(SourceErrorRecord::new("snapshot", e.to_string()));
                    }
                    (index, ticker.symbol, ticker_errors)
                },
            ))
            .buffer_unordered(SYNC_TICKER_CONCURRENCY);
            let mut ordered = Vec::with_capacity(total);
            let mut completed = 0usize;
            while let Some(outcome) = outcomes.next().await {
                completed += 1;
                tracing::info!(completed, total, symbol = %outcome.1, "ticker sync completed");
                ordered.push(outcome);
            }
            ordered.sort_by_key(|outcome| outcome.0);
            for (_, symbol, ticker_errors) in ordered {
                synced.push(symbol);
                errors.extend(ticker_errors);
            }
        }
        self.prune_stale_rows().await;
        Ok(synced)
    }

    /// Add/resolve a single ticker and sync all of its upstream sources into local SQLite.
    pub async fn sync_single_ticker(
        &self,
        raw_symbol: &str,
        force_refresh: bool,
    ) -> Result<(TickerRecord, Vec<SourceErrorRecord>)> {
        self.sync_single_ticker_with_watch(raw_symbol, force_refresh, false)
            .await
    }

    /// Add/resolve a single ticker, optionally enrolling it in the watchlist, and sync all upstream sources.
    pub async fn sync_single_ticker_with_watch(
        &self,
        raw_symbol: &str,
        force_refresh: bool,
        watch: bool,
    ) -> Result<(TickerRecord, Vec<SourceErrorRecord>)> {
        let symbol = normalize_symbol(raw_symbol)?;
        let mut ticker = if watch {
            match self.db.get_ticker(&symbol).await? {
                Some(t) if t.cik.is_some() && t.wiki_slug.is_some() => {
                    if t.watched_at.is_some() {
                        t
                    } else {
                        let watched_at_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
                        self.db
                            .watch_ticker(
                                &TickerMetadata {
                                    symbol: t.symbol.clone(),
                                    name: t.name.clone(),
                                    cik: t.cik.clone(),
                                    wiki_slug: t.wiki_slug.clone(),
                                    added_at: t.added_at,
                                },
                                &watched_at_utc,
                            )
                            .await?
                    }
                }
                Some(_) | None => self.add_or_update_ticker(&symbol, None).await?,
            }
        } else {
            match self.db.get_ticker(&symbol).await? {
                Some(t) if t.cik.is_some() && t.wiki_slug.is_some() => t,
                Some(_) | None => self.ensure_cached_ticker(&symbol).await?,
            }
        };
        let mut errors = Vec::new();
        self.sync_ticker_sources(&mut ticker, force_refresh, &mut errors)
            .await;
        if let Err(e) = self
            .capture_synced_ticker_snapshot(&ticker, force_refresh, &mut errors, None)
            .await
        {
            errors.push(SourceErrorRecord::new("snapshot", e.to_string()));
        }
        self.prune_stale_rows().await;
        Ok((ticker, errors))
    }

    pub(crate) async fn sync_ticker_sources(
        &self,
        ticker: &mut TickerRecord,
        force_refresh: bool,
        errors: &mut Vec<SourceErrorRecord>,
    ) {
        let symbol_scope = ticker.symbol.clone();
        let sym_slice = vec![symbol_scope.clone()];
        let (finra_res, ()) = tokio::join!(
            self.run_source_task(
                "finra",
                &symbol_scope,
                SourceClass::Core,
                self.sync_and_persist_finra(&sym_slice, force_refresh),
            ),
            self.sync_ticker_sources_with_apewisdom(
                ticker,
                force_refresh,
                ApeWisdomSync::Fetch,
                errors,
            )
        );
        if let Err(e) = finra_res {
            errors.push(SourceErrorRecord::new("finra", e.to_string()));
        }
    }

    pub(crate) async fn prune_stale_rows(&self) {
        let today = Utc::now().date_naive();
        let cutoff = (today - Duration::days(EPS_SNAPSHOT_RETENTION_DAYS))
            .format("%Y-%m-%d")
            .to_string();
        let transient_cutoff = (today - Duration::days(120)).format("%Y-%m-%d").to_string();
        if let Err(e) = self
            .db
            .with_tx(move |tx| {
                prune_expired_cache_conn(tx)?;
                crate::db::repo::prune_old_eps_snapshots_conn(tx, &cutoff)?;
                tx.execute(
                    "DELETE FROM retail_chatter_daily WHERE trade_date < ?1",
                    rusqlite::params![transient_cutoff],
                )?;
                tx.execute(
                    "DELETE FROM api_quota_ledger WHERE LENGTH(period_key) = 10 AND period_key < ?1",
                    rusqlite::params![transient_cutoff],
                )?;
                Ok(())
            })
            .await
        {
            tracing::warn!(error = %e, "failed pruning stale DB rows");
        }
    }

    pub(super) async fn sync_and_persist_finra(
        &self,
        symbols: &[String],
        force_refresh: bool,
    ) -> Result<()> {
        let rows = finra::fetch_finra_short_volume(&self.clients, &self.db, symbols, force_refresh)
            .await?;
        if !rows.is_empty() {
            self.db.upsert_finra_rows_owned(rows).await?;
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "legacy ticker sync coordinator predating complexity ratchet"
    )]
    pub(super) async fn sync_ticker_sources_with_apewisdom(
        &self,
        ticker: &mut TickerRecord,
        force_refresh: bool,
        apewisdom_sync: ApeWisdomSync,
        errors: &mut Vec<SourceErrorRecord>,
    ) {
        let gnews_query = gnews_query_for(ticker);
        let sync_apewisdom = apewisdom_sync == ApeWisdomSync::Fetch;

        let (
            (repaired_wiki_slug, wiki_res),
            edgar_res,
            xbrl_res,
            filing_diff_res,
            gnews_res,
            yahoo_res,
            yahoo_px_res,
            sa_res,
            ape_res,
            finnhub_data,
        ) = Box::pin(async {
            tokio::join!(
                async {
                    let repaired = self.heal_ambiguous_wiki_slug(ticker).await;
                    let mut patched;
                    let effective = if let Some(ref slug) = repaired {
                        patched = ticker.clone();
                        patched.wiki_slug = Some(slug.clone());
                        &patched
                    } else {
                        &*ticker
                    };
                    let res = self
                        .fetch_wiki_pageviews_audited(effective, force_refresh)
                        .await;
                    (repaired, res)
                },
                self.run_if_cik("edgar", ticker, |cik| {
                    edgar::fetch_form4_transactions(
                        &self.clients,
                        &self.db,
                        &ticker.symbol,
                        cik,
                        force_refresh,
                    )
                }),
                self.run_if_cik("edgar_xbrl", ticker, |cik| {
                    edgar::fetch_xbrl_company_facts(
                        &self.clients,
                        &self.db,
                        &ticker.symbol,
                        cik,
                        force_refresh,
                    )
                }),
                self.run_if_cik("edgar_filing_diff", ticker, |cik| {
                    edgar::fetch_filing_text_diffs(
                        &self.clients,
                        &self.db,
                        &ticker.symbol,
                        cik,
                        force_refresh,
                    )
                }),
                self.run_source_task(
                    "google_news",
                    &ticker.symbol,
                    SourceClass::NonCoreCrowd,
                    social::fetch_google_news_rss(
                        &self.clients,
                        &self.db,
                        &ticker.symbol,
                        &gnews_query,
                        Some(&ticker.name),
                        force_refresh,
                    ),
                ),
                self.run_source_task(
                    "yahoo",
                    &ticker.symbol,
                    SourceClass::NonCoreCrowd,
                    social::fetch_yahoo_finance_rss(
                        &self.clients,
                        &self.db,
                        &ticker.symbol,
                        Some(&ticker.name),
                        force_refresh,
                    ),
                ),
                yahoo_prices::fetch_yahoo_daily_prices_6y(
                    &self.clients,
                    &self.db,
                    &ticker.symbol,
                    force_refresh,
                ),
                self.run_source_task(
                    "seeking_alpha",
                    &ticker.symbol,
                    SourceClass::NonCoreCrowd,
                    social::fetch_seeking_alpha_rss(
                        &self.clients,
                        &self.db,
                        &ticker.symbol,
                        Some(&ticker.name),
                        force_refresh,
                    ),
                ),
                async {
                    if sync_apewisdom {
                        Some(
                            self.run_source_task(
                                "apewisdom",
                                &ticker.symbol,
                                SourceClass::NonCoreCrowd,
                                apewisdom::fetch_apewisdom_retail_chatter(
                                    &self.clients,
                                    &self.db,
                                    force_refresh,
                                ),
                            )
                            .await,
                        )
                    } else {
                        None
                    }
                },
                self.fetch_finnhub_for_ticker_guarded(ticker, force_refresh),
            )
        })
        .await;

        if let Some(new_slug) = repaired_wiki_slug {
            ticker.wiki_slug = Some(new_slug);
        }
        if let Some(Err(e)) = wiki_res {
            errors.push(SourceErrorRecord::new("wikipedia", e.to_string()));
        }
        if let Some(res) = edgar_res {
            persist_source_result("edgar", res, errors, |data| {
                self.persist_form4_data(&ticker.symbol, data)
            })
            .await;
        }
        if let Some(res) = xbrl_res {
            persist_source_result("edgar_xbrl", res, errors, |rows| {
                self.db.replace_sec_xbrl_quarters_owned(rows)
            })
            .await;
        }
        if let Some(res) = filing_diff_res {
            persist_source_result("edgar_filing_diff", res, errors, |rows| {
                self.db.upsert_filing_text_diffs_owned(rows)
            })
            .await;
        }
        let mut combined_text = Vec::new();
        for (source, res) in [
            ("google_news", gnews_res),
            ("yahoo", yahoo_res),
            ("seeking_alpha", sa_res),
        ] {
            match res {
                Ok(items) => combined_text.extend(items),
                Err(e) => errors.push(SourceErrorRecord::new(source, e.to_string())),
            }
        }
        if !combined_text.is_empty()
            && let Err(e) = self.db.upsert_text_evidence_owned(combined_text).await
        {
            errors.push(SourceErrorRecord::new("news", e.to_string()));
        }
        match yahoo_px_res {
            Ok(px_rows) if !px_rows.is_empty() => {
                let sym = ticker.symbol.clone();
                if let Err(e) = self
                    .db
                    .with_tx(move |tx| replace_equity_daily_prices_tx(tx, &sym, &px_rows))
                    .await
                {
                    tracing::warn!(symbol = %ticker.symbol, error = %e, "failed persisting daily price history");
                }
            }
            Ok(_) => {}
            Err(e) => {
                // Best-effort historical price cache for PIT valuation percentiles; do not degrade confidence_cap.
                tracing::debug!(symbol = %ticker.symbol, error = %e, "yahoo 6y daily price fetch skipped");
            }
        }
        if let Some(res) = ape_res {
            self.persist_apewisdom(res, errors).await;
        }
        self.record_and_persist_finnhub(&ticker.symbol, finnhub_data, errors)
            .await;
    }

    async fn run_if_cik<'a, T, Fut>(
        &self,
        source_name: &str,
        ticker: &'a TickerRecord,
        make_fut: impl FnOnce(&'a str) -> Fut,
    ) -> Option<Result<T>>
    where
        Fut: std::future::Future<Output = Result<T>>,
    {
        let cik = ticker.cik.as_deref()?;
        Some(
            self.run_source_task(source_name, &ticker.symbol, SourceClass::Core, make_fut(cik))
                .await,
        )
    }

    pub(super) async fn fetch_finnhub_for_ticker_guarded(
        &self,
        ticker: &TickerRecord,
        force_refresh: bool,
    ) -> finnhub::FinnhubTickerData {
        let fh_source = UpstreamSource::Finnhub.as_str();
        if self.clients.has_finnhub()
            && self
                .circuit_breaker
                .is_open(fh_source, SourceClass::NonCoreCrowd)
        {
            let mut skipped = finnhub::FinnhubTickerData::default();
            skipped.errors.push(SourceErrorRecord::new(
                fh_source,
                format!("{}: circuit open after repeated failures", ticker.symbol),
            ));
            return skipped;
        }
        finnhub::fetch_finnhub_for_ticker(
            &self.clients,
            &self.db,
            &ticker.symbol,
            &ticker.name,
            force_refresh,
        )
        .await
    }

    pub(super) async fn record_and_persist_finnhub(
        &self,
        symbol: &str,
        finnhub_data: finnhub::FinnhubTickerData,
        errors: &mut Vec<SourceErrorRecord>,
    ) {
        if self.clients.has_finnhub() {
            let fh_source = UpstreamSource::Finnhub.as_str();
            let failed_fh: std::collections::HashSet<&str> = finnhub_data
                .errors
                .iter()
                .map(|e| e.source.as_str())
                .collect();
            let mut failures: Vec<(String, SourceFailureKind, String)> = finnhub_data
                .errors
                .iter()
                .map(|fh_err| {
                    let kind = classify_message(&fh_err.message);
                    let _ = self.circuit_breaker.record_failure_for_kind(
                        &fh_err.source,
                        kind,
                        &fh_err.message,
                    );
                    (fh_err.source.clone(), kind, fh_err.message.clone())
                })
                .collect();
            let mut successes: Vec<&'static str> = if failed_fh.contains(fh_source) {
                Vec::new()
            } else {
                FINNHUB_SUBSOURCES
                    .iter()
                    .copied()
                    .filter(|sub| !failed_fh.contains(sub))
                    .collect()
            };
            if !failed_fh.contains(fh_source) && successes.is_empty() && !failures.is_empty() {
                let (_, kind, ref detail) = failures[0];
                let detail = detail.clone();
                let _ = self
                    .circuit_breaker
                    .record_failure_for_kind(fh_source, kind, &detail);
                failures.push((fh_source.to_string(), kind, detail));
            }
            if !failed_fh.contains(fh_source) && !successes.is_empty() {
                successes.insert(0, fh_source);
            }
            for &src in &successes {
                self.circuit_breaker.record_success(src);
            }
            if !failures.is_empty() || !successes.is_empty() {
                let scope = symbol.to_string();
                let now_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
                if let Err(e) = self
                    .db
                    .with_tx(move |tx| {
                        for (src, kind, detail) in &failures {
                            record_source_failure_conn(tx, &scope, src, *kind, detail, &now_utc)?;
                        }
                        for src in &successes {
                            record_source_success_conn(tx, &scope, src, &now_utc)?;
                        }
                        Ok(())
                    })
                    .await
                {
                    tracing::warn!(scope = %symbol, error = %e, "failed recording Finnhub sync health");
                }
            }
        }
        self.persist_finnhub_data(finnhub_data, errors).await;
    }

    async fn heal_ambiguous_wiki_slug(&self, ticker: &TickerRecord) -> Option<String> {
        if let Some(cur_slug) = ticker.wiki_slug.as_deref()
            && ticker.cik.is_some()
            && let Ok(Some(better_slug)) = self
                .run_source_task(
                    "wikipedia",
                    &ticker.symbol,
                    SourceClass::NonCoreCrowd,
                    wikipedia::repair_non_company_wiki_slug(
                        &self.clients,
                        &self.db,
                        cur_slug,
                        &ticker.name,
                    ),
                )
                .await
        {
            let mut updated = ticker.clone();
            updated.wiki_slug = Some(better_slug.clone());
            if let Err(e) = self
                .db
                .with_tx(move |tx| {
                    upsert_cached_ticker_conn(tx, &updated.metadata())?;
                    clear_wiki_history_tx(tx, &updated.symbol)
                })
                .await
            {
                tracing::warn!(symbol = %ticker.symbol, error = %e, "failed persisting repaired Wikipedia slug");
                return None;
            }
            return Some(better_slug);
        }
        None
    }

    async fn fetch_wiki_pageviews_audited(
        &self,
        ticker: &TickerRecord,
        force_refresh: bool,
    ) -> Option<Result<usize>> {
        let slug = ticker.wiki_slug.as_ref()?;
        Some(
            self.run_source_task(
                "wikipedia",
                &ticker.symbol,
                SourceClass::NonCoreCrowd,
                async {
                    let points = wikipedia::fetch_wiki_pageviews(
                        &self.clients,
                        &self.db,
                        slug,
                        force_refresh,
                    )
                    .await?;
                    let points_len = points.len();
                    let since = (Utc::now() - Duration::days(95))
                        .format("%Y-%m-%d")
                        .to_string();
                    let sym = ticker.symbol.clone();
                    let now = Utc::now().timestamp();
                    let daily = self
                        .db
                        .with_conn(move |conn| {
                            let tx = conn.transaction()?;
                            upsert_wiki_views_tx(&tx, &sym, &points, now)?;
                            tx.commit()?;
                            get_daily_metrics_conn(conn, &sym, &since)
                        })
                        .await?;
                    let st = compute_wiki_stats(
                        &daily,
                        Some(slug.clone()),
                        &ticker.symbol,
                        &ticker.name,
                    );
                    if st.status == MetricStatus::Ok
                        && crate::stats::is_wiki_spiking(&st)
                        && let Ok(rec) = wikipedia::fetch_wiki_spike_audit(
                            &self.clients,
                            &self.db,
                            &ticker.symbol,
                            slug,
                            force_refresh,
                        )
                        .await
                        && let Err(e) = self.db.upsert_wiki_spike_audit(&rec).await
                    {
                        tracing::warn!(
                            symbol = %ticker.symbol,
                            error = %e,
                            "failed persisting Wikipedia spike audit"
                        );
                    }
                    Ok(points_len)
                },
            )
            .await,
        )
    }

    async fn persist_apewisdom(
        &self,
        res: Result<Vec<RetailChatterRecord>>,
        errors: &mut Vec<SourceErrorRecord>,
    ) {
        match res {
            Ok(rows) => {
                if let Err(e) = self.db.upsert_retail_chatter_daily_owned(rows).await {
                    errors.push(SourceErrorRecord::new("apewisdom", e.to_string()));
                }
            }
            Err(e) => errors.push(SourceErrorRecord::new("apewisdom", e.to_string())),
        }
    }

    pub(super) async fn persist_form4_data(
        &self,
        symbol: &str,
        data: edgar::Form4SyncData,
    ) -> Result<()> {
        let symbol = symbol.to_uppercase();
        let issuer_class = IssuerClass::from_sic(data.sic_code.as_deref());
        self.db
            .with_tx(move |tx| {
                replace_insider_transactions_for_symbol_tx(
                    tx,
                    &symbol,
                    &data.cutoff_date,
                    &data.transactions,
                )?;
                upsert_insider_sync_meta_conn(tx, &data.sync_meta)?;
                set_issuer_class_conn(tx, &symbol, Some(issuer_class))?;
                if !data.material_filings.is_empty() {
                    upsert_text_evidence_tx(tx, &data.material_filings)?;
                }
                if !data.acute_events.is_empty() {
                    upsert_sec_acute_events_tx(tx, &data.acute_events)?;
                }
                Ok(())
            })
            .await
    }

    pub(super) async fn persist_text_items(
        &self,
        source: &str,
        res: Result<Vec<TextEvidenceRecord>>,
        errors: &mut Vec<SourceErrorRecord>,
    ) {
        persist_source_result(source, res, errors, |items| async move {
            if !items.is_empty() {
                self.db.upsert_text_evidence_owned(items).await?;
            }
            Ok(())
        })
        .await;
    }

    pub(super) async fn persist_finnhub_data(
        &self,
        data: finnhub::FinnhubTickerData,
        errors: &mut Vec<SourceErrorRecord>,
    ) {
        errors.extend(data.errors);
        let has_basic_financials = data.basic_financials.is_some();
        let merged_val = merge_company_valuation(data.profile2, data.basic_financials);
        let quote = data.quote;
        let news = data.news;
        let recommendations = data.recommendations;
        let earnings_surprises = data.earnings_surprises;
        let earnings_calendar = data.earnings_calendar;
        if quote.is_none()
            && news.is_empty()
            && recommendations.is_empty()
            && earnings_surprises.is_empty()
            && earnings_calendar.is_none()
            && merged_val.is_none()
        {
            return;
        }
        if let Err(e) = self
            .db
            .with_tx(move |tx| {
                if let Some(q) = quote.as_ref() {
                    upsert_market_quote_conn(tx, q)?;
                }
                if !news.is_empty() {
                    upsert_text_evidence_tx(tx, &news)?;
                }
                if !recommendations.is_empty() {
                    upsert_analyst_recommendations_tx(tx, &recommendations)?;
                }
                if !earnings_surprises.is_empty() {
                    upsert_earnings_records_tx(tx, &earnings_surprises)?;
                }
                if let Some(cal) = earnings_calendar.as_ref() {
                    replace_upcoming_earnings_records_tx(tx, &cal.symbol, &cal.upcoming_records)?;
                    if !cal.eps_snapshots.is_empty() {
                        upsert_eps_estimate_snapshots_tx(tx, &cal.eps_snapshots)?;
                    }
                }
                if let Some(val) = merged_val.as_ref() {
                    upsert_company_valuation_with_mode_conn(tx, val, has_basic_financials)?;
                }
                Ok(())
            })
            .await
        {
            errors.push(SourceErrorRecord::new("finnhub", e.to_string()));
        }
    }
}

fn merge_company_valuation(
    profile2: Option<CompanyValuationRecord>,
    basic_financials: Option<CompanyValuationRecord>,
) -> Option<CompanyValuationRecord> {
    match (profile2, basic_financials) {
        (None, None) => None,
        (Some(p), None) => Some(p),
        (None, Some(m)) => Some(m),
        (Some(mut base), Some(ext)) => {
            base.source = ext.source;
            base.currency = ext.currency.or(base.currency);
            base.finnhub_industry = ext.finnhub_industry.or(base.finnhub_industry);
            base.market_cap_usd = base.market_cap_usd.or(ext.market_cap_usd);
            base.shares_outstanding = ext.shares_outstanding.or(base.shares_outstanding);
            base.pe_ttm = ext.pe_ttm.or(base.pe_ttm);
            base.forward_pe = ext.forward_pe.or(base.forward_pe);
            base.pb_annual = ext.pb_annual.or(base.pb_annual);
            base.equity_p_fcf_ttm = ext.equity_p_fcf_ttm.or(base.equity_p_fcf_ttm);
            base.ev_to_ebitda_ttm = ext.ev_to_ebitda_ttm.or(base.ev_to_ebitda_ttm);
            base.operating_margin_ttm_pct = ext
                .operating_margin_ttm_pct
                .or(base.operating_margin_ttm_pct);
            base.week_52_high = ext.week_52_high.or(base.week_52_high);
            base.week_52_low = ext.week_52_low.or(base.week_52_low);
            base.series_json = ext.series_json.or(base.series_json);
            base.updated_at = ext.updated_at;
            Some(base)
        }
    }
}
