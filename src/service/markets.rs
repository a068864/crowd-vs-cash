use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::{DateTime, Utc};
use futures::future::join_all;

use crate::db::repo::{
    EventLinkRecord, LinkBasis, PredictionSnapshotRecord, insert_prediction_snapshot_with_depth_tx,
    upsert_event_link_with_basis_conn,
};
use crate::error::{CvcError, Result, SourceErrorRecord};
use crate::sources::polymarket::{MarketQuote, PredictionMarketCandidate};
use crate::sources::{
    candidate_matches_query, clean_snippet, edgar, extract_news_catalyst_queries, kalshi,
    polymarket, social,
};
use crate::stats::{LinkedMarketStats, is_primary_signal_eligible, round2};

use super::sync::SourceClass;
use super::{CvcService, clean_company_name, normalize_symbol};

pub(super) struct MarketDiscoveryOpts<'a> {
    pub venue: &'a str,
    pub limit: usize,
    pub min_volume_usd: f64,
    pub max_news_queries: usize,
    pub fetch_news_if_empty: bool,
}

#[derive(Debug, Clone)]
pub struct MarketSearchOptions {
    pub sort: String,
    pub max_per_event: usize,
    pub extreme: Option<f64>,
    pub min_move_24h: Option<f64>,
    pub max_days: Option<u32>,
    pub min_volume: Option<f64>,
    pub min_volume_24h: Option<f64>,
    pub max_spread: Option<f64>,
    pub no_cache: bool,
}

impl Default for MarketSearchOptions {
    fn default() -> Self {
        Self {
            sort: "volume".to_string(),
            max_per_event: 1,
            extreme: None,
            min_move_24h: None,
            max_days: None,
            min_volume: None,
            min_volume_24h: None,
            max_spread: None,
            no_cache: false,
        }
    }
}

impl MarketSearchOptions {
    fn cache_ttl_secs(&self) -> i64 {
        if matches!(self.sort.as_str(), "volume-24h" | "price-change-24h") {
            60
        } else {
            10 * 60
        }
    }
}

fn is_contract_resolution_miss(error: &CvcError) -> bool {
    let CvcError::Source {
        source_name: _,
        message,
    } = error
    else {
        return false;
    };
    let trimmed = message.trim_start();
    let lower = trimmed.to_ascii_lowercase();
    crate::error::source_http_status(trimmed) == Some(404)
        || crate::error::is_unresolved_contract_message(&lower)
}

fn contract_resolution_error(
    contract_id: &str,
    venues: &str,
    first: CvcError,
    second: CvcError,
) -> CvcError {
    if !is_contract_resolution_miss(&first) {
        return first;
    }
    if !is_contract_resolution_miss(&second) {
        return second;
    }
    CvcError::source(
        "prediction_markets",
        format!("unable to resolve contract '{contract_id}' on {venues} ({first}; {second})"),
    )
}

impl CvcService {
    pub async fn search_prediction_markets(
        &self,
        query: &str,
        venue: &str,
        limit: usize,
    ) -> Result<(Vec<PredictionMarketCandidate>, Vec<SourceErrorRecord>)> {
        self.search_prediction_markets_with_options(
            query,
            venue,
            limit,
            MarketSearchOptions::default(),
        )
        .await
    }

