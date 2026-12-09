use std::collections::{BTreeMap, HashMap};

use chrono::{Duration, NaiveDate, Utc};
use futures::future::join_all;

use crate::config::MACRO_REGIME_SYMBOL;
use crate::db::repo::{
    CftcCotRecord, MacroSeriesObservationRecord, TextEvidenceRecord, TickerRecord,
    get_cftc_cot_reports_conn, get_macro_series_observations_conn, query_text_evidence_conn,
    upsert_cftc_cot_reports_tx, upsert_macro_series_observations_tx,
};
use crate::error::{Result, SourceErrorRecord};
use crate::sources::polymarket::PredictionMarketCandidate;
use crate::sources::{
    cftc, deduplicate_macro_headlines, fred, kalshi, polymarket, social, treasury,
};
use crate::stats::{
    CftcCotStats, DERIVED_HY_IG_SPREAD_SPEC, DERIVED_NET_LIQUIDITY_SPEC, DERIVED_SOFR_IORB_SPEC,
    DERIVED_VIX_VIX3M_SPEC, MacroNewsVelocityStats, build_upcoming_macro_catalysts,
    compute_cftc_cot_stats, compute_copper_gold_metric, compute_hy_ig_spread_series,
    compute_implied_fed_path_as_of, compute_macro_diagnostics, compute_macro_news_velocity,
    compute_net_liquidity_series, compute_sofr_iorb_spread_series, compute_vix_vix3m_ratio_series,
    compute_yield_curve_states, evaluate_macro_regime_synthesis_as_of,
    merge_cross_venue_macro_markets,
};

use super::super::{
    CvcService, EvidenceItem, FredSeriesSummary, MacroRegimeOptions, MacroRegimeReport,
    UNTRUSTED_TEXT_BOUNDARY, filter_macro_market_candidates, rank_and_dedupe_candidates,
    summarize_fred_series,
};
use super::circuit::SourceClass;
use super::macro_completeness::{
    compute_macro_data_completeness, optional_macro_historical_diff, to_evidence_items,
};

type CotFetchResults = Vec<(
    &'static str,
    &'static str,
    Result<Vec<CftcCotRecord>>,
    Result<Vec<CftcCotRecord>>,
)>;

struct MacroSourceFetches {
    polymarket: Result<Vec<PredictionMarketCandidate>>,
    kalshi: Result<Vec<PredictionMarketCandidate>>,
    google_news: Result<Vec<TextEvidenceRecord>>,
    seeking_alpha: Result<Vec<TextEvidenceRecord>>,
    cot: CotFetchResults,
    fred: Vec<(
        &'static fred::FredSeriesSpec,
        Result<Option<Vec<MacroSeriesObservationRecord>>>,
    )>,
    tga: Result<Vec<MacroSeriesObservationRecord>>,
    debt: Result<Vec<MacroSeriesObservationRecord>>,
    releases: Vec<(&'static str, Result<Option<NaiveDate>>)>,
}

impl CvcService {
    pub async fn macro_regime(&self, force_refresh: bool) -> Result<MacroRegimeReport> {
        self.macro_regime_with_options(MacroRegimeOptions {
            force_refresh,
            ..Default::default()
        })
        .await
    }

