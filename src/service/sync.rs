use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::time::Duration as StdDuration;

use chrono::{DateTime, Duration, NaiveDate, Utc};
use futures::future::join_all;
use futures::stream::{self, StreamExt};

use crate::config::{DEFAULT_DB_FILENAME, MACRO_REGIME_SYMBOL};
use crate::db::cache::{cache_stats_conn, prune_expired_cache_conn, quota_list_conn};
use crate::db::repo::{
    CftcCotRecord, CompanyValuationRecord, EPS_SNAPSHOT_RETENTION_DAYS,
    MacroSeriesObservationRecord, RetailChatterRecord, TextEvidenceRecord, TickerRecord,
    clear_wiki_history_tx, get_cftc_cot_reports_conn, get_daily_metrics_conn,
    get_macro_series_observations_conn, list_tickers_conn, query_text_evidence_conn,
    replace_insider_transactions_for_symbol_tx, replace_upcoming_earnings_records_tx,
    set_issuer_class_conn, upsert_analyst_recommendations_tx, upsert_cftc_cot_reports_tx,
    upsert_company_valuation_conn, upsert_earnings_records_tx, upsert_eps_estimate_snapshots_tx,
    upsert_insider_sync_meta_conn, upsert_macro_series_observations_tx, upsert_market_quote_conn,
    upsert_text_evidence_tx, upsert_ticker_conn, upsert_wiki_views_tx,
};
use crate::error::{Result, SourceErrorRecord};
use crate::sources::polymarket::PredictionMarketCandidate;
use crate::sources::{
    apewisdom, cftc, clean_snippet, deduplicate_macro_headlines, edgar, finnhub, finra, fred,
    kalshi, polymarket, social, treasury, wikipedia,
};
use crate::stats::{
    COT_MAX_AGE_DAYS, CftcCotStats, DERIVED_HY_IG_SPREAD_SPEC, DERIVED_NET_LIQUIDITY_SPEC,
    DERIVED_SOFR_IORB_SPEC, DERIVED_VIX_VIX3M_SPEC, IssuerClass, MacroDiffWindow,
    MacroHistoricalDiff, MacroNewsVelocityStats, MetricStatus, build_upcoming_macro_catalysts,
    compute_cftc_cot_stats, compute_copper_gold_metric, compute_hy_ig_spread_series,
    compute_implied_fed_path_as_of, compute_macro_diagnostics, compute_macro_historical_diff,
    compute_macro_news_velocity, compute_net_liquidity_series, compute_sofr_iorb_spread_series,
    compute_vix_vix3m_ratio_series, compute_wiki_stats, compute_yield_curve_states,
    evaluate_macro_regime_synthesis_as_of, fred_series_max_age_days,
    merge_cross_venue_macro_markets,
};

use super::{
    CvcService, EvidenceItem, FredSeriesSummary, MacroDataCompleteness, MacroRegimeOptions,
    MacroRegimeReport, SyncStatusReport, UNTRUSTED_TEXT_BOUNDARY, filter_macro_market_candidates,
    normalize_symbol, rank_and_dedupe_candidates, summarize_fred_series,
};

const SYNC_TICKER_CONCURRENCY: usize = 4;
const SOURCE_FETCH_DEADLINE: StdDuration = StdDuration::from_secs(90);