    pub async fn search_prediction_markets_with_options(
        &self,
        query: &str,
        venue: &str,
        limit: usize,
        options: MarketSearchOptions,
    ) -> Result<(Vec<PredictionMarketCandidate>, Vec<SourceErrorRecord>)> {
        let venue_low = venue.trim().to_lowercase();
        if !matches!(venue_low.as_str(), "" | "all" | "polymarket" | "kalshi") {
            return Err(CvcError::InvalidArg(format!(
                "unsupported venue '{venue}'; expected all, polymarket, or kalshi"
            )));
        }
        let limit = limit.clamp(1, 30);
        let fetch_limit = limit.saturating_mul(8).max(100);
        let ttl_secs = options.cache_ttl_secs();

        if let Some((symbol, company_name)) = self.resolve_query_as_ticker(query).await {
            let (out, errors) = self
                .discover_ticker_prediction_markets_with_options(
                    &symbol,
                    &company_name,
                    MarketDiscoveryOpts {
                        venue,
                        limit,
                        min_volume_usd: 0.0,
                        max_news_queries: 3,
                        fetch_news_if_empty: true,
                    },
                    &options,
                )
                .await;
            return Ok((out, errors));
        }

        let mut out = Vec::new();
        let mut errors = Vec::new();

        let want_poly = venue_low.is_empty() || venue_low == "all" || venue_low == "polymarket";
        let want_kalshi = venue_low.is_empty() || venue_low == "all" || venue_low == "kalshi";

        let (poly_res, kalshi_res) = tokio::join!(
            async {
                if want_poly {
                    Some(
                        polymarket::search_markets_with_cache(
                            &self.clients,
                            &self.db,
                            query,
                            fetch_limit,
                            ttl_secs,
                            options.no_cache,
                        )
                        .await,
                    )
                } else {
                    None
                }
            },
            async {
                if want_kalshi {
                    Some(
                        kalshi::search_markets_with_cache(
                            &self.clients,
                            &self.db,
                            query,
                            fetch_limit,
                            ttl_secs,
                            options.no_cache,
                        )
                        .await,
                    )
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

        out.retain(|candidate| market_matches_filters(candidate, &options));
        let markets = rank_and_dedupe_candidates_by(
            out.into_iter().map(|candidate| (0, candidate)).collect(),
            limit,
            &options.sort,
            options.max_per_event,
        );
        Ok((markets, errors))
    }

    async fn resolve_query_as_ticker(&self, query: &str) -> Option<(String, String)> {
        let trimmed = query.trim();
        if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
            return None;
        }
        let cleaned = trimmed.trim_start_matches('$').to_uppercase();
        if cleaned.is_empty()
            || cleaned.len() > 6
            || cleaned.starts_with("KX")
            || !cleaned
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        {
            return None;
        }

        // Never treat common macro / topic words as stock tickers unless explicitly prefixed with `$`
        const MACRO_WORDS: &[&str] = &[
            "FED", "CPI", "GDP", "PCE", "OIL", "GOLD", "SILVER", "BTC", "ETH", "AI", "RATE",
            "RATES", "TRUMP", "CHINA", "TARIFF", "WAR", "IRAN", "RUSSIA", "UKRAINE", "TAIWAN",
            "OPEC", "NATO", "SEC", "DOJ", "FTC", "FDA",
        ];
        if !trimmed.starts_with('$') && MACRO_WORDS.contains(&cleaned.as_str()) {
            return None;
        }

        if let Ok(Some(rec)) = self.db.get_ticker(&cleaned).await {
            return Some((rec.symbol, rec.name));
        }
        if let Ok(Some((_cik, raw_name))) =
            edgar::resolve_cik_and_name(&self.clients, &self.db, &cleaned).await
        {
            return Some((cleaned, clean_company_name(&raw_name)));
        }
        None
    }

    async fn discover_ticker_prediction_markets_with_options(
        &self,
        symbol: &str,
        company_name: &str,
        opts: MarketDiscoveryOpts<'_>,
        search: &MarketSearchOptions,
    ) -> (Vec<PredictionMarketCandidate>, Vec<SourceErrorRecord>) {
        let MarketDiscoveryOpts {
            venue,
            limit,
            min_volume_usd,
            max_news_queries,
            fetch_news_if_empty,
        } = opts;
        struct SearchTask {
            query: String,
            label: String,
            tier: u8,
            is_ticker: bool,
        }

        let venue_low = venue.trim().to_lowercase();
        let want_poly = venue_low.is_empty() || venue_low == "all" || venue_low == "polymarket";
        let want_kalshi = venue_low.is_empty() || venue_low == "all" || venue_low == "kalshi";

        let mut tasks: Vec<SearchTask> = Vec::new();
        let mut seen_queries: BTreeSet<String> = BTreeSet::new();

        let push_task = |tasks: &mut Vec<SearchTask>,
                         seen: &mut BTreeSet<String>,
                         query: String,
                         label: String,
                         tier: u8,
                         is_ticker: bool| {
            let key = query.trim().to_lowercase();
            if !key.is_empty() && seen.insert(key) {
                tasks.push(SearchTask {
                    query,
                    label,
                    tier,
                    is_ticker,
                });
            }
        };

        // Tier 0: direct company name (from SEC EDGAR) and bare ticker
        if !company_name.eq_ignore_ascii_case(symbol) {
            push_task(
                &mut tasks,
                &mut seen_queries,
                company_name.to_string(),
                company_name.to_string(),
                0,
                false,
            );
        }
        push_task(
            &mut tasks,
            &mut seen_queries,
            symbol.to_string(),
            symbol.to_string(),
            0,
            true,
        );

        // Tier 1: recurring catalyst keywords extracted from recent headlines (cached or quick Google News RSS)
        if max_news_queries > 0 {
            let news_sources = self.config.all_news_sources();
            let mut raw_headlines = self
                .db
                .get_recent_text_evidence(symbol, news_sources, 24)
                .await
                .unwrap_or_default();

            if raw_headlines.is_empty() && fetch_news_if_empty {
                let gnews_q = if company_name.eq_ignore_ascii_case(symbol) {
                    format!("{symbol} stock")
                } else {
                    format!("{company_name} {symbol}")
                };
                if let Ok(items) = social::fetch_google_news_rss(
                    &self.clients,
                    &self.db,
                    symbol,
                    &gnews_q,
                    Some(company_name),
                    false,
                )
                .await
                {
                    if self.db.get_ticker(symbol).await.ok().flatten().is_some()
                        && let Err(e) = self.db.upsert_text_evidence(&items).await
                    {
                        tracing::warn!(symbol, error = %e, "failed persisting Google News RSS items");
                    }
                    raw_headlines = items;
                }
            }

            let headline_refs: Vec<&str> = raw_headlines
                .iter()
                .map(|r| r.title_or_text.as_str())
                .collect();
            let catalysts = extract_news_catalyst_queries(
                &headline_refs,
                symbol,
                company_name,
                max_news_queries,
            );
            for kw in catalysts {
                push_task(
                    &mut tasks,
                    &mut seen_queries,
                    kw.clone(),
                    format!("news: {kw}"),
                    1,
                    false,
                );
            }
        }

        let per_query_limit = limit.saturating_mul(8).max(100);
        let ttl_secs = search.cache_ttl_secs();
        let force_refresh = search.no_cache;
        let task_results = join_all(tasks.into_iter().map(|task| async move {
            let mut found: Vec<(u8, PredictionMarketCandidate)> = Vec::new();
            let mut errs: Vec<SourceErrorRecord> = Vec::new();

            let (poly_res, kalshi_res) = tokio::join!(
                async {
                    if want_poly {
                        Some(
                            polymarket::search_markets_with_cache(
                                &self.clients,
                                &self.db,
                                &task.query,
                                per_query_limit,
                                ttl_secs,
                                force_refresh,
                            )
                            .await,
                        )
                    } else {
                        None
                    }
                },
                async {
                    if want_kalshi {
                        Some(
                            kalshi::search_markets_with_cache(
                                &self.clients,
                                &self.db,
                                &task.query,
                                per_query_limit,
                                ttl_secs,
                                force_refresh,
                            )
                            .await,
                        )
                    } else {
                        None
                    }
                }
            );

            for (venue, venue_res) in [("polymarket", poly_res), ("kalshi", kalshi_res)] {
                if let Some(res) = venue_res {
                    match res {
                        Ok(list) => {
                            for mut c in list {
                                if candidate_matches_query(&c.title, &task.query, task.is_ticker) {
                                    c.matched_query = Some(task.label.clone());
                                    found.push((task.tier, c));
                                }
                            }
                        }
                        Err(e) => errs.push(SourceErrorRecord::new(venue, e.to_string())),
                    }
                }
            }

            (found, errs)
        }))
        .await;

        let mut deduped: BTreeMap<(String, String), (u8, PredictionMarketCandidate)> =
            BTreeMap::new();
        let mut errors: Vec<SourceErrorRecord> = Vec::new();
        let mut seen_errs: BTreeSet<(String, String)> = BTreeSet::new();

        for (found, errs) in task_results {
            for e in errs {
                if seen_errs.insert((e.source.clone(), e.message.clone())) {
                    errors.push(e);
                }
            }
            for (tier, c) in found {
                let key = (c.venue.clone(), c.external_id.clone());
                match deduped.get(&key) {
                    Some((prev_tier, _)) if *prev_tier <= tier => {}
                    _ => {
                        deduped.insert(key, (tier, c));
                    }
                }
            }
        }

        let ranked: Vec<(u8, PredictionMarketCandidate)> = deduped
            .into_values()
            .filter(|(_, c)| {
                if !market_matches_filters(c, search) {
                    return false;
                }
                if min_volume_usd <= 0.0 {
                    return true;
                }
                c.volume_usd.is_some_and(|v| v >= min_volume_usd)
            })
            .collect();

        let out = rank_and_dedupe_candidates_by(ranked, limit, &search.sort, search.max_per_event);
        (out, errors)
    }

    pub async fn link_prediction_market(
        &self,
        raw_symbol: &str,
        contract_id: &str,
        relation: &str,
    ) -> Result<(
        EventLinkRecord,
        Option<LinkedMarketStats>,
        Vec<SourceErrorRecord>,
    )> {
        self.link_prediction_market_with_basis(
            raw_symbol,
            contract_id,
            relation,
            LinkBasis::MacroProxy,
        )
        .await
    }

    pub async fn link_prediction_market_with_basis(
        &self,
        raw_symbol: &str,
        contract_id: &str,
        relation: &str,
        link_basis: LinkBasis,
    ) -> Result<(
        EventLinkRecord,
        Option<LinkedMarketStats>,
        Vec<SourceErrorRecord>,
    )> {
        let symbol = normalize_symbol(raw_symbol)?;
        let rel_clean = relation.trim().to_lowercase();
        if !matches!(rel_clean.as_str(), "bullish" | "bearish" | "macro") {
            return Err(CvcError::InvalidArg(format!(
                "unsupported relation '{relation}'; expected bullish, bearish, or macro"
            )));
        }

        let contract_id = validate_contract_id(contract_id)?;
        let (venue, initial_quote) = self.resolve_contract_quote(contract_id).await?;

        if self.db.get_ticker(&symbol).await?.is_none() {
            self.add_or_update_ticker(&symbol, None).await?;
        }

        let raw_title = initial_quote.title.as_deref().unwrap_or(contract_id).trim();
        let clean_title = clean_snippet(
            if raw_title.is_empty() {
                contract_id
            } else {
                raw_title
            },
            220,
        );
        let link = self
            .db
            .upsert_event_link_with_basis(
                &symbol,
                venue,
                contract_id,
                &clean_title,
                &rel_clean,
                link_basis,
                initial_quote.url.as_deref(),
            )
            .await?;

        let mut errors = Vec::new();
        let stats = Some(
            self.persist_quote_snapshot(&link, initial_quote, &mut errors)
                .await,
        );

        Ok((link, stats, errors))
    }

    pub async fn unlink_prediction_market(
        &self,
        raw_symbol: &str,
        contract_id: &str,
    ) -> Result<Option<EventLinkRecord>> {
        let symbol = normalize_symbol(raw_symbol)?;
        let contract_id = validate_contract_id(contract_id)?;
        self.db.deactivate_event_link(&symbol, contract_id).await
    }

    async fn resolve_contract_quote(
        &self,
        contract_id: &str,
    ) -> Result<(&'static str, MarketQuote)> {
        if contract_id.chars().all(|c| c.is_ascii_digit()) {
            let quote =
                polymarket::fetch_market_quote(&self.clients, &self.db, contract_id, true).await?;
            return Ok(("polymarket", quote));
        }

        let (first_venue, second_venue, label) =
            if contract_id.chars().any(|c| c.is_ascii_lowercase()) {
                ("polymarket", "kalshi", "Polymarket or Kalshi")
            } else {
                ("kalshi", "polymarket", "Kalshi or Polymarket")
            };
        match self.fetch_venue_quote(first_venue, contract_id, true).await {
            Ok(quote) => Ok((first_venue, quote)),
            Err(first_err) => match self
                .fetch_venue_quote(second_venue, contract_id, true)
                .await
            {
                Ok(quote) => Ok((second_venue, quote)),
                Err(second_err) => Err(contract_resolution_error(
                    contract_id,
                    label,
                    first_err,
                    second_err,
                )),
            },
        }
    }

    async fn fetch_venue_quote(
        &self,
        venue: &str,
        external_id: &str,
        force_refresh: bool,
    ) -> Result<MarketQuote> {
        match venue {
            "polymarket" => {
                polymarket::fetch_market_quote(&self.clients, &self.db, external_id, force_refresh)
                    .await
            }
            "kalshi" => {
                kalshi::fetch_market_quote(&self.clients, &self.db, external_id, force_refresh)
                    .await
            }
            other => Err(CvcError::source(
                other,
                "live quote fetcher not implemented for venue",
            )),
        }
    }

    async fn persist_quote_snapshot(
        &self,
        link: &EventLinkRecord,
        q: MarketQuote,
        errors: &mut Vec<SourceErrorRecord>,
    ) -> LinkedMarketStats {
        let now = Utc::now().timestamp();
        let as_of_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let update_url = q.url.as_ref().filter(|_| q.url != link.url).cloned();
        let link_clone = link.clone();
        let yes_prob = q.yes_prob;
        let volume_usd = q.volume_usd;
        let spread = q.spread;
        let liquidity_usd = q.liquidity_usd;
        let open_interest_usd = q.open_interest_usd;
        if let Err(e) = self
            .db
            .with_conn(move |conn| {
                let tx = conn.transaction()?;
                if let Some(url) = update_url.as_deref() {
                    upsert_event_link_with_basis_conn(
                        &tx,
                        &link_clone.symbol,
                        &link_clone.venue,
                        &link_clone.external_id,
                        &link_clone.title,
                        &link_clone.relation,
                        link_clone.link_basis,
                        Some(url),
                    )?;
                }
                insert_prediction_snapshot_with_depth_tx(
                    &tx,
                    link_clone.id,
                    now,
                    yes_prob,
                    volume_usd,
                    spread,
                    liquidity_usd,
                    open_interest_usd,
                )?;
                tx.commit()?;
                Ok(())
            })
            .await
        {
            tracing::warn!(
                venue = %link.venue,
                external_id = %link.external_id,
                error = %e,
                "failed persisting prediction market snapshot"
            );
            errors.push(SourceErrorRecord::new(
                format!("{}:{}", link.venue, link.external_id),
                format!("failed persisting snapshot: {e}"),
            ));
        }
        build_linked_market_stats(
            link,
            q.yes_prob,
            q.delta_24h.map(|d| d * 100.0),
            q.delta_7d.map(|d| d * 100.0),
            q.delta_14d.map(|d| d * 100.0),
            q.volume_usd,
            q.spread,
            q.liquidity_usd,
            q.open_interest_usd,
            Some(as_of_utc),
            q.url.or_else(|| link.url.clone()),
        )
    }

    pub(super) async fn refresh_links_parallel(
        &self,
        links: &[EventLinkRecord],
        force_refresh: bool,
        cached_snaps: &HashMap<i64, Vec<PredictionSnapshotRecord>>,
        now_ts: i64,
        errors: &mut Vec<SourceErrorRecord>,
    ) -> Vec<LinkedMarketStats> {
        if links.is_empty() {
            return Vec::new();
        }
        let fetched = join_all(links.iter().map(|link| async move {
            let venue_source = link.venue.to_ascii_lowercase();
            self.run_source_task(
                &venue_source,
                &link.symbol,
                SourceClass::NonCoreCrowd,
                self.fetch_venue_quote(&link.venue, &link.external_id, force_refresh),
            )
            .await
        }))
        .await;

        let now = Utc::now().timestamp();
        let as_of_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let mut to_persist: Vec<(EventLinkRecord, Option<String>, MarketQuote)> = Vec::new();
        let mut out = Vec::with_capacity(links.len());

        for (link, res) in links.iter().zip(fetched) {
            match res {
                Ok(q) => {
                    let update_url = q.url.as_ref().filter(|_| q.url != link.url).cloned();
                    out.push(build_linked_market_stats(
                        link,
                        q.yes_prob,
                        q.delta_24h.map(|d| d * 100.0),
                        q.delta_7d.map(|d| d * 100.0),
                        q.delta_14d.map(|d| d * 100.0),
                        q.volume_usd,
                        q.spread,
                        q.liquidity_usd,
                        q.open_interest_usd,
                        Some(as_of_utc.clone()),
                        q.url.clone().or_else(|| link.url.clone()),
                    ));
                    to_persist.push((link.clone(), update_url, q));
                }
                Err(e) => {
                    errors.push(SourceErrorRecord::new(
                        format!("{}:{}", link.venue, link.external_id),
                        e.to_string(),
                    ));
                    if let Some(snaps) = cached_snaps.get(&link.id)
                        && let Some(st) = build_cached_link_stats_from_snaps(link, snaps, now_ts)
                    {
                        out.push(st);
                    }
                }
            }
        }

        if !to_persist.is_empty() {
            let err_tags: Vec<String> = to_persist
                .iter()
                .map(|(l, _, _)| format!("{}:{}", l.venue, l.external_id))
                .collect();
            if let Err(e) = self
                .db
                .with_conn(move |conn| {
                    let tx = conn.transaction()?;
                    for (link, update_url, q) in to_persist {
                        if let Some(url) = update_url.as_deref() {
                            upsert_event_link_with_basis_conn(
                                &tx,
                                &link.symbol,
                                &link.venue,
                                &link.external_id,
                                &link.title,
                                &link.relation,
                                link.link_basis,
                                Some(url),
                            )?;
                        }
                        insert_prediction_snapshot_with_depth_tx(
                            &tx,
                            link.id,
                            now,
                            q.yes_prob,
                            q.volume_usd,
                            q.spread,
                            q.liquidity_usd,
                            q.open_interest_usd,
                        )?;
                    }
                    tx.commit()?;
                    Ok(())
                })
                .await
            {
                let msg = format!("failed persisting snapshot: {e}");
                for tag in err_tags {
                    errors.push(SourceErrorRecord::new(tag, msg.clone()));
                }
            }
        }

        out
    }
}

pub(super) fn build_cached_link_stats_from_snaps(
    link: &EventLinkRecord,
    snaps: &[PredictionSnapshotRecord],
    now_ts: i64,
) -> Option<LinkedMarketStats> {
    let latest = snaps.last()?;
    let is_stale = now_ts - latest.captured_at > 3 * 86_400;
    let find_delta_pp = |days: i64| {
        if is_stale {
            None
        } else {
            find_snapshot_delta_pp(snaps, latest, days)
        }
    };
    let as_of_utc = DateTime::from_timestamp(latest.captured_at, 0)
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string());
    Some(build_linked_market_stats(
        link,
        latest.yes_prob,
        find_delta_pp(1),
        find_delta_pp(7),
        find_delta_pp(14),
        latest.volume_usd,
        latest.spread,
        latest.liquidity_usd,
        latest.open_interest_usd,
        as_of_utc,
        link.url.clone(),
    ))
}

#[allow(clippy::too_many_arguments)]
fn build_linked_market_stats(
    link: &EventLinkRecord,
    yes_prob: f64,
    delta_24h_pp: Option<f64>,
    delta_7d_pp: Option<f64>,
    delta_14d_pp: Option<f64>,
    volume_usd: Option<f64>,
    spread: Option<f64>,
    liquidity_usd: Option<f64>,
    open_interest_usd: Option<f64>,
    as_of_utc: Option<String>,
    url: Option<String>,
) -> LinkedMarketStats {
    let mut stats = LinkedMarketStats {
        venue: link.venue.clone(),
        external_id: link.external_id.clone(),
        title: link.title.clone(),
        relation: link.relation.clone(),
        yes_prob_pct: yes_prob
            .is_finite()
            .then(|| round2(yes_prob.clamp(0.0, 1.0) * 100.0)),
        delta_24h_pp: delta_24h_pp.filter(|d| d.is_finite()).map(round2),
        delta_7d_pp: delta_7d_pp.filter(|d| d.is_finite()).map(round2),
        delta_14d_pp: delta_14d_pp.filter(|d| d.is_finite()).map(round2),
        volume_usd: volume_usd
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(round2),
        spread_pp: spread
            .filter(|s| s.is_finite() && *s >= 0.0)
            .map(|s| round2(s * 100.0)),
        link_basis: link.link_basis,
        liquidity_usd: liquidity_usd
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(round2),
        open_interest_usd: open_interest_usd
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(round2),
        thin_or_context_only: false,
        as_of_utc,
        url,
    };
    stats.thin_or_context_only = !is_primary_signal_eligible(&stats);
    stats
}

fn find_snapshot_delta_pp(
    snaps: &[PredictionSnapshotRecord],
    latest: &PredictionSnapshotRecord,
    days: i64,
) -> Option<f64> {
    let target = latest.captured_at - days * 86_400;
    let tolerance = if days == 1 { 12 * 3_600 } else { 3 * 86_400 };
    snaps
        .iter()
        .filter(|s| days != 1 || s.captured_at <= latest.captured_at - 12 * 3_600)
        .min_by_key(|s| (s.captured_at - target).abs())
        .filter(|s| (s.captured_at - target).abs() <= tolerance)
        .map(|s| round2((latest.yes_prob - s.yes_prob) * 100.0))
}

fn validate_contract_id(raw: &str) -> Result<&str> {
    let value = raw.trim();
    if value.is_empty()
        || value.len() > 128
        || !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(CvcError::InvalidArg(
            "contract_id must be 1-128 ASCII alphanumeric, '-', '_' or '.' characters".into(),
        ));
    }
    Ok(value)
}