    pub async fn macro_regime_with_options(
        &self,
        options: MacroRegimeOptions,
    ) -> Result<MacroRegimeReport> {
        let force_refresh = options.force_refresh;
        let mut errors = Vec::new();
        let macro_symbol = MACRO_REGIME_SYMBOL;
        let now = Utc::now();
        let now_ts = now.timestamp();
        let today = now.date_naive();

        if self.db.get_ticker(macro_symbol).await?.is_none() {
            let rec = TickerRecord {
                symbol: macro_symbol.to_string(),
                name: "US Macro Regime".to_string(),
                cik: None,
                wiki_slug: None,
                added_at: now_ts,
            };
            self.db.upsert_ticker(&rec).await?;
        }

        let fetches = self.fetch_macro_sources(force_refresh, today).await;
        let mut polymarket_macro = match fetches.polymarket {
            Ok(list) => filter_macro_market_candidates(list, now_ts),
            Err(e) => {
                errors.push(SourceErrorRecord::new("polymarket", e.to_string()));
                Vec::new()
            }
        };
        let mut kalshi_macro = match fetches.kalshi {
            Ok(list) => filter_macro_market_candidates(list, now_ts),
            Err(e) => {
                errors.push(SourceErrorRecord::new("kalshi", e.to_string()));
                Vec::new()
            }
        };
        let combined: Vec<_> = polymarket_macro
            .drain(..)
            .chain(kalshi_macro.drain(..))
            .collect();
        let implied_fed_path = compute_implied_fed_path_as_of(&combined, Some(today));

        for (category, _) in polymarket::MACRO_MARKET_CATEGORIES {
            let candidates = combined
                .iter()
                .filter(|item| item.matched_query.as_deref() == Some(*category))
                .cloned()
                .map(|item| (0, item))
                .collect();
            for item in
                rank_and_dedupe_candidates(candidates, polymarket::MACRO_MARKETS_PER_CATEGORY)
            {
                if item.venue == "polymarket" {
                    polymarket_macro.push(item);
                } else {
                    kalshi_macro.push(item);
                }
            }
        }
        let sort_by_vol = |list: &mut Vec<PredictionMarketCandidate>| {
            list.sort_by(|a, b| {
                b.volume_usd
                    .unwrap_or(0.0)
                    .total_cmp(&a.volume_usd.unwrap_or(0.0))
            });
        };
        sort_by_vol(&mut polymarket_macro);
        sort_by_vol(&mut kalshi_macro);
        let cross_venue_markets = merge_cross_venue_macro_markets(&polymarket_macro, &kalshi_macro);

        self.persist_text_items("google_news", fetches.google_news, &mut errors)
            .await;
        self.persist_text_items("seeking_alpha", fetches.seeking_alpha, &mut errors)
            .await;

        let (cftc_macro_cot, cot_histories) = self
            .persist_and_summarize_cot(fetches.cot, options.diff.is_some(), &mut errors)
            .await;
        let (mut fred_macro, fred_errors, mut series_cache) =
            self.aggregate_fred_results_with_cache(fetches.fred).await;
        errors.extend(fred_errors);

        let since = (today - Duration::days(400)).format("%Y-%m-%d").to_string();
        let derived_specs = self
            .compute_and_summarize_derived_fred(&mut series_cache, &mut errors)
            .await;
        fred_macro.extend(derived_specs);
        const CATEGORY_ORDER: &[&str] = &[
            "Rates & Credit",
            "Inflation",
            "Financial Conditions",
            "Volatility",
            "Labor",
            "Recession",
            "Liquidity",
        ];
        fred_macro.sort_by_key(|s| {
            CATEGORY_ORDER
                .iter()
                .position(|c| *c == s.category)
                .unwrap_or(CATEGORY_ORDER.len())
        });

        let treasury_daily = self
            .persist_and_summarize_treasury_daily(
                fetches.tga,
                fetches.debt,
                &since,
                &mut series_cache,
                &mut errors,
            )
            .await;
        let (macro_news_velocity, macro_headlines) = self
            .macro_headlines_and_velocity(macro_symbol, now_ts)
            .await?;

        let yield_curve_states = compute_yield_curve_states(&fred_macro);
        let copper_gold = compute_copper_gold_metric(&cftc_macro_cot, None, None);
        let synthesis = evaluate_macro_regime_synthesis_as_of(
            &fred_macro,
            &cftc_macro_cot,
            &cross_venue_markets,
            macro_news_velocity.as_ref(),
            &macro_headlines,
            &yield_curve_states,
            copper_gold.as_ref(),
            Some(today),
        );
        let historical_diff = options.diff.map(|window| {
            optional_macro_historical_diff(window, today, &series_cache, &cot_histories)
        });

        let mut fred_release_dates: BTreeMap<String, NaiveDate> = BTreeMap::new();
        for (event, res) in fetches.releases {
            if let Ok(Some(dt)) = res {
                fred_release_dates.insert(event.to_string(), dt);
            }
        }
        let upcoming_catalysts = build_upcoming_macro_catalysts(today, &fred_release_dates);

        let mut inactive = Vec::new();
        if self.config.finnhub_api_key.is_none() {
            inactive.push("finnhub (set FINNHUB_API_KEY for analyst ratings, earnings forecasts/surprises, quotes, valuation ratios/5y multiples, and company news)");
        }
        if self.config.fred_api_key.is_none() {
            inactive.push("fred (set FRED_API_KEY for rates, credit, inflation, labor, financial conditions, and liquidity indicators)");
        }

        let macro_diagnostics = Some(compute_macro_diagnostics(
            &fred_macro,
            &cftc_macro_cot,
            &implied_fed_path,
            &cross_venue_markets,
            &yield_curve_states,
            Some(today),
        ));
        let data_completeness = compute_macro_data_completeness(
            &fred_macro,
            &treasury_daily,
            &cftc_macro_cot,
            copper_gold.is_some(),
            &cross_venue_markets,
            &implied_fed_path,
            macro_news_velocity.as_ref(),
            &errors,
            self.config.fred_api_key.is_some(),
            today,
        );

        let mut report = MacroRegimeReport {
            as_of_utc: now.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            data_completeness,
            macro_diagnostics,
            synthesis,
            implied_fed_path,
            cross_venue_markets,
            polymarket_macro,
            kalshi_macro,
            cftc_macro_cot,
            fred_macro,
            treasury_daily,
            yield_curve_states,
            copper_gold,
            macro_news_velocity,
            historical_diff,
            upcoming_catalysts,
            trust_boundary: UNTRUSTED_TEXT_BOUNDARY.to_string(),
            macro_headlines,
            source_errors: errors,
            optional_enhancers_inactive: inactive,
        };
        report.apply_view_filter(options.section, options.compact);
        Ok(report)
    }

