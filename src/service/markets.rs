use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use futures::future::join_all;

use crate::db::repo::{EventLinkRecord, PredictionSnapshotRecord};
use crate::error::{CvcError, Result, SourceErrorRecord};
use crate::sources::polymarket::PredictionMarketCandidate;
use crate::sources::{
    candidate_matches_query, clean_snippet, edgar, extract_news_catalyst_queries, kalshi,
    polymarket, social,
};
use crate::stats::{LinkedMarketStats, round2};

use super::{CvcService, clean_company_name, normalize_symbol};

pub(super) struct MarketDiscoveryOpts<'a> {
    pub venue: &'a str,
    pub limit: usize,
    pub min_volume_usd: f64,
    pub max_news_queries: usize,
    pub fetch_news_if_empty: bool,
}

impl CvcService {
    pub async fn search_prediction_markets(
        &self,
        query: &str,
        venue: &str,
        limit: usize,
    ) -> Result<(Vec<PredictionMarketCandidate>, Vec<SourceErrorRecord>)> {
        let venue_low = venue.trim().to_lowercase();
        if !matches!(venue_low.as_str(), "" | "all" | "polymarket" | "kalshi") {
            return Err(CvcError::InvalidArg(format!(
                "unsupported venue '{venue}'; expected all, polymarket, or kalshi"
            )));
        }
        let limit = limit.clamp(1, 30);

        if let Some((symbol, company_name)) = self.resolve_query_as_ticker(query).await {
            let (out, errors) = self
                .discover_ticker_prediction_markets(
                    &symbol,
                    &company_name,
                    MarketDiscoveryOpts {
                        venue,
                        limit,
                        min_volume_usd: 0.0,
                        max_news_queries: 3,
                        fetch_news_if_empty: true,
                    },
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

    pub(super) async fn discover_ticker_prediction_markets(
        &self,
        symbol: &str,
        company_name: &str,
        opts: MarketDiscoveryOpts<'_>,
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
            let mut raw_headlines = self
                .db
                .get_recent_text_evidence(
                    symbol,
                    &["finnhub", "yahoo", "seeking_alpha", "google_news"],
                    24,
                )
                .await
                .unwrap_or_default();

            if raw_headlines.is_empty() && fetch_news_if_empty {
                let gnews_q = if !company_name.eq_ignore_ascii_case(symbol) {
                    format!("{company_name} {symbol}")
                } else {
                    format!("{symbol} stock")
                };
                if let Ok(items) =
                    social::fetch_google_news_rss(&self.clients, &self.db, symbol, &gnews_q, false)
                        .await
                {
                    if let Err(e) = self.db.upsert_text_evidence(&items).await {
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

        let per_query_limit = limit.max(6);
        let task_results = join_all(tasks.into_iter().map(|task| async move {
            let mut found: Vec<(u8, PredictionMarketCandidate)> = Vec::new();
            let mut errs: Vec<SourceErrorRecord> = Vec::new();

            let (poly_res, kalshi_res) = tokio::join!(
                async {
                    if want_poly {
                        Some(
                            polymarket::search_markets(
                                &self.clients,
                                &self.db,
                                &task.query,
                                per_query_limit,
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
                            kalshi::search_markets(
                                &self.clients,
                                &self.db,
                                &task.query,
                                per_query_limit,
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
                    Ok(list) => {
                        for mut c in list {
                            if candidate_matches_query(&c.title, &task.query, task.is_ticker) {
                                c.matched_query = Some(task.label.clone());
                                found.push((task.tier, c));
                            }
                        }
                    }
                    Err(e) => errs.push(SourceErrorRecord::new("polymarket", e.to_string())),
                }
            }
            if let Some(res) = kalshi_res {
                match res {
                    Ok(list) => {
                        for mut c in list {
                            if candidate_matches_query(&c.title, &task.query, task.is_ticker) {
                                c.matched_query = Some(task.label.clone());
                                found.push((task.tier, c));
                            }
                        }
                    }
                    Err(e) => errs.push(SourceErrorRecord::new("kalshi", e.to_string())),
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
                if min_volume_usd <= 0.0 {
                    return true;
                }
                c.volume_usd.map(|v| v >= min_volume_usd).unwrap_or(false)
            })
            .collect();

        let out = rank_and_dedupe_candidates(ranked, limit);
        (out, errors)
    }

    pub async fn link_prediction_market(
        &self,
        raw_symbol: &str,
        venue: &str,
        external_id: &str,
        title: &str,
        relation: &str,
    ) -> Result<(
        EventLinkRecord,
        Option<LinkedMarketStats>,
        Vec<SourceErrorRecord>,
    )> {
        let symbol = normalize_symbol(raw_symbol)?;
        let venue_clean = venue.trim().to_lowercase();
        if !matches!(venue_clean.as_str(), "polymarket" | "kalshi") {
            return Err(CvcError::InvalidArg(format!(
                "unsupported venue '{venue}'; expected polymarket or kalshi"
            )));
        }
        let rel_clean = relation.trim().to_lowercase();
        if !matches!(rel_clean.as_str(), "bullish" | "bearish" | "macro") {
            return Err(CvcError::InvalidArg(format!(
                "unsupported relation '{relation}'; expected bullish, bearish, or macro"
            )));
        }

        let external_id = validate_external_id(external_id)?;
        let initial_quote = match venue_clean.as_str() {
            "polymarket" => {
                polymarket::fetch_market_quote(&self.clients, &self.db, external_id, true).await?
            }
            "kalshi" => {
                kalshi::fetch_market_quote(&self.clients, &self.db, external_id, true).await?
            }
            _ => unreachable!("venue validated above"),
        };

        if self.db.get_ticker(&symbol).await?.is_none() {
            self.add_or_update_ticker(&symbol, None).await?;
        }

        let clean_title = clean_snippet(title.trim(), 220);
        let link = self
            .db
            .upsert_event_link(
                &symbol,
                &venue_clean,
                external_id,
                &clean_title,
                &rel_clean,
                initial_quote.url.as_deref(),
            )
            .await?;

        let mut errors = Vec::new();
        let stats = self.refresh_single_link(&link, false, &mut errors).await;

        Ok((link, stats, errors))
    }

    pub(super) async fn refresh_single_link(
        &self,
        link: &EventLinkRecord,
        force_refresh: bool,
        errors: &mut Vec<SourceErrorRecord>,
    ) -> Option<LinkedMarketStats> {
        let quote_res = match link.venue.as_str() {
            "polymarket" => {
                polymarket::fetch_market_quote(
                    &self.clients,
                    &self.db,
                    &link.external_id,
                    force_refresh,
                )
                .await
            }
            "kalshi" => {
                kalshi::fetch_market_quote(
                    &self.clients,
                    &self.db,
                    &link.external_id,
                    force_refresh,
                )
                .await
            }
            other => Err(CvcError::source(
                other,
                "live quote fetcher not implemented for venue",
            )),
        };

        match quote_res {
            Ok(q) => {
                let now = Utc::now().timestamp();
                let as_of_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
                if q.url.is_some()
                    && q.url != link.url
                    && let Err(e) = self
                        .db
                        .upsert_event_link(
                            &link.symbol,
                            &link.venue,
                            &link.external_id,
                            &link.title,
                            &link.relation,
                            q.url.as_deref(),
                        )
                        .await
                {
                    tracing::warn!(
                        venue = %link.venue,
                        external_id = %link.external_id,
                        error = %e,
                        "failed persisting prediction market source URL"
                    );
                }
                if let Err(e) = self
                    .db
                    .insert_prediction_snapshot(link.id, now, q.yes_prob, q.volume_usd, q.spread)
                    .await
                {
                    tracing::warn!(
                        venue = %link.venue,
                        external_id = %link.external_id,
                        error = %e,
                        "failed persisting prediction market snapshot"
                    );
                }
                Some(LinkedMarketStats {
                    venue: link.venue.clone(),
                    external_id: link.external_id.clone(),
                    title: link.title.clone(),
                    relation: link.relation.clone(),
                    yes_prob_pct: Some(round2(q.yes_prob * 100.0)),
                    delta_24h_pp: q.delta_24h.map(|d| round2(d * 100.0)),
                    delta_7d_pp: q.delta_7d.map(|d| round2(d * 100.0)),
                    delta_14d_pp: q.delta_14d.map(|d| round2(d * 100.0)),
                    volume_usd: q.volume_usd.map(round2),
                    spread_pp: q.spread.map(|s| round2(s * 100.0)),
                    as_of_utc: Some(as_of_utc),
                    url: q.url.or_else(|| link.url.clone()),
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

    pub(super) async fn build_cached_link_stats(
        &self,
        link: &EventLinkRecord,
    ) -> Option<LinkedMarketStats> {
        let since = Utc::now().timestamp() - 20 * 86_400;
        let snaps = self
            .db
            .get_prediction_snapshots(link.id, since)
            .await
            .ok()?;
        let latest = snaps.last()?;
        let find_delta_pp = |days: i64| find_snapshot_delta_pp(&snaps, latest, days);
        let as_of_utc = DateTime::from_timestamp(latest.captured_at, 0)
            .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string());

        Some(LinkedMarketStats {
            venue: link.venue.clone(),
            external_id: link.external_id.clone(),
            title: link.title.clone(),
            relation: link.relation.clone(),
            yes_prob_pct: Some(round2(latest.yes_prob * 100.0)),
            delta_24h_pp: find_delta_pp(1),
            delta_7d_pp: find_delta_pp(7),
            delta_14d_pp: find_delta_pp(14),
            volume_usd: latest.volume_usd.map(round2),
            spread_pp: latest.spread.map(|s| round2(s * 100.0)),
            as_of_utc,
            url: link.url.clone(),
        })
    }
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

fn validate_external_id(raw: &str) -> Result<&str> {
    let value = raw.trim();
    if value.is_empty()
        || value.len() > 128
        || !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(CvcError::InvalidArg(
            "external_id must be 1-128 ASCII alphanumeric, '-', '_' or '.' characters".into(),
        ));
    }
    Ok(value)
}

/// Ranks all merged prediction-market candidates purely by `volume_usd DESC`
/// (tie-broken by lower tier, then `external_id`), keeping at most 1 contract per distinct event URL.
pub fn rank_and_dedupe_candidates(
    mut items: Vec<(u8, PredictionMarketCandidate)>,
    limit: usize,
) -> Vec<PredictionMarketCandidate> {
    items.sort_by(|(t1, a), (t2, b)| {
        b.volume_usd
            .unwrap_or(0.0)
            .partial_cmp(&a.volume_usd.unwrap_or(0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| t1.cmp(t2))
            .then_with(|| a.external_id.cmp(&b.external_id))
    });

    let mut seen_events: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for (_, c) in items {
        let event_key = c
            .url
            .as_deref()
            .filter(|u| !u.trim().is_empty())
            .map(|u| u.to_lowercase())
            .unwrap_or_else(|| format!("{}:{}", c.venue, c.external_id));
        if !seen_events.insert(event_key) {
            continue;
        }
        out.push(c);
        if out.len() >= limit {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{find_snapshot_delta_pp, validate_external_id};
    use crate::db::repo::PredictionSnapshotRecord;

    #[test]
    fn external_ids_reject_url_injection_and_accept_valid_contract_ids() {
        for valid in [
            "KX-FED_26DEC",
            "KXFED-26DEC-T4.25",
            "fed-rate-cut-dec",
            "1234567890",
        ] {
            assert_eq!(validate_external_id(valid).unwrap(), valid);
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
                validate_external_id(invalid).is_err(),
                "accepted {invalid:?}"
            );
        }
        assert!(validate_external_id(&"x".repeat(129)).is_err());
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