/// Filters out low-volume or overly distant novelty contracts for the macro dashboard.
#[must_use]
pub fn filter_macro_market_candidates(
    items: Vec<PredictionMarketCandidate>,
    now_ts: i64,
) -> Vec<PredictionMarketCandidate> {
    items
        .into_iter()
        .filter(|item| polymarket::is_high_signal_macro_market(item, now_ts))
        .collect()
}

/// Ranks candidates by lifetime volume, keeping at most one contract per event.
#[must_use]
pub fn rank_and_dedupe_candidates(
    items: Vec<(u8, PredictionMarketCandidate)>,
    limit: usize,
) -> Vec<PredictionMarketCandidate> {
    rank_and_dedupe_candidates_by(items, limit, "volume", 1)
}

#[must_use]
pub fn rank_and_dedupe_candidates_by(
    mut items: Vec<(u8, PredictionMarketCandidate)>,
    limit: usize,
    sort: &str,
    max_per_event: usize,
) -> Vec<PredictionMarketCandidate> {
    if limit == 0 || max_per_event == 0 {
        return Vec::new();
    }
    items.sort_by(|(tier_a, a), (tier_b, b)| {
        let ordering = match sort {
            "volume-24h" => compare_desc(a.signals.volume_24h, b.signals.volume_24h),
            "price-change-24h" => compare_desc(
                a.signals.price_change_24h.map(f64::abs),
                b.signals.price_change_24h.map(f64::abs),
            ),
            "close-time" => compare_asc(close_timestamp(a), close_timestamp(b)),
            _ => compare_desc(a.volume_usd, b.volume_usd),
        };
        ordering
            .then_with(|| tier_a.cmp(tier_b))
            .then_with(|| a.venue.cmp(&b.venue))
            .then_with(|| a.external_id.cmp(&b.external_id))
    });

    let mut totals: BTreeMap<String, usize> = BTreeMap::new();
    for (_, candidate) in &items {
        *totals.entry(candidate_event_key(candidate)).or_default() += 1;
    }
    let mut selected: BTreeMap<String, usize> = BTreeMap::new();
    let mut out = Vec::new();
    for (_, candidate) in items {
        let key = candidate_event_key(&candidate);
        let count = selected.entry(key).or_default();
        if *count >= max_per_event {
            continue;
        }
        *count += 1;
        out.push(candidate);
        if out.len() >= limit {
            break;
        }
    }
    for candidate in &mut out {
        let key = candidate_event_key(candidate);
        candidate.sibling_count = totals
            .get(&key)
            .copied()
            .unwrap_or(0)
            .saturating_sub(selected.get(&key).copied().unwrap_or(0));
    }
    out
}