    async fn fetch_macro_sources(
        &self,
        force_refresh: bool,
        today: NaiveDate,
    ) -> MacroSourceFetches {
        let macro_symbol = MACRO_REGIME_SYMBOL;
        let (
            poly_res,
            kalshi_res,
            gnews_res,
            sa_res,
            cot_res,
            fred_res,
            tga_res,
            debt_res,
            rel_res,
        ) = tokio::join!(
            self.run_source_task(
                "polymarket",
                macro_symbol,
                SourceClass::NonCoreCrowd,
                polymarket::search_macro_markets(&self.clients, &self.db, force_refresh),
            ),
            self.run_source_task(
                "kalshi",
                macro_symbol,
                SourceClass::NonCoreCrowd,
                kalshi::search_macro_markets(&self.clients, &self.db, force_refresh),
            ),
            self.run_source_task(
                "google_news",
                macro_symbol,
                SourceClass::NonCoreCrowd,
                social::fetch_google_news_rss(
                    &self.clients,
                    &self.db,
                    macro_symbol,
                    "Federal Reserve OR US recession OR inflation",
                    None,
                    force_refresh,
                ),
            ),
            self.run_source_task(
                "seeking_alpha",
                macro_symbol,
                SourceClass::NonCoreCrowd,
                social::fetch_seeking_alpha_market_news_rss(
                    &self.clients,
                    &self.db,
                    macro_symbol,
                    force_refresh,
                ),
            ),
            async {
                join_all(
                    cftc::MACRO_COT_CONTRACTS
                        .iter()
                        .map(|(code, name)| async move {
                            let (legacy, detailed) = tokio::join!(
                                self.run_source_task(
                                    "cftc_cot",
                                    code,
                                    SourceClass::Core,
                                    cftc::fetch_cftc_cot(
                                        &self.clients,
                                        &self.db,
                                        code,
                                        force_refresh
                                    ),
                                ),
                                self.run_source_task(
                                    "cftc_detailed",
                                    code,
                                    SourceClass::Core,
                                    cftc::fetch_cftc_detailed_cot(
                                        &self.clients,
                                        &self.db,
                                        code,
                                        force_refresh,
                                    ),
                                ),
                            );
                            (*code, *name, legacy, detailed)
                        }),
                )
                .await
            },
            async {
                join_all(fred::MACRO_FRED_SERIES.iter().map(|spec| async move {
                    let res = self
                        .run_source_task(
                            "fred",
                            spec.id,
                            SourceClass::Core,
                            self.fetch_macro_fred_spec(spec, force_refresh),
                        )
                        .await;
                    (spec, res)
                }))
                .await
            },
            self.run_source_task(
                "treasury",
                "tga",
                SourceClass::Core,
                treasury::fetch_daily_tga(&self.clients, &self.db, force_refresh),
            ),
            self.run_source_task(
                "treasury",
                "debt",
                SourceClass::Core,
                treasury::fetch_daily_public_debt(&self.clients, &self.db, force_refresh),
            ),
            async {
                join_all(fred::FRED_MACRO_RELEASES.iter().map(
                    |(release_id, event, _)| async move {
                        let res = self
                            .run_source_task(
                                "fred",
                                event,
                                SourceClass::Core,
                                fred::fetch_fred_next_release_date(
                                    &self.clients,
                                    &self.db,
                                    *release_id,
                                    self.config.fred_api_key.as_deref(),
                                    today,
                                    force_refresh,
                                ),
                            )
                            .await;
                        (*event, res)
                    },
                ))
                .await
            },
        );

        MacroSourceFetches {
            polymarket: poly_res,
            kalshi: kalshi_res,
            google_news: gnews_res,
            seeking_alpha: sa_res,
            cot: cot_res,
            fred: fred_res,
            tga: tga_res,
            debt: debt_res,
            releases: rel_res,
        }
    }

