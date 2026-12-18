use std::collections::{BTreeMap, HashMap};

use chrono::{Duration, NaiveDate, Utc};
use futures::future::join_all;

use crate::config::{MACRO_NEWS_SOURCES, MACRO_REGIME_SYMBOL};
use crate::db::repo::{
    CftcCotRecord, MacroSeriesObservationRecord, TextEvidenceRecord, TickerMetadata,
    get_cftc_cot_reports_conn, get_macro_series_observations_conn,
    list_macro_degraded_sources_conn, query_text_evidence_conn, upsert_cftc_cot_reports_tx,
    upsert_macro_series_observations_tx,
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
    merge_cross_venue_macro_markets, round1,
};

use super::super::{
    CvcService, DegradedSource, EvidenceItem, FredSeriesSummary, MacroCacheFreshness,
    MacroRegimeOptions, MacroRegimeReport, UNTRUSTED_TEXT_BOUNDARY, filter_macro_market_candidates,
    rank_and_dedupe_candidates, summarize_fred_series,
};

const MACRO_ODDS_CACHE_KEY: &str = "macro:odds_snapshot";
const MACRO_ODDS_SNAPSHOT_TTL_SECS: i64 = 7 * 86_400;
pub const MACRO_RELEASES_CACHE_KEY: &str = "macro:fred_release_dates";
const MACRO_RELEASES_SNAPSHOT_TTL_SECS: i64 = 30 * 86_400;

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct MacroOddsSnapshot {
    polymarket: Vec<PredictionMarketCandidate>,
    kalshi: Vec<PredictionMarketCandidate>,
}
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
            let rec = TickerMetadata {
                symbol: macro_symbol.to_string(),
                name: "US Macro Regime".to_string(),
                cik: None,
                wiki_slug: None,
                added_at: now_ts,
            };
            self.db.upsert_cached_ticker(&rec).await?;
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
        if (!polymarket_macro.is_empty() || !kalshi_macro.is_empty())
            && let Ok(odds_json) = serde_json::to_string(&MacroOddsSnapshot {
                polymarket: polymarket_macro.clone(),
                kalshi: kalshi_macro.clone(),
            })
        {
            let _ = self
                .db
                .cache_put(
                    MACRO_ODDS_CACHE_KEY,
                    &odds_json,
                    MACRO_ODDS_SNAPSHOT_TTL_SECS,
                )
                .await;
        }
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

        let mut fred_release_dates = self.load_cached_fred_release_dates().await?;
        let mut has_fresh_releases = false;
        for (event, res) in fetches.releases {
            if let Ok(Some(dt)) = res {
                fred_release_dates.insert(event.to_string(), dt);
                has_fresh_releases = true;
            }
        }
        if has_fresh_releases {
            self.save_cached_fred_release_dates(&fred_release_dates)
                .await;
        }
        let persisted_degraded = self
            .db
            .with_conn(|conn| list_macro_degraded_sources_conn(conn))
            .await?;

        let report = self.assemble_macro_report(MacroReportInputs {
            now,
            today,
            options,
            implied_fed_path,
            cross_venue_markets,
            polymarket_macro,
            kalshi_macro,
            cftc_macro_cot,
            cot_histories,
            fred_macro,
            treasury_daily,
            series_cache,
            macro_news_velocity,
            macro_headlines,
            fred_release_dates,
            errors,
            persisted_degraded,
        });
        Ok(report)
    }

    /// Read-only freshness inspection for cached US macro series, COT, odds, and headlines.
    pub async fn macro_cache_freshness(&self) -> Result<MacroCacheFreshness> {
        let now_ts = Utc::now().timestamp();
        let max_mkt = self.config.max_market_cache_age_hours;
        let max_ts = self
            .db
            .with_conn(move |conn| {
                use rusqlite::OptionalExtension;
                let obs_ts: Option<i64> = conn
                    .prepare_cached("SELECT MAX(fetched_at) FROM macro_series_observations")?
                    .query_row([], |r| r.get(0))?;
                let cot_ts: Option<i64> = conn
                    .prepare_cached("SELECT MAX(updated_at) FROM cftc_cot_reports")?
                    .query_row([], |r| r.get(0))?;
                let odds_ts: Option<i64> = conn
                    .prepare_cached("SELECT fetched_at FROM raw_http_cache WHERE cache_key = ?1")?
                    .query_row(rusqlite::params![MACRO_ODDS_CACHE_KEY], |r| r.get(0))
                    .optional()?;
                Ok([obs_ts, cot_ts, odds_ts].into_iter().flatten().max())
            })
            .await?;

        let has_data = max_ts.is_some();
        let cache_age_hours = max_ts.map(|ts| round1(((now_ts - ts).max(0) as f64) / 3600.0));
        let is_stale = !has_data || max_mkt <= 0.0 || cache_age_hours.is_none_or(|h| h > max_mkt);
        Ok(MacroCacheFreshness {
            has_data,
            cache_age_hours,
            is_stale,
        })
    }

    /// Strictly offline, read-only US macro regime report assembled from local SQLite (zero network or DB writes).
    pub async fn read_cached_macro_regime(
        &self,
        options: MacroRegimeOptions,
    ) -> Result<MacroRegimeReport> {
        let now = Utc::now();
        let now_ts = now.timestamp();
        let today = now.date_naive();
        let since = (today - Duration::days(400)).format("%Y-%m-%d").to_string();
        let want_histories = options.diff.is_some();

        let (
            mut fred_macro,
            mut series_cache,
            treasury_daily,
            cftc_macro_cot,
            cot_histories,
            persisted_degraded,
        ) = self
            .db
            .with_conn(move |conn| {
                let mut series_cache: HashMap<String, Vec<MacroSeriesObservationRecord>> =
                    HashMap::new();
                let mut fred_macro = Vec::new();
                for spec in fred::MACRO_FRED_SERIES {
                    let rows = get_macro_series_observations_conn(conn, spec.id, &since)?;
                    if let Some(summary) = summarize_fred_series(spec, &rows) {
                        fred_macro.push(summary);
                    }
                    if !rows.is_empty() {
                        series_cache.insert(spec.id.to_string(), rows);
                    }
                }

                let mut treasury_daily = Vec::new();
                for spec in [
                    treasury::TREASURY_DAILY_TGA_SPEC,
                    treasury::TREASURY_PUBLIC_DEBT_SPEC,
                ] {
                    let rows = get_macro_series_observations_conn(conn, spec.id, &since)?;
                    if let Some(summary) = summarize_fred_series(&spec, &rows) {
                        treasury_daily.push(summary);
                    }
                    if !rows.is_empty() {
                        series_cache.insert(spec.id.to_string(), rows);
                    }
                }

                let mut cftc_macro_cot = Vec::new();
                let mut cot_histories = Vec::new();
                for &(code, name) in cftc::MACRO_COT_CONTRACTS {
                    let rows = get_cftc_cot_reports_conn(conn, code, 52)?;
                    if !rows.is_empty() {
                        cftc_macro_cot.push(compute_cftc_cot_stats(&rows, code, name));
                        if want_histories {
                            cot_histories.push((code, name, rows));
                        }
                    }
                }
                let persisted_degraded = list_macro_degraded_sources_conn(conn)?;

                Ok((
                    fred_macro,
                    series_cache,
                    treasury_daily,
                    cftc_macro_cot,
                    cot_histories,
                    persisted_degraded,
                ))
            })
            .await?;

        let (derived_specs, _) = summarize_derived_fred_from_cache(&mut series_cache);
        fred_macro.extend(derived_specs);

        let cached_odds = self.db.cache_get(MACRO_ODDS_CACHE_KEY, true).await?;
        let (polymarket_macro, kalshi_macro) = match cached_odds {
            Some(hit) => match serde_json::from_str::<MacroOddsSnapshot>(&hit.body_text) {
                Ok(snap) => (
                    filter_macro_market_candidates(snap.polymarket, now_ts),
                    filter_macro_market_candidates(snap.kalshi, now_ts),
                ),
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        cache_key = MACRO_ODDS_CACHE_KEY,
                        "failed to deserialize cached MacroOddsSnapshot"
                    );
                    (Vec::new(), Vec::new())
                }
            },
            None => (Vec::new(), Vec::new()),
        };
        let combined: Vec<_> = polymarket_macro
            .iter()
            .chain(kalshi_macro.iter())
            .cloned()
            .collect();
        let implied_fed_path = compute_implied_fed_path_as_of(&combined, Some(today));
        let cross_venue_markets = merge_cross_venue_macro_markets(&polymarket_macro, &kalshi_macro);

        let (macro_news_velocity, macro_headlines) = self
            .macro_headlines_and_velocity(MACRO_REGIME_SYMBOL, now_ts)
            .await?;
        let fred_release_dates = self.load_cached_fred_release_dates().await?;

        let report = self.assemble_macro_report(MacroReportInputs {
            now,
            today,
            options,
            implied_fed_path,
            cross_venue_markets,
            polymarket_macro,
            kalshi_macro,
            cftc_macro_cot,
            cot_histories,
            fred_macro,
            treasury_daily,
            series_cache,
            macro_news_velocity,
            macro_headlines,
            fred_release_dates,
            errors: Vec::new(),
            persisted_degraded,
        });
        Ok(report)
    }

    fn assemble_macro_report(&self, mut inputs: MacroReportInputs<'_>) -> MacroRegimeReport {
        const CATEGORY_ORDER: &[&str] = &[
            "Rates & Credit",
            "Inflation",
            "Financial Conditions",
            "Volatility",
            "Labor",
            "Recession",
            "Liquidity",
        ];
        inputs.fred_macro.sort_by_key(|s| {
            CATEGORY_ORDER
                .iter()
                .position(|c| *c == s.category)
                .unwrap_or(CATEGORY_ORDER.len())
        });

        let yield_curve_states = compute_yield_curve_states(&inputs.fred_macro);
        let copper_gold = compute_copper_gold_metric(&inputs.cftc_macro_cot, None, None);
        let synthesis = evaluate_macro_regime_synthesis_as_of(
            &inputs.fred_macro,
            &inputs.cftc_macro_cot,
            &inputs.cross_venue_markets,
            inputs.macro_news_velocity.as_ref(),
            &inputs.macro_headlines,
            &yield_curve_states,
            copper_gold.as_ref(),
            Some(inputs.today),
        );
        let historical_diff = inputs.options.diff.map(|window| {
            optional_macro_historical_diff(
                window,
                inputs.today,
                &inputs.series_cache,
                &inputs.cot_histories,
            )
        });
        let upcoming_catalysts =
            build_upcoming_macro_catalysts(inputs.today, &inputs.fred_release_dates);

        let mut inactive = Vec::new();
        if self.config.finnhub_api_key.is_none() {
            inactive.push("finnhub (set FINNHUB_API_KEY for analyst ratings, earnings forecasts/surprises, quotes, valuation ratios/5y multiples, and company news)");
        }
        if self.config.fred_api_key.is_none() {
            inactive.push("fred (set FRED_API_KEY for rates, credit, inflation, labor, financial conditions, and liquidity indicators)");
        }

        let macro_diagnostics = Some(compute_macro_diagnostics(
            &inputs.fred_macro,
            &inputs.cftc_macro_cot,
            &inputs.implied_fed_path,
            &inputs.cross_venue_markets,
            &yield_curve_states,
            Some(inputs.today),
        ));
        let data_completeness = compute_macro_data_completeness(
            &inputs.fred_macro,
            &inputs.treasury_daily,
            &inputs.cftc_macro_cot,
            copper_gold.is_some(),
            &inputs.cross_venue_markets,
            &inputs.implied_fed_path,
            inputs.macro_news_velocity.as_ref(),
            &inputs.errors,
            &inputs.persisted_degraded,
            self.config.fred_api_key.is_some(),
            inputs.today,
        );

        let mut report = MacroRegimeReport {
            as_of_utc: inputs.now.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            data_completeness,
            macro_diagnostics,
            synthesis,
            implied_fed_path: inputs.implied_fed_path,
            cross_venue_markets: inputs.cross_venue_markets,
            polymarket_macro: inputs.polymarket_macro,
            kalshi_macro: inputs.kalshi_macro,
            cftc_macro_cot: inputs.cftc_macro_cot,
            fred_macro: inputs.fred_macro,
            treasury_daily: inputs.treasury_daily,
            yield_curve_states,
            copper_gold,
            macro_news_velocity: inputs.macro_news_velocity,
            historical_diff,
            upcoming_catalysts,
            trust_boundary: UNTRUSTED_TEXT_BOUNDARY.to_string(),
            macro_headlines: inputs.macro_headlines,
            source_errors: inputs.errors,
            optional_enhancers_inactive: inactive,
        };
        report.apply_view_filter(inputs.options.section, inputs.options.compact);
        report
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
                            let scope = format!("__MACRO__:{code}");
                            let (legacy, detailed) = tokio::join!(
                                self.run_source_task(
                                    "cftc_cot",
                                    &scope,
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
                                    &scope,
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
                    let scope = format!("__MACRO__:{}", spec.id);
                    let res = self
                        .run_source_task(
                            "fred",
                            &scope,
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
                "__MACRO__:tga",
                SourceClass::Core,
                treasury::fetch_daily_tga(&self.clients, &self.db, force_refresh),
            ),
            self.run_source_task(
                "treasury",
                "__MACRO__:debt",
                SourceClass::Core,
                treasury::fetch_daily_public_debt(&self.clients, &self.db, force_refresh),
            ),
            async {
                join_all(fred::FRED_MACRO_RELEASES.iter().map(
                    |(release_id, event, _)| async move {
                        let scope = format!("__MACRO__:{event}");
                        let res = self
                            .run_source_task(
                                "fred",
                                &scope,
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
        let macro_sources = MACRO_NEWS_SOURCES;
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
        let (derived_summaries, to_persist) = summarize_derived_fred_from_cache(series_cache);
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

    pub(super) async fn load_cached_fred_release_dates(
        &self,
    ) -> Result<BTreeMap<String, NaiveDate>> {
        let Some(hit) = self.db.cache_get(MACRO_RELEASES_CACHE_KEY, true).await? else {
            return Ok(BTreeMap::new());
        };
        let raw_map = match serde_json::from_str::<BTreeMap<String, String>>(&hit.body_text) {
            Ok(m) => m,
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    cache_key = MACRO_RELEASES_CACHE_KEY,
                    "failed to deserialize cached FRED release dates"
                );
                return Ok(BTreeMap::new());
            }
        };
        let mut out = BTreeMap::new();
        for (k, v) in raw_map {
            if let Ok(dt) = NaiveDate::parse_from_str(v.trim(), "%Y-%m-%d") {
                out.insert(k, dt);
            }
        }
        Ok(out)
    }

    pub(super) async fn save_cached_fred_release_dates(&self, dates: &BTreeMap<String, NaiveDate>) {
        let serialized: BTreeMap<&str, String> = dates
            .iter()
            .map(|(k, v)| (k.as_str(), v.format("%Y-%m-%d").to_string()))
            .collect();
        if let Ok(releases_json) = serde_json::to_string(&serialized) {
            let _ = self
                .db
                .cache_put(
                    MACRO_RELEASES_CACHE_KEY,
                    &releases_json,
                    MACRO_RELEASES_SNAPSHOT_TTL_SECS,
                )
                .await;
        }
    }
}

struct MacroReportInputs<'a> {
    now: chrono::DateTime<Utc>,
    today: NaiveDate,
    options: MacroRegimeOptions,
    implied_fed_path: Vec<crate::stats::ImpliedFedMeetingPath>,
    cross_venue_markets: Vec<crate::stats::CrossVenueMacroMarket>,
    polymarket_macro: Vec<PredictionMarketCandidate>,
    kalshi_macro: Vec<PredictionMarketCandidate>,
    cftc_macro_cot: Vec<CftcCotStats>,
    cot_histories: Vec<(&'a str, &'a str, Vec<CftcCotRecord>)>,
    fred_macro: Vec<FredSeriesSummary>,
    treasury_daily: Vec<FredSeriesSummary>,
    series_cache: HashMap<String, Vec<MacroSeriesObservationRecord>>,
    macro_news_velocity: Option<MacroNewsVelocityStats>,
    macro_headlines: Vec<EvidenceItem>,
    fred_release_dates: BTreeMap<String, NaiveDate>,
    errors: Vec<SourceErrorRecord>,
    persisted_degraded: Vec<DegradedSource>,
}

fn summarize_derived_fred_from_cache(
    series_cache: &mut HashMap<String, Vec<MacroSeriesObservationRecord>>,
) -> (
    Vec<FredSeriesSummary>,
    Vec<Vec<MacroSeriesObservationRecord>>,
) {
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
    (derived_summaries, to_persist)
}

#[cfg(test)]
mod tests {
    use super::MacroOddsSnapshot;

    #[test]
    fn legacy_macro_odds_snapshot_missing_venue_arrays_deserializes() {
        let empty: MacroOddsSnapshot = serde_json::from_str("{}").expect("empty MacroOddsSnapshot");
        assert!(empty.polymarket.is_empty());
        assert!(empty.kalshi.is_empty());
    }
}