fn candidate_event_key(candidate: &PredictionMarketCandidate) -> String {
    candidate
        .url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map_or_else(
            || format!("{}:{}", candidate.venue, candidate.external_id),
            |url| url.trim_end_matches('/').to_lowercase(),
        )
}

fn close_timestamp(candidate: &PredictionMarketCandidate) -> Option<i64> {
    DateTime::parse_from_rfc3339(candidate.end_date.as_deref()?)
        .ok()
        .map(|date| date.timestamp())
}

fn compare_desc(a: Option<f64>, b: Option<f64>) -> std::cmp::Ordering {
    match (a, b) {
        (Some(a), Some(b)) => b.total_cmp(&a),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

fn compare_asc(a: Option<i64>, b: Option<i64>) -> std::cmp::Ordering {
    match (a, b) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

fn market_matches_filters(
    candidate: &PredictionMarketCandidate,
    options: &MarketSearchOptions,
) -> bool {
    if let Some(threshold) = options.extreme
        && !candidate
            .signals
            .implied_probability
            .or(candidate.yes_prob)
            .is_some_and(|probability| probability <= threshold || probability >= 1.0 - threshold)
    {
        return false;
    }
    if let Some(minimum) = options.min_move_24h
        && !candidate
            .signals
            .price_change_24h
            .is_some_and(|change| change.abs() >= minimum)
    {
        return false;
    }
    if let Some(maximum) = options.max_days
        && candidate
            .signals
            .days_to_close
            .is_none_or(|days| days > maximum)
    {
        return false;
    }
    if let Some(minimum) = options.min_volume
        && !candidate.volume_usd.is_some_and(|volume| volume >= minimum)
    {
        return false;
    }
    if let Some(minimum) = options.min_volume_24h
        && !candidate
            .signals
            .volume_24h
            .is_some_and(|volume| volume >= minimum)
    {
        return false;
    }
    if let Some(maximum) = options.max_spread
        && !candidate
            .signals
            .bid_ask_spread
            .is_some_and(|spread| spread <= maximum)
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{
        MarketSearchOptions, contract_resolution_error, find_snapshot_delta_pp,
        rank_and_dedupe_candidates_by, validate_contract_id,
    };
    use crate::db::repo::PredictionSnapshotRecord;
    use crate::error::CvcError;
    use crate::sources::polymarket::{MarketSignals, PredictionMarketCandidate};

    fn candidate(id: &str, event: &str) -> PredictionMarketCandidate {
        PredictionMarketCandidate {
            venue: "polymarket".into(),
            external_id: id.into(),
            title: id.into(),
            yes_prob: None,
            volume_usd: None,
            end_date: None,
            url: Some(format!("https://polymarket.com/event/{event}")),
            matched_query: None,
            signals: MarketSignals::default(),
            sibling_count: 0,
        }
    }

    fn ids(markets: &[PredictionMarketCandidate]) -> Vec<&str> {
        markets
            .iter()
            .map(|market| market.external_id.as_str())
            .collect()
    }

    #[test]
    fn contract_ids_reject_url_injection_and_accept_valid_contract_ids() {
        for valid in [
            "KX-FED_26DEC",
            "KXFED-26DEC-T4.25",
            "fed-rate-cut-dec",
            "1234567890",
        ] {
            assert_eq!(validate_contract_id(valid).unwrap(), valid);
        }
        for invalid in [
            "",
            "token&side=sell",
            "token?side=sell",
            "token#fragment",
            "../admin",
            "token/suffix",
            "x\0",
        ] {
            assert!(
                validate_contract_id(invalid).is_err(),
                "accepted {invalid:?}"
            );
        }
        assert!(validate_contract_id(&"x".repeat(129)).is_err());
    }

    #[test]
    fn combined_contract_failures_preserve_provider_errors() {
        let missing = || CvcError::source("polymarket", "no market found for ABC");
        let error = contract_resolution_error(
            "ABC",
            "Polymarket or Kalshi",
            missing(),
            CvcError::source("kalshi", "HTTP 500: database error"),
        );
        assert!(matches!(
            &error,
            CvcError::Source { source_name, message }
                if source_name == "kalshi" && message == "HTTP 500: database error"
        ));

        let error = contract_resolution_error(
            "ABC",
            "Polymarket or Kalshi",
            CvcError::source("polymarket", "HTTP 429"),
            missing(),
        );
        assert!(matches!(
            &error,
            CvcError::Source { source_name, message }
                if source_name == "polymarket" && message == "HTTP 429"
        ));

        let error = contract_resolution_error(
            "ABC",
            "Polymarket or Kalshi",
            missing(),
            CvcError::source("kalshi", "no price fields on ABC"),
        );
        assert!(matches!(
            &error,
            CvcError::Source { source_name, message }
                if source_name == "prediction_markets"
                    && message.contains("unable to resolve contract")
        ));

        let error = contract_resolution_error(
            "ABC",
            "Polymarket or Kalshi",
            missing(),
            CvcError::source("kalshi", "market ABC missing in payload"),
        );
        assert!(matches!(
            &error,
            CvcError::Source { source_name, message }
                if source_name == "prediction_markets"
                    && message.contains("unable to resolve contract")
        ));
    }

    #[test]
    fn every_objective_filter_excludes_missing_values_and_applies_its_threshold() {
        let mut complete = candidate("complete", "complete");
        complete.yes_prob = Some(0.05);
        complete.volume_usd = Some(1_000.0);
        complete.signals = MarketSignals::from_raw(
            Some(0.05),
            Some(0.04),
            Some(-0.08),
            Some(500.0),
            Some(5),
            Some(1_000.0),
        );
        let missing = candidate("missing", "missing");
        let filters = [
            MarketSearchOptions {
                extreme: Some(0.10),
                ..Default::default()
            },
            MarketSearchOptions {
                min_move_24h: Some(0.05),
                ..Default::default()
            },
            MarketSearchOptions {
                max_days: Some(10),
                ..Default::default()
            },
            MarketSearchOptions {
                min_volume: Some(500.0),
                ..Default::default()
            },
            MarketSearchOptions {
                min_volume_24h: Some(100.0),
                ..Default::default()
            },
            MarketSearchOptions {
                max_spread: Some(0.05),
                ..Default::default()
            },
        ];
        for options in filters {
            assert!(super::market_matches_filters(&complete, &options));
            assert!(!super::market_matches_filters(&missing, &options));
        }

        let mut middle = complete.clone();
        middle.yes_prob = Some(0.50);
        middle.signals.implied_probability = Some(0.50);
        assert!(!super::market_matches_filters(
            &middle,
            &MarketSearchOptions {
                extreme: Some(0.10),
                ..Default::default()
            }
        ));
    }

    #[test]
    fn objective_sorts_rank_by_the_selected_signal_and_put_none_last() {
        let mut a = candidate("a", "a");
        a.signals.price_change_24h = Some(0.01);
        let mut b = candidate("b", "b");
        b.volume_usd = Some(300.0);
        b.end_date = Some("2027-03-01T00:00:00Z".into());
        b.signals.volume_24h = Some(50.0);
        b.signals.price_change_24h = Some(-0.08);
        let mut c = candidate("c", "c");
        c.volume_usd = Some(200.0);
        c.end_date = Some("2027-01-01T00:00:00Z".into());
        c.signals.volume_24h = Some(100.0);
        let items = || vec![(0, a.clone()), (0, b.clone()), (0, c.clone())];

        for (sort, expected) in [
            ("volume", vec!["b", "c", "a"]),
            ("volume-24h", vec!["c", "b", "a"]),
            ("price-change-24h", vec!["b", "a", "c"]),
            ("close-time", vec!["c", "b", "a"]),
        ] {
            assert_eq!(
                ids(&rank_and_dedupe_candidates_by(items(), 10, sort, 1)),
                expected,
                "sort: {sort}"
            );
        }
    }

    #[test]
    fn event_caps_use_active_sort_and_count_all_omitted_siblings() {
        let mut a = candidate("a", "shared");
        a.volume_usd = Some(300.0);
        a.signals.volume_24h = Some(5.0);
        let mut b = candidate("b", "shared");
        b.volume_usd = Some(200.0);
        b.signals.volume_24h = Some(50.0);
        let mut c = candidate("c", "shared");
        c.volume_usd = Some(100.0);
        c.signals.volume_24h = Some(20.0);
        let mut d = candidate("d", "other");
        d.volume_usd = Some(50.0);
        d.signals.volume_24h = Some(1.0);
        let items = || {
            vec![
                (0, a.clone()),
                (0, b.clone()),
                (0, c.clone()),
                (0, d.clone()),
            ]
        };

        let capped = rank_and_dedupe_candidates_by(items(), 10, "volume", 2);
        assert_eq!(ids(&capped), vec!["a", "b", "d"]);
        assert_eq!(capped[0].sibling_count, 1);
        assert_eq!(capped[1].sibling_count, 1);
        assert_eq!(capped[2].sibling_count, 0);

        let by_24h = rank_and_dedupe_candidates_by(items(), 10, "volume-24h", 1);
        assert_eq!(ids(&by_24h), vec!["b", "d"]);
        assert_eq!(by_24h[0].sibling_count, 2);

        let limited = rank_and_dedupe_candidates_by(items(), 1, "volume", 3);
        assert_eq!(ids(&limited), vec!["a"]);
        assert_eq!(limited[0].sibling_count, 2);
    }

    #[tokio::test]
    async fn small_limit_keeps_candidates_beyond_the_first_page_for_filters() {
        use super::CvcService;
        use crate::config::AppConfig;
        use crate::db::Db;
        use crate::sources::SourceClients;

        let db = Db::open_in_memory().await.unwrap();
        let config = AppConfig::default();
        let clients = SourceClients::new(&config).unwrap();
        let markets: Vec<_> = (1..=12)
            .map(|i| {
                serde_json::json!({
                    "id": i.to_string(),
                    "slug": format!("fed-rates-{i}"),
                    "question": format!("Fed rates contract {i}"),
                    "volumeNum": if i == 9 { 1_000.0 } else { 100.0 + f64::from(i) },
                    "volume24hr": if i <= 8 { 1.0 } else { 200.0 }
                })
            })
            .collect();
        db.cache_put(
            "poly:search:fed rates:600",
            &serde_json::json!({"markets": markets}).to_string(),
            3_600,
        )
        .await
        .unwrap();
        let service = CvcService::from_parts(config, db, clients);

        let (markets, errors) = service
            .search_prediction_markets_with_options(
                "fed rates",
                "polymarket",
                1,
                MarketSearchOptions {
                    min_volume_24h: Some(100.0),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(errors.is_empty());
        assert_eq!(ids(&markets), vec!["fed-rates-9"]);
    }

    #[test]
    fn fast_signal_sorts_use_a_one_minute_cache() {
        for (sort, ttl) in [
            ("volume", 600),
            ("close-time", 600),
            ("volume-24h", 60),
            ("price-change-24h", 60),
        ] {
            assert_eq!(
                MarketSearchOptions {
                    sort: sort.into(),
                    ..Default::default()
                }
                .cache_ttl_secs(),
                ttl
            );
        }
    }

    #[test]
    fn cached_24h_delta_requires_a_real_older_baseline() {
        let snap = |captured_at, yes_prob| PredictionSnapshotRecord {
            id: captured_at,
            link_id: 1,
            captured_at,
            yes_prob,
            volume_usd: Some(20_000.0),
            spread: Some(0.02),
            ..Default::default()
        };
        let latest = snap(1_800_000_000, 0.60);
        assert_eq!(
            find_snapshot_delta_pp(std::slice::from_ref(&latest), &latest, 1),
            None
        );
        let recent = snap(latest.captured_at - 300, 0.60);
        assert_eq!(
            find_snapshot_delta_pp(&[recent, latest.clone()], &latest, 1),
            None
        );
        let baseline = snap(latest.captured_at - 86_400, 0.50);
        assert_eq!(
            find_snapshot_delta_pp(&[baseline, latest.clone()], &latest, 1),
            Some(10.0)
        );
        let boundary = snap(latest.captured_at - 12 * 3_600, 0.55);
        assert_eq!(
            find_snapshot_delta_pp(&[boundary, latest.clone()], &latest, 1),
            Some(5.0)
        );
    }
}