    async fn fetch_macro_fred_spec(
        &self,
        spec: &fred::FredSeriesSpec,
        force_refresh: bool,
    ) -> Result<Option<Vec<MacroSeriesObservationRecord>>> {
        if spec.id == "VIXCLS" {
            match fred::fetch_cboe_vix_history(&self.clients, &self.db, force_refresh).await {
                Ok(rows) => Ok(Some(rows)),
                Err(cboe_err) => {
                    tracing::warn!(error = %cboe_err, "Cboe VIX fetch failed; falling back to FRED VIXCLS");
                    match fred::fetch_fred_series(
                        &self.clients,
                        &self.db,
                        spec.id,
                        self.config.fred_api_key.as_deref(),
                        force_refresh,
                    )
                    .await
                    {
                        Ok(Some(rows)) => Ok(Some(rows)),
                        Ok(None) => Err(cboe_err),
                        Err(fred_err) => Err(fred_err),
                    }
                }
            }
        } else if spec.id == "VIX3M" {
            fred::fetch_cboe_vix3m_history(&self.clients, &self.db, force_refresh)
                .await
                .map(Some)
        } else {
            fred::fetch_fred_series(
                &self.clients,
                &self.db,
                spec.id,
                self.config.fred_api_key.as_deref(),
                force_refresh,
            )
            .await
        }
    }

    async fn persist_and_summarize_cot(
        &self,
        cot_results: CotFetchResults,
        want_histories: bool,
        errors: &mut Vec<SourceErrorRecord>,
    ) -> (
        Vec<CftcCotStats>,
        Vec<(&'static str, &'static str, Vec<CftcCotRecord>)>,
    ) {
        let mut prepared = Vec::with_capacity(cot_results.len());
        for (code, name, legacy_res, detailed_res) in cot_results {
            let legacy_rows = match legacy_res {
                Ok(rows) => rows,
                Err(e) => {
                    errors.push(SourceErrorRecord::new(
                        format!("cftc_cot:{code}"),
                        format!("{name}: {e}"),
                    ));
                    Vec::new()
                }
            };
            let detailed_rows = match detailed_res {
                Ok(rows) => rows,
                Err(e) => {
                    tracing::warn!(contract = code, error = %e, "detailed CFTC COT fetch failed");
                    Vec::new()
                }
            };
            prepared.push((
                code,
                name,
                cftc::merge_legacy_and_detailed_cot(legacy_rows, detailed_rows),
            ));
        }

        let db_res = self
            .db
            .with_conn(move |conn| {
                let tx = conn.transaction()?;
                for (_, _, merged) in &prepared {
                    upsert_cftc_cot_reports_tx(&tx, merged)?;
                }
                tx.commit()?;
                let mut out = Vec::with_capacity(prepared.len());
                for (code, name, _) in prepared {
                    let rows = get_cftc_cot_reports_conn(conn, code, 52)?;
                    out.push((code, name, rows));
                }
                Ok(out)
            })
            .await;

        let mut cftc_macro_cot = Vec::new();
        let mut cot_histories: Vec<(&str, &str, Vec<CftcCotRecord>)> = Vec::new();
        match db_res {
            Ok(loaded) => {
                for (code, name, rows) in loaded {
                    if !rows.is_empty() {
                        cftc_macro_cot.push(compute_cftc_cot_stats(&rows, code, name));
                        if want_histories {
                            cot_histories.push((code, name, rows));
                        }
                    }
                }
            }
            Err(e) => errors.push(SourceErrorRecord::new("cftc_cot", e.to_string())),
        }
        (cftc_macro_cot, cot_histories)
    }