#[expect(
    clippy::too_many_arguments,
    reason = "gathers every macro feed status into a deterministic completeness block"
)]
fn compute_macro_data_completeness(
    fred_macro: &[FredSeriesSummary],
    treasury_daily: &[FredSeriesSummary],
    cftc_macro_cot: &[CftcCotStats],
    has_copper_gold: bool,
    cross_venue_markets: &[crate::stats::CrossVenueMacroMarket],
    implied_fed_path: &[crate::stats::ImpliedFedMeetingPath],
    macro_news_velocity: Option<&MacroNewsVelocityStats>,
    errors: &[SourceErrorRecord],
    fred_configured: bool,
    today: NaiveDate,
) -> MacroDataCompleteness {
    let mut present_feeds = Vec::new();
    let mut degraded_feeds = Vec::new();
    let mut missing_core_series = Vec::new();
    let mut stale_series = Vec::new();

    const EXPECTED_CORE_SERIES: &[&str] = &[
        "BAMLH0A0HYM2",
        "BAMLC0A0CM",
        "T10Y2Y",
        "T10Y3M",
        "DFII10",
        "SOFR",
        "IORB",
        "T5YIFR",
        "NFCI",
        "VIXCLS",
        "VIX3M",
        "ICSA",
        "CCSA",
        "SAHMREALTIME",
        "WALCL",
        "RRPONTSYD",
        "WTREGEN",
        "DERIVED_NET_LIQUIDITY",
        "DERIVED_HY_IG_SPREAD",
        "DERIVED_SOFR_IORB_BPS",
        "DERIVED_VIX_VIX3M_RATIO",
    ];

    let present_ids: HashSet<&str> = fred_macro.iter().map(|s| s.series_id.as_str()).collect();
    for id in EXPECTED_CORE_SERIES {
        if !present_ids.contains(id) {
            missing_core_series.push((*id).to_string());
        }
    }
    for s in fred_macro.iter().chain(treasury_daily.iter()) {
        if let Ok(obs) = NaiveDate::parse_from_str(s.observation_date.trim(), "%Y-%m-%d") {
            let age = (today - obs).num_days();
            if age > fred_series_max_age_days(&s.series_id) {
                stale_series.push(format!(
                    "{} ({}, {}d old)",
                    s.series_id, s.observation_date, age
                ));
            }
        }
    }

    if !fred_macro.is_empty() {
        let non_vix = fred_macro.iter().any(|s| {
            !matches!(
                s.series_id.as_str(),
                "VIXCLS" | "VIX3M" | "DERIVED_VIX_VIX3M_RATIO"
            )
        });
        if non_vix {
            present_feeds.push("fred_macro".to_string());
        }
        if present_ids.contains("VIXCLS") {
            present_feeds.push("cboe_vix".to_string());
        }
    }
    if !fred_configured {
        degraded_feeds.push("fred_api_key_inactive".to_string());
    }
    if !treasury_daily.is_empty() {
        present_feeds.push("treasury_daily".to_string());
    } else {
        degraded_feeds.push("treasury_daily_missing".to_string());
    }

    let ok_cot = cftc_macro_cot
        .iter()
        .filter(|c| c.status == MetricStatus::Ok)
        .count();
    let thin_or_missing_cot = cftc_macro_cot.len().saturating_sub(ok_cot);
    if !cftc_macro_cot.is_empty() {
        present_feeds.push("cftc_macro_cot".to_string());
    } else {
        degraded_feeds.push("cftc_macro_cot_missing".to_string());
    }
    if thin_or_missing_cot > 0 {
        degraded_feeds.push(format!(
            "cftc_macro_cot_degraded ({thin_or_missing_cot}/{} non-ok)",
            cftc_macro_cot.len()
        ));
    }
    for c in cftc_macro_cot {
        if let Some(as_of) = c.as_of.as_deref()
            && let Ok(obs) = NaiveDate::parse_from_str(as_of.trim(), "%Y-%m-%d")
        {
            let age = (today - obs).num_days();
            if age > COT_MAX_AGE_DAYS {
                stale_series.push(format!("COT:{} ({}, {}d old)", c.contract_code, as_of, age));
            }
        }
    }
    if !has_copper_gold {
        degraded_feeds.push("copper_gold_missing".to_string());
    }

    if !cross_venue_markets.is_empty() || !implied_fed_path.is_empty() {
        present_feeds.push("prediction_markets".to_string());
    } else {
        degraded_feeds.push("prediction_markets_empty".to_string());
    }

    match macro_news_velocity {
        Some(nv) if nv.status == MetricStatus::Ok => present_feeds.push("macro_news".to_string()),
        Some(nv) => {
            present_feeds.push("macro_news".to_string());
            degraded_feeds.push(format!("macro_news_velocity_{:?}", nv.status).to_lowercase());
        }
        None => degraded_feeds.push("macro_news_velocity_missing".to_string()),
    }

    let mut cap_reasons = Vec::new();
    let labor_missing = !present_ids.contains("SAHMREALTIME") || !present_ids.contains("ICSA");
    let credit_or_curve_missing =
        !present_ids.contains("BAMLH0A0HYM2") || !present_ids.contains("T10Y2Y");
    let low = !fred_configured || (labor_missing && credit_or_curve_missing) || errors.len() >= 3;
    if !fred_configured {
        cap_reasons.push(
            "FRED_API_KEY inactive (labor, credit, curve, liquidity ground truth absent)"
                .to_string(),
        );
    } else if labor_missing && credit_or_curve_missing {
        cap_reasons.push("core FRED labor/credit/curve series missing".to_string());
    }
    if errors.len() >= 3 {
        cap_reasons.push(format!("{} upstream source errors", errors.len()));
    }

    let moderate = !low
        && (!missing_core_series.is_empty()
            || !stale_series.is_empty()
            || !degraded_feeds.is_empty()
            || !errors.is_empty());
    if moderate {
        if !missing_core_series.is_empty() {
            cap_reasons.push(format!(
                "{} core series missing ({})",
                missing_core_series.len(),
                missing_core_series
                    .iter()
                    .take(4)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !stale_series.is_empty() {
            cap_reasons.push(format!("{} stale series", stale_series.len()));
        }
        if !degraded_feeds.is_empty() {
            cap_reasons.push(degraded_feeds.join("; "));
        }
        if !errors.is_empty() {
            cap_reasons.push(format!("{} upstream source error(s)", errors.len()));
        }
    }

    let confidence_cap = if low {
        "low"
    } else if moderate {
        "moderate"
    } else {
        "high"
    }
    .to_string();

    MacroDataCompleteness {
        confidence_cap,
        cap_reasons,
        present_feeds,
        missing_core_series,
        stale_series,
        degraded_feeds,
        view_filtered: false,
    }
}

async fn with_source_deadline<T>(
    deadline: StdDuration,
    source: &'static str,
    symbol: &str,
    fut: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::time::timeout(deadline, fut)
        .await
        .unwrap_or_else(|_| {
            Err(crate::error::CvcError::source(
                source,
                format!("{symbol}: timed out after {} seconds", deadline.as_secs()),
            ))
        })
}

fn normalize_unique_symbols(list: Vec<String>) -> Result<Vec<String>> {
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

        let MacroSourceFetches {
            polymarket: poly_res,
            kalshi: kalshi_res,
            google_news: gnews_res,
            seeking_alpha: sa_macro_res,
            cot: cot_results,
            fred: fred_results,
            tga: tga_res,
            debt: debt_res,
            releases: release_results,
        } = self.fetch_macro_sources(force_refresh, today).await;

        let mut polymarket_macro = match poly_res {
            Ok(list) => filter_macro_market_candidates(list, now_ts),
            Err(e) => {
                errors.push(SourceErrorRecord::new("polymarket", e.to_string()));
                Vec::new()
            }
        };
        let mut kalshi_macro = match kalshi_res {
            Ok(list) => filter_macro_market_candidates(list, now_ts),
            Err(e) => {
                errors.push(SourceErrorRecord::new("kalshi", e.to_string()));
                Vec::new()
            }
        };
        let combined = polymarket_macro
            .drain(..)
            .chain(kalshi_macro.drain(..))
            .collect::<Vec<_>>();

        // Compute normalized Implied Fed Path across all filtered upcoming rate-decision contracts
        // before deduplicating per event for the display table.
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
        let cross_venue_markets = merge_cross_venue_macro_markets(&polymarket_macro, &kalshi_macro);

        self.persist_text_items("google_news", gnews_res, &mut errors)
            .await;
        self.persist_text_items("seeking_alpha", sa_macro_res, &mut errors)
            .await;

        let (cftc_macro_cot, cot_histories) = self
            .persist_and_summarize_cot(cot_results, options.diff.is_some(), &mut errors)
            .await;

        let (mut fred_macro, fred_errors, mut series_cache) =
            self.aggregate_fred_results_with_cache(fred_results).await;
        errors.extend(fred_errors);

        let since = (today - Duration::days(400)).format("%Y-%m-%d").to_string();

        // Compute and persist derived FRED indicators (Net Liquidity, HY-IG Spread, SOFR-IORB bps),
        // keeping indicators grouped cleanly by category order.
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
                tga_res,
                debt_res,
                &since,
                &mut series_cache,
                &mut errors,
            )
            .await;

        let (macro_news_velocity, macro_headlines) = self
            .macro_headlines_and_velocity(macro_symbol, now_ts)
            .await?;

        // Cross-asset & yield curve state metrics.
        let yield_curve_states = compute_yield_curve_states(&fred_macro);
        let copper_gold = compute_copper_gold_metric(&cftc_macro_cot, None, None);

        // Auto-generated factual synthesis banner & divergence flags (with cadence-aware staleness cutoffs).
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

        // Optional historical diff (--diff 7d | 30d).
        let historical_diff = options.diff.map(|window| {
            optional_macro_historical_diff(window, today, &series_cache, &cot_histories)
        });

        // Upcoming macro catalyst calendar (FRED official dates when configured, else schedule fallback).
        let mut fred_release_dates: BTreeMap<String, NaiveDate> = BTreeMap::new();
        for (event, res) in release_results {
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
            sa_macro_res,
            cot_results,
            fred_results,
            tga_res,
            debt_res,
            release_results,
        ) = tokio::join!(
            with_source_deadline(
                SOURCE_FETCH_DEADLINE,
                "polymarket",
                "macro",
                polymarket::search_macro_markets(&self.clients, &self.db, force_refresh),
            ),
            with_source_deadline(
                SOURCE_FETCH_DEADLINE,
                "kalshi",
                "macro",
                kalshi::search_macro_markets(&self.clients, &self.db, force_refresh),
            ),
            with_source_deadline(
                SOURCE_FETCH_DEADLINE,
                "google_news",
                "macro",
                social::fetch_google_news_rss(
                    &self.clients,
                    &self.db,
                    macro_symbol,
                    "Federal Reserve OR US recession OR inflation",
                    None,
                    force_refresh,
                ),
            ),
            with_source_deadline(
                SOURCE_FETCH_DEADLINE,
                "seeking_alpha",
                "macro",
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
                                with_source_deadline(
                                    SOURCE_FETCH_DEADLINE,
                                    "cftc_cot",
                                    code,
                                    cftc::fetch_cftc_cot(
                                        &self.clients,
                                        &self.db,
                                        code,
                                        force_refresh
                                    ),
                                ),
                                with_source_deadline(
                                    SOURCE_FETCH_DEADLINE,
                                    "cftc_detailed",
                                    code,
                                    cftc::fetch_cftc_detailed_cot(
                                        &self.clients,
                                        &self.db,
                                        code,
                                        force_refresh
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
                    let result = with_source_deadline(
                        SOURCE_FETCH_DEADLINE,
                        "fred",
                        spec.id,
                        self.fetch_macro_fred_spec(spec, force_refresh),
                    )
                    .await;
                    (spec, result)
                }))
                .await
            },
            with_source_deadline(
                SOURCE_FETCH_DEADLINE,
                "treasury",
                "tga",
                treasury::fetch_daily_tga(&self.clients, &self.db, force_refresh),
            ),
            with_source_deadline(
                SOURCE_FETCH_DEADLINE,
                "treasury",
                "debt",
                treasury::fetch_daily_public_debt(&self.clients, &self.db, force_refresh),
            ),
            async {
                join_all(fred::FRED_MACRO_RELEASES.iter().map(
                    |(release_id, event, _)| async move {
                        let res = with_source_deadline(
                            SOURCE_FETCH_DEADLINE,
                            "fred",
                            event,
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
            }
        );
        MacroSourceFetches {
            polymarket: poly_res,
            kalshi: kalshi_res,
            google_news: gnews_res,
            seeking_alpha: sa_macro_res,
            cot: cot_results,
            fred: fred_results,
            tga: tga_res,
            debt: debt_res,
            releases: release_results,
        }
    }

    async fn fetch_macro_fred_spec(
        &self,
        spec: &fred::FredSeriesSpec,
        force_refresh: bool,
    ) -> Result<Option<Vec<MacroSeriesObservationRecord>>> {
        if spec.id == "VIXCLS" {
            // Prefer Cboe's free daily VIX CSV (no 1-day FRED lag); fall back to FRED VIXCLS.
            match fred::fetch_cboe_vix_history(&self.clients, &self.db, force_refresh).await {
                Ok(rows) => Ok(Some(rows)),
                Err(cboe_err) => {
                    tracing::warn!(
                        error = %cboe_err,
                        "Cboe VIX fetch failed; falling back to FRED VIXCLS"
                    );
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
            // Zero-key Cboe 3-Month VIX CSV (no FRED series equivalent).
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
        let macro_headlines = to_evidence_items(deduped_headlines);
        Ok((macro_news_velocity, macro_headlines))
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

    pub async fn sync_and_status(
        &self,
        symbols: Option<Vec<String>>,
        dry_run: bool,
    ) -> Result<SyncStatusReport> {
        let mut errors = Vec::new();
        let synced = if dry_run {
            Vec::new()
        } else {
            self.run_watchlist_sync(symbols, &mut errors).await?
        };

        let (tracked_tickers, (cache_total, cache_active), quota_ledger) = self
            .db
            .with_conn(|conn| {
                let tickers = list_tickers_conn(conn)?
                    .into_iter()
                    .filter(|t| !t.symbol.starts_with("__"))
                    .count();
                let stats = cache_stats_conn(conn)?;
                let quotas = quota_list_conn(conn)?;
                Ok((tickers, stats, quotas))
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
            has_custom_sec_user_agent: self.config.has_custom_sec_ua,
            has_custom_wiki_user_agent: self.config.has_custom_wiki_ua,
            active_optional_sources: self.config.active_optional_sources(),
            quota_ledger,
            source_errors: errors,
        })
    }

    async fn run_watchlist_sync(
        &self,
        symbols: Option<Vec<String>>,
        errors: &mut Vec<SourceErrorRecord>,
    ) -> Result<Vec<String>> {
        let mut synced = Vec::new();
        // Overlap market-wide daily snapshots (ApeWisdom top-200 + Finnhub earnings calendar)
        // with watchlist resolution + FINRA bulk fetch, while keeping finnhub_calendar complete
        // before per-ticker Finnhub calls begin.
        let targets_and_finra_fut = async {
            let targets: Vec<TickerRecord> = match symbols {
                Some(list) if !list.is_empty() => {
                    let wanted = normalize_unique_symbols(list)?;
                    let resolved: Vec<Result<TickerRecord>> =
                        stream::iter(wanted.into_iter().map(|sym| async move {
                            if let Some(t) = self.db.get_ticker(&sym).await? {
                                Ok(t)
                            } else {
                                self.add_or_update_ticker(&sym, None).await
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
                if let Err(e) = with_source_deadline(
                    SOURCE_FETCH_DEADLINE,
                    "finra",
                    "watchlist",
                    self.sync_and_persist_finra(&sym_names, false),
                )
                .await
                {
                    finra_err = Some(SourceErrorRecord::new("finra", e.to_string()));
                }
            }
            Ok::<_, crate::error::CvcError>((targets, finra_err))
        };

        let (ape_res, mkt_eps_res, targets_res) = tokio::join!(
            with_source_deadline(
                SOURCE_FETCH_DEADLINE,
                "apewisdom",
                "market",
                apewisdom::fetch_apewisdom_retail_chatter(&self.clients, &self.db, false),
            ),
            with_source_deadline(
                SOURCE_FETCH_DEADLINE,
                "finnhub_calendar",
                "market",
                finnhub::fetch_market_earnings_calendar_snapshots(&self.clients, &self.db, false),
            ),
            targets_and_finra_fut,
        );
        self.persist_apewisdom(ape_res, errors).await;
        match mkt_eps_res {
            Ok(Some(snapshots)) => {
                if let Err(e) = self.db.upsert_eps_estimate_snapshots(&snapshots).await {
                    errors.push(SourceErrorRecord::new("finnhub_calendar", e.to_string()));
                }
            }
            Ok(None) => {}
            Err(e) => errors.push(SourceErrorRecord::new("finnhub_calendar", e.to_string())),
        }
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
                        false,
                        false,
                        &mut ticker_errors,
                    )
                    .await;
                    if let Err(e) = self
                        .capture_synced_ticker_snapshot(
                            &ticker,
                            true,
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
                tracing::info!(
                    completed,
                    total,
                    symbol = %outcome.1,
                    "ticker sync completed"
                );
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

    pub(super) async fn sync_ticker_sources(
        &self,
        ticker: &mut TickerRecord,
        force_refresh: bool,
        errors: &mut Vec<SourceErrorRecord>,
    ) {
        let sym_slice = vec![ticker.symbol.clone()];
        let (finra_res, ()) = tokio::join!(
            self.sync_and_persist_finra(&sym_slice, force_refresh),
            self.sync_ticker_sources_with_apewisdom(ticker, force_refresh, true, errors)
        );
        if let Err(e) = finra_res {
            errors.push(SourceErrorRecord::new("finra", e.to_string()));
        }
    }

    pub(super) async fn prune_stale_rows(&self) {
        let cutoff = (Utc::now().date_naive() - Duration::days(EPS_SNAPSHOT_RETENTION_DAYS))
            .format("%Y-%m-%d")
            .to_string();
        if let Err(e) = self
            .db
            .with_conn(move |conn| {
                let tx = conn.transaction()?;
                prune_expired_cache_conn(&tx)?;
                crate::db::repo::prune_old_eps_snapshots_conn(&tx, &cutoff)?;
                tx.commit()?;
                Ok(())
            })
            .await
        {
            tracing::warn!(error = %e, "failed pruning stale DB rows");
        }
    }

    async fn sync_and_persist_finra(&self, symbols: &[String], force_refresh: bool) -> Result<()> {
        let rows = finra::fetch_finra_short_volume(&self.clients, &self.db, symbols, force_refresh)
            .await?;
        if !rows.is_empty() {
            self.db.upsert_finra_rows_owned(rows).await?;
        }
        Ok(())
    }

    async fn sync_ticker_sources_with_apewisdom(
        &self,
        ticker: &mut TickerRecord,
        force_refresh: bool,
        sync_apewisdom: bool,
        errors: &mut Vec<SourceErrorRecord>,
    ) {
        let gnews_query = gnews_query_for(ticker);

        let (
            (repaired_wiki_slug, wiki_res),
            edgar_res,
            xbrl_res,
            filing_diff_res,
            gnews_res,
            yahoo_res,
            sa_res,
            ape_res,
            finnhub_data,
        ) = tokio::join!(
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
            async {
                let Some(cik) = &ticker.cik else {
                    return None;
                };
                Some(
                    with_source_deadline(
                        SOURCE_FETCH_DEADLINE,
                        "edgar",
                        &ticker.symbol,
                        edgar::fetch_form4_transactions(
                            &self.clients,
                            &self.db,
                            &ticker.symbol,
                            cik,
                            force_refresh,
                        ),
                    )
                    .await,
                )
            },
            async {
                let Some(cik) = &ticker.cik else {
                    return None;
                };
                Some(
                    with_source_deadline(
                        SOURCE_FETCH_DEADLINE,
                        "edgar_xbrl",
                        &ticker.symbol,
                        edgar::fetch_xbrl_company_facts(
                            &self.clients,
                            &self.db,
                            &ticker.symbol,
                            cik,
                            force_refresh,
                        ),
                    )
                    .await,
                )
            },
            async {
                let Some(cik) = &ticker.cik else {
                    return None;
                };
                Some(
                    with_source_deadline(
                        SOURCE_FETCH_DEADLINE,
                        "edgar_filing_diff",
                        &ticker.symbol,
                        edgar::fetch_filing_text_diffs(
                            &self.clients,
                            &self.db,
                            &ticker.symbol,
                            cik,
                            force_refresh,
                        ),
                    )
                    .await,
                )
            },
            with_source_deadline(
                SOURCE_FETCH_DEADLINE,
                "google_news",
                &ticker.symbol,
                social::fetch_google_news_rss(
                    &self.clients,
                    &self.db,
                    &ticker.symbol,
                    &gnews_query,
                    Some(&ticker.name),
                    force_refresh,
                ),
            ),
            with_source_deadline(
                SOURCE_FETCH_DEADLINE,
                "yahoo",
                &ticker.symbol,
                social::fetch_yahoo_finance_rss(
                    &self.clients,
                    &self.db,
                    &ticker.symbol,
                    Some(&ticker.name),
                    force_refresh,
                ),
            ),
            with_source_deadline(
                SOURCE_FETCH_DEADLINE,
                "seeking_alpha",
                &ticker.symbol,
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
                        with_source_deadline(
                            SOURCE_FETCH_DEADLINE,
                            "apewisdom",
                            &ticker.symbol,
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
            finnhub::fetch_finnhub_for_ticker(
                &self.clients,
                &self.db,
                &ticker.symbol,
                &ticker.name,
                force_refresh,
            )
        );

        if let Some(new_slug) = repaired_wiki_slug {
            ticker.wiki_slug = Some(new_slug);
        }
        if let Some(Err(e)) = wiki_res {
            errors.push(SourceErrorRecord::new("wikipedia", e.to_string()));
        }
        if let Some(res) = edgar_res {
            match res {
                Ok(data) => {
                    if let Err(e) = self.persist_form4_data(&ticker.symbol, data).await {
                        errors.push(SourceErrorRecord::new("edgar", e.to_string()));
                    }
                }
                Err(e) => errors.push(SourceErrorRecord::new("edgar", e.to_string())),
            }
        }
        if let Some(res) = xbrl_res {
            match res {
                Ok(rows) => {
                    if let Err(e) = self.db.upsert_sec_xbrl_quarters_owned(rows).await {
                        errors.push(SourceErrorRecord::new("edgar_xbrl", e.to_string()));
                    }
                }
                Err(e) => errors.push(SourceErrorRecord::new("edgar_xbrl", e.to_string())),
            }
        }
        if let Some(res) = filing_diff_res {
            match res {
                Ok(rows) => {
                    if let Err(e) = self.db.upsert_filing_text_diffs_owned(rows).await {
                        errors.push(SourceErrorRecord::new("edgar_filing_diff", e.to_string()));
                    }
                }
                Err(e) => errors.push(SourceErrorRecord::new("edgar_filing_diff", e.to_string())),
            }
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
        if let Some(res) = ape_res {
            self.persist_apewisdom(res, errors).await;
        }
        self.persist_finnhub_data(finnhub_data, errors).await;
    }

    async fn heal_ambiguous_wiki_slug(&self, ticker: &TickerRecord) -> Option<String> {
        // Self-heal previously cached ambiguous common-noun Wikipedia slugs (e.g., `Apple` fruit
        // -> `Apple_Inc.`, `Alphabet` writing system -> `Alphabet_Inc.`).
        if let Some(cur_slug) = ticker.wiki_slug.as_deref()
            && ticker.cik.is_some()
            && let Ok(Some(better_slug)) = with_source_deadline(
                SOURCE_FETCH_DEADLINE,
                "wikipedia",
                &ticker.symbol,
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
                .with_conn(move |conn| {
                    let tx = conn.transaction()?;
                    upsert_ticker_conn(&tx, &updated)?;
                    clear_wiki_history_tx(&tx, &updated.symbol)?;
                    tx.commit()?;
                    Ok(())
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
        let Some(slug) = &ticker.wiki_slug else {
            return None;
        };
        Some(
            with_source_deadline(SOURCE_FETCH_DEADLINE, "wikipedia", &ticker.symbol, async {
                let points =
                    wikipedia::fetch_wiki_pageviews(&self.clients, &self.db, slug, force_refresh)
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
                // Conditional single-call MediaWiki audit only when pageviews are elevated
                let st =
                    compute_wiki_stats(&daily, Some(slug.clone()), &ticker.symbol, &ticker.name);
                let spiking = st.status == MetricStatus::Ok && crate::stats::is_wiki_spiking(&st);
                if spiking {
                    match wikipedia::fetch_wiki_spike_audit(
                        &self.clients,
                        &self.db,
                        &ticker.symbol,
                        slug,
                        force_refresh,
                    )
                    .await
                    {
                        Ok(rec) => {
                            if let Err(e) = self.db.upsert_wiki_spike_audit(&rec).await {
                                tracing::warn!(
                                    symbol = %ticker.symbol,
                                    error = %e,
                                    "failed persisting Wikipedia spike audit"
                                );
                            }
                        }
                        Err(e) => {
                            tracing::warn!(
                                symbol = %ticker.symbol,
                                error = %e,
                                "failed fetching Wikipedia spike audit"
                            );
                        }
                    }
                }
                Ok(points_len)
            })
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

    async fn persist_form4_data(&self, symbol: &str, data: edgar::Form4SyncData) -> Result<()> {
        let symbol = symbol.to_uppercase();
        let issuer_class = IssuerClass::from_sic(data.sic_code.as_deref()).as_str();
        self.db
            .with_conn(move |conn| {
                let tx = conn.transaction()?;
                replace_insider_transactions_for_symbol_tx(
                    &tx,
                    &symbol,
                    &data.cutoff_date,
                    &data.transactions,
                )?;
                upsert_insider_sync_meta_conn(&tx, &data.sync_meta)?;
                set_issuer_class_conn(&tx, &symbol, Some(issuer_class))?;
                if !data.material_filings.is_empty() {
                    upsert_text_evidence_tx(&tx, &data.material_filings)?;
                }
                tx.commit()?;
                Ok(())
            })
            .await
    }

    async fn persist_text_items(
        &self,
        source: &str,
        res: Result<Vec<TextEvidenceRecord>>,
        errors: &mut Vec<SourceErrorRecord>,
    ) {
        match res {
            Ok(items) => {
                if !items.is_empty()
                    && let Err(e) = self.db.upsert_text_evidence_owned(items).await
                {
                    errors.push(SourceErrorRecord::new(source, e.to_string()));
                }
            }
            Err(e) => errors.push(SourceErrorRecord::new(source, e.to_string())),
        }
    }

    async fn persist_finnhub_data(
        &self,
        data: finnhub::FinnhubTickerData,
        errors: &mut Vec<SourceErrorRecord>,
    ) {
        errors.extend(data.errors);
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
            .with_conn(move |conn| {
                let tx = conn.transaction()?;
                if let Some(q) = quote.as_ref() {
                    upsert_market_quote_conn(&tx, q)?;
                }
                if !news.is_empty() {
                    upsert_text_evidence_tx(&tx, &news)?;
                }
                if !recommendations.is_empty() {
                    upsert_analyst_recommendations_tx(&tx, &recommendations)?;
                }
                if !earnings_surprises.is_empty() {
                    upsert_earnings_records_tx(&tx, &earnings_surprises)?;
                }
                if let Some(cal) = earnings_calendar.as_ref() {
                    replace_upcoming_earnings_records_tx(&tx, &cal.symbol, &cal.upcoming_records)?;
                    if !cal.eps_snapshots.is_empty() {
                        upsert_eps_estimate_snapshots_tx(&tx, &cal.eps_snapshots)?;
                    }
                }
                if let Some(val) = merged_val.as_ref() {
                    upsert_company_valuation_conn(&tx, val)?;
                }
                tx.commit()?;
                Ok(())
            })
            .await
        {
            errors.push(SourceErrorRecord::new("finnhub", e.to_string()));
        }
    }
}

fn optional_macro_historical_diff(
    window: MacroDiffWindow,
    today: NaiveDate,
    series_cache: &HashMap<String, Vec<MacroSeriesObservationRecord>>,
    cot_histories: &[(&str, &str, Vec<CftcCotRecord>)],
) -> MacroHistoricalDiff {
    let all_specs = fred::MACRO_FRED_SERIES.iter().copied().chain([
        DERIVED_NET_LIQUIDITY_SPEC,
        DERIVED_HY_IG_SPREAD_SPEC,
        DERIVED_SOFR_IORB_SPEC,
        DERIVED_VIX_VIX3M_SPEC,
        treasury::TREASURY_DAILY_TGA_SPEC,
        treasury::TREASURY_PUBLIC_DEBT_SPEC,
    ]);
    let mut series_histories = Vec::new();
    for spec in all_specs {
        if let Some(rows) = series_cache.get(spec.id)
            && !rows.is_empty()
        {
            series_histories.push((spec, rows.clone()));
        }
    }
    compute_macro_historical_diff(window, today, &series_histories, cot_histories)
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
            base.market_cap_usd = ext.market_cap_usd.or(base.market_cap_usd);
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

fn to_evidence_items(rows: Vec<TextEvidenceRecord>) -> Vec<EvidenceItem> {
    rows.into_iter()
        .map(|r| {
            let date = DateTime::from_timestamp(r.published_at, 0).map_or_else(
                || "unknown".to_string(),
                |dt| dt.format("%Y-%m-%d").to_string(),
            );
            EvidenceItem {
                date,
                source: r.source,
                text: clean_snippet(&r.title_or_text, 220),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, Utc};

    use super::*;
    use crate::config::AppConfig;
    use crate::db::Db;
    use crate::db::repo::{
        AnalystRecommendationRecord, CompanyValuationRecord, EarningsRecord,
        EpsEstimateSnapshotRecord, InsiderSyncMetaRecord, InsiderTxRecord, MarketQuoteRecord,
        TickerRecord,
    };
    use crate::sources::SourceClients;
    use crate::sources::edgar::Form4SyncData;
    use crate::sources::finnhub::{EarningsCalendarData, FinnhubTickerData};
    use crate::sources::finra::latest_expected_finra_trade_date;

    #[tokio::test]
    async fn persist_helpers_and_cached_sync_write_domain_tables() {
        let db = Db::open_in_memory().await.unwrap();
        let cfg = AppConfig::default();
        let svc =
            CvcService::from_parts(cfg.clone(), db.clone(), SourceClients::new(&cfg).unwrap());
        let now = Utc::now().timestamp();
        let today = Utc::now().format("%Y-%m-%d").to_string();

        db.upsert_ticker(&TickerRecord {
            symbol: "ACME".into(),
            name: "Acme Corp".into(),
            cik: Some("0000123456".into()),
            wiki_slug: Some("Acme_Corp".into()),
            added_at: now,
        })
        .await
        .unwrap();

        // 1. persist_form4_data writes insider transactions, sync meta, and material filings
        let form4 = Form4SyncData {
            cutoff_date: "2026-01-01".into(),
            transactions: vec![InsiderTxRecord {
                accession_no: "0000123456-26-000001".into(),
                line_idx: 0,
                symbol: "ACME".into(),
                filing_date: today.clone(),
                trade_date: today.clone(),
                insider_name: "JANE DOE".into(),
                insider_title: "CEO".into(),
                tx_code: "P".into(),
                shares: 100.0,
                price: 50.0,
                usd_value: 5_000.0,
                is_10b5_1: false,
                is_corporate_insider: true,
                is_ten_pct_owner: false,
                ownership_type: "D".into(),
                nature_of_ownership: None,
                post_tx_shares: Some(1_000.0),
                rpt_owner_cik: Some("0000999999".into()),
                is_amendment: false,
                pre_tx_shares: None,
                is_plan_flagged: false,
                is_footnote_10b5_1: false,
                is_tax_withholding: false,
            }],
            sync_meta: InsiderSyncMetaRecord {
                symbol: "ACME".into(),
                skipped_non_issuer_filings: 2,
                truncated_by_fetch_cap: false,
                updated_at: now,
            },
            sic_code: None,
            material_filings: vec![TextEvidenceRecord {
                id: "sec_8k_1".into(),
                symbol: "ACME".into(),
                source: "sec_filing".into(),
                published_at: now,
                title_or_text: "8-K [2.02]: Beat estimates".into(),
                url: Some("https://www.sec.gov/8k.htm".into()),
            }],
        };
        svc.persist_form4_data("ACME", form4).await.unwrap();
        assert_eq!(
            db.get_insider_transactions("ACME", "2026-01-01")
                .await
                .unwrap()
                .len(),
            1
        );
        svc.persist_form4_data(
            "ACME",
            Form4SyncData {
                cutoff_date: "2026-01-01".into(),
                transactions: Vec::new(),
                sync_meta: InsiderSyncMetaRecord {
                    symbol: "ACME".into(),
                    skipped_non_issuer_filings: 2,
                    truncated_by_fetch_cap: false,
                    updated_at: now,
                },
                material_filings: Vec::new(),
                sic_code: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            db.get_insider_transactions("ACME", "2026-01-01")
                .await
                .unwrap()
                .len(),
            0,
            "empty Form 4 results must still remove stale rows from the filing window"
        );
        assert_eq!(
            db.get_insider_sync_meta("ACME")
                .await
                .unwrap()
                .unwrap()
                .skipped_non_issuer_filings,
            2
        );
        assert_eq!(
            db.get_recent_text_evidence("ACME", &["sec_filing"], 5)
                .await
                .unwrap()
                .len(),
            1
        );
        svc.persist_form4_data(
            "ACME",
            Form4SyncData {
                cutoff_date: "2026-01-01".into(),
                transactions: Vec::new(),
                sync_meta: InsiderSyncMetaRecord {
                    symbol: "ACME".into(),
                    skipped_non_issuer_filings: 0,
                    truncated_by_fetch_cap: true,
                    updated_at: now,
                },
                material_filings: Vec::new(),
                sic_code: None,
            },
        )
        .await
        .unwrap();
        assert!(
            db.get_insider_transactions("ACME", "2026-01-01")
                .await
                .unwrap()
                .is_empty(),
            "truncated cached results must retain replacement semantics"
        );
        assert!(
            db.get_insider_sync_meta("ACME")
                .await
                .unwrap()
                .unwrap()
                .truncated_by_fetch_cap
        );

        // 2. persist_finnhub_data writes quote, news, ratings, surprises, replaces stale upcoming earnings, and merges profile2 + metrics
        db.replace_upcoming_earnings_records(
            "ACME",
            &[EarningsRecord {
                symbol: "ACME".into(),
                period: "2099-01-01".into(),
                record_type: "upcoming".into(),
                quarter: Some(1),
                year: Some(2099),
                actual_eps: None,
                estimate_eps: Some(1.0),
                surprise: None,
                surprise_pct: None,
                revenue_estimate: None,
                revenue_actual: None,
                hour: None,
                updated_at: now,
            }],
        )
        .await
        .unwrap();

        let mut fh_errors = Vec::new();
        svc.persist_finnhub_data(
            FinnhubTickerData {
                quote: Some(MarketQuoteRecord {
                    symbol: "ACME".into(),
                    source: "finnhub".into(),
                    price: 55.0,
                    change: Some(2.0),
                    change_pct: Some(3.8),
                    high: Some(56.0),
                    low: Some(53.0),
                    open: Some(53.5),
                    prev_close: Some(53.0),
                    quote_ts: Some(now),
                    updated_at: now,
                }),
                news: vec![TextEvidenceRecord {
                    id: "fh_1".into(),
                    symbol: "ACME".into(),
                    source: "finnhub".into(),
                    published_at: now,
                    title_or_text: "[Reuters] Acme ships product".into(),
                    url: Some("https://reuters.com/acme".into()),
                }],
                recommendations: vec![AnalystRecommendationRecord {
                    symbol: "ACME".into(),
                    period: "2026-12-01".into(),
                    strong_buy: 5,
                    buy: 5,
                    hold: 2,
                    sell: 0,
                    strong_sell: 0,
                    updated_at: now,
                }],
                earnings_surprises: vec![EarningsRecord {
                    symbol: "ACME".into(),
                    period: "2026-09-30".into(),
                    record_type: "surprise".into(),
                    quarter: Some(3),
                    year: Some(2026),
                    actual_eps: Some(1.2),
                    estimate_eps: Some(1.1),
                    surprise: Some(0.1),
                    surprise_pct: Some(9.09),
                    revenue_estimate: None,
                    revenue_actual: None,
                    hour: None,
                    updated_at: now,
                }],
                earnings_calendar: Some(EarningsCalendarData {
                    symbol: "ACME".into(),
                    upcoming_records: vec![EarningsRecord {
                        symbol: "ACME".into(),
                        period: "2099-02-15".into(),
                        record_type: "upcoming".into(),
                        quarter: Some(1),
                        year: Some(2099),
                        actual_eps: None,
                        estimate_eps: Some(1.3),
                        surprise: None,
                        surprise_pct: None,
                        revenue_estimate: Some(1_000_000.0),
                        revenue_actual: None,
                        hour: Some("amc".into()),
                        updated_at: now,
                    }],
                    eps_snapshots: vec![EpsEstimateSnapshotRecord {
                        symbol: "ACME".into(),
                        target_period: "2099Q1".into(),
                        captured_date: today.clone(),
                        eps_estimate: 1.3,
                        revenue_est: Some(1_000_000.0),
                    }],
                }),
                profile2: Some(CompanyValuationRecord {
                    symbol: "ACME".into(),
                    source: "finnhub".into(),
                    currency: Some("USD".into()),
                    finnhub_industry: Some("Technology".into()),
                    market_cap_usd: Some(5_000_000_000.0),
                    shares_outstanding: Some(100_000_000.0),
                    pe_ttm: None,
                    forward_pe: None,
                    pb_annual: None,
                    equity_p_fcf_ttm: None,
                    ev_to_ebitda_ttm: None,
                    operating_margin_ttm_pct: None,
                    week_52_high: None,
                    week_52_low: None,
                    series_json: None,
                    updated_at: now,
                }),
                basic_financials: Some(CompanyValuationRecord {
                    symbol: "ACME".into(),
                    source: "finnhub".into(),
                    currency: None,
                    finnhub_industry: None,
                    market_cap_usd: None,
                    shares_outstanding: None,
                    pe_ttm: Some(22.5),
                    forward_pe: Some(19.0),
                    pb_annual: Some(4.0),
                    equity_p_fcf_ttm: Some(25.0),
                    ev_to_ebitda_ttm: Some(14.0),
                    operating_margin_ttm_pct: Some(20.0),
                    week_52_high: Some(60.0),
                    week_52_low: Some(35.0),
                    series_json: None,
                    updated_at: now,
                }),
                errors: vec![SourceErrorRecord::new("finnhub_note", "nonfatal")],
            },
            &mut fh_errors,
        )
        .await;

        assert_eq!(fh_errors.len(), 1);
        assert_eq!(
            db.get_market_quote("ACME").await.unwrap().unwrap().price,
            55.0
        );
        let earn = db.get_earnings_records("ACME").await.unwrap();
        assert_eq!(earn.len(), 2);
        assert!(earn.iter().all(|e| e.period != "2099-01-01"));
        assert_eq!(
            db.get_eps_estimate_snapshots("ACME", "2099Q1")
                .await
                .unwrap()
                .len(),
            1
        );
        let val = db.get_company_valuation("ACME").await.unwrap().unwrap();
        assert_eq!(val.finnhub_industry.as_deref(), Some("Technology"));
        assert_eq!(val.pe_ttm, Some(22.5));

        // 3. sync_and_persist_finra reads cached FINRA files and upserts daily_metrics without network
        let anchor = latest_expected_finra_trade_date(Utc::now());
        for offset in 0..95_i64 {
            let day = anchor - Duration::days(offset);
            let ymd_compact = day.format("%Y%m%d").to_string();
            let cache_key = format!("finra:cnms:{ymd_compact}");
            let body = if offset == 0 {
                format!(
                    "Date|Symbol|ShortVolume|ShortExemptVolume|TotalVolume|Market\n{ymd_compact}|ACME|400|0|1000|Q\n"
                )
            } else {
                "__HOLIDAY__".to_string()
            };
            db.cache_put(&cache_key, &body, 3600).await.unwrap();
        }
        svc.sync_and_persist_finra(&["ACME".into()], false)
            .await
            .unwrap();
        let daily = db.get_daily_metrics("ACME", "2000-01-01").await.unwrap();
        assert_eq!(daily.len(), 1);
        assert_eq!(daily[0].finra_short_vol, Some(400.0));
        assert_eq!(daily[0].finra_total_vol, Some(1000.0));

        // 4. capture_synced_ticker_snapshot records today's compact snapshot from synced rows
        let ticker = db.get_ticker("ACME").await.unwrap().unwrap();
        let shared = svc.load_shared_ticker_state().await.ok();
        let mut snap_errors = Vec::new();
        svc.capture_synced_ticker_snapshot(&ticker, false, &mut snap_errors, shared.as_ref())
            .await
            .unwrap();
        let stored = crate::service::TickerSnapshot::from_record(
            db.get_latest_snapshot("ACME").await.unwrap().unwrap(),
        )
        .unwrap();
        assert_eq!(stored.metrics.pe_ttm, Some(22.5));
        assert_eq!(
            stored.metrics.latest_form4_accession.as_deref(),
            None,
            "cleared Form 4 window is reflected in snapshot"
        );
    }

    #[tokio::test]
    async fn source_deadline_isolates_slow_source_and_reports_symbol() {
        let (slow, fast) = tokio::join!(
            with_source_deadline(StdDuration::from_millis(20), "edgar", "NVDA", async {
                tokio::time::sleep(StdDuration::from_millis(200)).await;
                Ok::<usize, crate::error::CvcError>(1)
            }),
            with_source_deadline(StdDuration::from_millis(200), "yahoo", "NVDA", async {
                Ok::<usize, crate::error::CvcError>(42)
            }),
        );
        let err = slow.unwrap_err().to_string();
        assert!(err.contains("edgar") && err.contains("NVDA"), "{err}");
        assert_eq!(fast.unwrap(), 42);
    }

    #[test]
    fn normalize_unique_symbols_dedups_preserving_order() {
        let out = normalize_unique_symbols(vec![
            "nvda".into(),
            "AAPL".into(),
            "NVDA".into(),
            "aapl".into(),
            "msft".into(),
        ])
        .unwrap();
        assert_eq!(out, vec!["NVDA", "AAPL", "MSFT"]);
    }
}