    async fn persist_and_summarize_treasury_daily(
        &self,
        tga_res: Result<Vec<MacroSeriesObservationRecord>>,
        debt_res: Result<Vec<MacroSeriesObservationRecord>>,
        since: &str,
        series_cache: &mut HashMap<String, Vec<MacroSeriesObservationRecord>>,
        errors: &mut Vec<SourceErrorRecord>,
    ) -> Vec<FredSeriesSummary> {
        let mut to_upsert = Vec::new();
        for (source_tag, res) in [("treasury:tga", tga_res), ("treasury:debt", debt_res)] {
            match res {
                Ok(rows) => to_upsert.push(rows),
                Err(e) => errors.push(SourceErrorRecord::new(source_tag, e.to_string())),
            }
        }
        let since_owned = since.to_string();
        let db_res = self
            .db
            .with_conn(move |conn| {
                let tx = conn.transaction()?;
                for rows in &to_upsert {
                    upsert_macro_series_observations_tx(&tx, rows)?;
                }
                tx.commit()?;
                let tga = get_macro_series_observations_conn(
                    conn,
                    treasury::TREASURY_DAILY_TGA_SPEC.id,
                    &since_owned,
                )?;
                let debt = get_macro_series_observations_conn(
                    conn,
                    treasury::TREASURY_PUBLIC_DEBT_SPEC.id,
                    &since_owned,
                )?;
                Ok((tga, debt))
            })
            .await;

        let mut treasury_daily = Vec::new();
        match db_res {
            Ok((tga, debt)) => {
                for (spec, rows) in [
                    (treasury::TREASURY_DAILY_TGA_SPEC, tga),
                    (treasury::TREASURY_PUBLIC_DEBT_SPEC, debt),
                ] {
                    if let Some(summary) = summarize_fred_series(&spec, &rows) {
                        treasury_daily.push(summary);
                    }
                    if !rows.is_empty() {
                        series_cache.insert(spec.id.to_string(), rows);
                    }
                }
            }
            Err(e) => errors.push(SourceErrorRecord::new(
                "treasury",
                format!("failed reading/saving observations: {e}"),
            )),
        }
        treasury_daily
    }

    async fn macro_headlines_and_velocity(
        &self,
        macro_symbol: &str,
        now_ts: i64,
    ) -> Result<(Option<MacroNewsVelocityStats>, Vec<EvidenceItem>)> {
        let macro_sources = self.config.macro_news_sources();
        let velocity_since = now_ts - 35 * 86_400;
        let sym = macro_symbol.to_string();
        let (velocity_rows, raw_headlines) = self
            .db
            .with_conn(move |conn| {
                let vel =
                    query_text_evidence_conn(conn, &sym, macro_sources, Some(velocity_since), 300)?;
                let headlines = query_text_evidence_conn(conn, &sym, macro_sources, None, 40)?;
                Ok((vel, headlines))
            })
            .await?;
        let macro_news_velocity = Some(compute_macro_news_velocity(&velocity_rows, now_ts));
        let mut deduped_headlines = deduplicate_macro_headlines(raw_headlines);
        deduped_headlines.truncate(8);
        Ok((macro_news_velocity, to_evidence_items(deduped_headlines)))
    }

    async fn compute_and_summarize_derived_fred(
        &self,
        series_cache: &mut HashMap<String, Vec<MacroSeriesObservationRecord>>,
        errors: &mut Vec<SourceErrorRecord>,
    ) -> Vec<FredSeriesSummary> {
        let get = |id: &str| -> &[MacroSeriesObservationRecord] {
            series_cache.get(id).map_or(&[], Vec::as_slice)
        };
        let derived_sets = [
            (
                DERIVED_NET_LIQUIDITY_SPEC,
                compute_net_liquidity_series(get("WALCL"), get("WTREGEN"), get("RRPONTSYD")),
            ),
            (
                DERIVED_HY_IG_SPREAD_SPEC,
                compute_hy_ig_spread_series(get("BAMLH0A0HYM2"), get("BAMLC0A0CM")),
            ),
            (
                DERIVED_SOFR_IORB_SPEC,
                compute_sofr_iorb_spread_series(get("SOFR"), get("IORB")),
            ),
            (
                DERIVED_VIX_VIX3M_SPEC,
                compute_vix_vix3m_ratio_series(get("VIXCLS"), get("VIX3M")),
            ),
        ];

        let mut derived_summaries = Vec::new();
        let mut to_persist = Vec::new();
        for (spec, rows) in derived_sets {
            if rows.is_empty() {
                continue;
            }
            if let Some(summary) = summarize_fred_series(&spec, &rows) {
                derived_summaries.push(summary);
            }
            series_cache.insert(spec.id.to_string(), rows.clone());
            to_persist.push(rows);
        }
        if !to_persist.is_empty()
            && let Err(e) = self
                .db
                .with_conn(move |conn| {
                    let tx = conn.transaction()?;
                    for rows in &to_persist {
                        upsert_macro_series_observations_tx(&tx, rows)?;
                    }
                    tx.commit()?;
                    Ok(())
                })
                .await
        {
            errors.push(SourceErrorRecord::new(
                "fred:derived",
                format!("failed persisting derived observations: {e}"),
            ));
        }
        derived_summaries
    }

    #[doc(hidden)]
    pub async fn aggregate_fred_results(
        &self,
        results: Vec<(
            &fred::FredSeriesSpec,
            Result<Option<Vec<MacroSeriesObservationRecord>>>,
        )>,
    ) -> (Vec<FredSeriesSummary>, Vec<SourceErrorRecord>) {
        let (summaries, errors, _) = self.aggregate_fred_results_with_cache(results).await;
        (summaries, errors)
    }

    async fn aggregate_fred_results_with_cache(
        &self,
        results: Vec<(
            &fred::FredSeriesSpec,
            Result<Option<Vec<MacroSeriesObservationRecord>>>,
        )>,
    ) -> (
        Vec<FredSeriesSummary>,
        Vec<SourceErrorRecord>,
        HashMap<String, Vec<MacroSeriesObservationRecord>>,
    ) {
        let mut errors = Vec::new();
        if self.config.fred_api_key.is_none() {
            errors.push(SourceErrorRecord::new(
                "fred",
                "FRED_API_KEY not configured; FRED API series skipped (zero-key Cboe VIX still fetched)",
            ));
        }
        let since = (Utc::now().date_naive() - Duration::days(400))
            .format("%Y-%m-%d")
            .to_string();

        let mut active_specs = Vec::with_capacity(results.len());
        let mut upsert_batches = Vec::new();
        for (spec, result) in results {
            match result {
                Ok(Some(rows)) => {
                    if !rows.is_empty() {
                        upsert_batches.push(rows);
                    }
                    active_specs.push(spec);
                }
                Ok(None) => continue,
                Err(e) => {
                    errors.push(SourceErrorRecord::new(
                        format!("fred:{}", spec.id),
                        e.to_string(),
                    ));
                    active_specs.push(spec);
                }
            }
        }

        let spec_ids: Vec<&'static str> = active_specs.iter().map(|s| s.id).collect();
        let db_res = self
            .db
            .with_conn(move |conn| {
                if !upsert_batches.is_empty() {
                    let tx = conn.transaction()?;
                    for rows in &upsert_batches {
                        upsert_macro_series_observations_tx(&tx, rows)?;
                    }
                    tx.commit()?;
                }
                let mut out = Vec::with_capacity(spec_ids.len());
                for id in spec_ids {
                    out.push((id, get_macro_series_observations_conn(conn, id, &since)?));
                }
                Ok(out)
            })
            .await;

        let mut summaries = Vec::new();
        let mut series_cache = HashMap::new();
        match db_res {
            Ok(loaded) => {
                for (spec, (_, rows)) in active_specs.into_iter().zip(loaded) {
                    if let Some(summary) = summarize_fred_series(spec, &rows) {
                        summaries.push(summary);
                    }
                    if !rows.is_empty() {
                        series_cache.insert(spec.id.to_string(), rows);
                    }
                }
            }
            Err(e) => errors.push(SourceErrorRecord::new(
                "fred",
                format!("failed reading/saving cached observations: {e}"),
            )),
        }
        (summaries, errors, series_cache)
    }
}
