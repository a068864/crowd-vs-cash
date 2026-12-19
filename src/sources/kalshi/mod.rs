mod catalog;
mod markets;

use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::{HttpProfile, SourceClients};

pub use catalog::{KalshiSeriesEntry, match_series_entries, parse_kalshi_series_json};
pub use markets::{
    fetch_market_quote, parse_kalshi_candle_deltas, parse_kalshi_events_filtered,
    parse_kalshi_markets_json, search_macro_markets, search_markets_with_cache,
};

const KALSHI_PRIMARY: &str = "https://api.elections.kalshi.com/trade-api/v2";
const KALSHI_ALT: &str = "https://external-api.kalshi.com/trade-api/v2";

pub(super) async fn kalshi_get_raw(clients: &SourceClients, path: &str) -> Result<String> {
    let urls = [
        format!("{KALSHI_PRIMARY}{path}"),
        format!("{KALSHI_ALT}{path}"),
    ];
    let mut last_err: Option<CvcError> = None;

    for url in urls {
        match clients
            .fetch_text_once(
                HttpProfile::Default,
                Some(&clients.kalshi_limiter),
                "kalshi",
                &url,
            )
            .await
        {
            Ok(body) => return Ok(body),
            Err(e) => last_err = Some(e),
        }
    }

    Err(last_err.unwrap_or_else(|| CvcError::source("kalshi", "kalshi request failed")))
}

pub(super) async fn kalshi_get<T, F>(
    clients: &SourceClients,
    db: &Db,
    cache_key: &str,
    path: &str,
    ttl_secs: i64,
    force_refresh: bool,
    parser: F,
) -> Result<T>
where
    F: Fn(&str) -> Result<T> + Copy,
{
    kalshi_get_with_bases(
        clients,
        db,
        cache_key,
        path,
        ttl_secs,
        force_refresh,
        KALSHI_PRIMARY,
        KALSHI_ALT,
        parser,
    )
    .await
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal helper taking explicit base URLs for test injection alongside fetch params"
)]
pub(super) async fn kalshi_get_with_bases<T, F>(
    clients: &SourceClients,
    db: &Db,
    cache_key: &str,
    path: &str,
    ttl_secs: i64,
    force_refresh: bool,
    primary_base: &str,
    alt_base: &str,
    parser: F,
) -> Result<T>
where
    F: Fn(&str) -> Result<T> + Copy,
{
    let primary_url = format!("{primary_base}{path}");
    let alt_url = format!("{alt_base}{path}");
    clients
        .get_cached_with_fallback(
            db,
            HttpProfile::Default,
            Some(&clients.kalshi_limiter),
            crate::sources::FetchSpec::new(
                "kalshi",
                cache_key,
                &primary_url,
                ttl_secs,
                force_refresh,
            ),
            &alt_url,
            parser,
        )
        .await
}

#[cfg(test)]
mod fallback_tests {
    use super::kalshi_get_with_bases;
    use super::markets::parse_kalshi_single_market;
    use crate::config::AppConfig;
    use crate::db::Db;
    use crate::sources::{SourceClients, serve_http_responses};

    #[tokio::test]
    async fn invalid_primary_market_is_not_cached_and_uses_alternate_host() {
        let (primary, primary_server) =
            serve_http_responses(vec![("200 OK", "{\"market\":null}")]);
        let valid = "{\"market\":{\"ticker\":\"KXTEST\",\"yes_bid\":40.0,\"yes_ask\":44.0}}";
        let (alternate, alternate_server) = serve_http_responses(vec![("200 OK", valid)]);
        let db = Db::open_in_memory().await.unwrap();
        let clients = SourceClients::new(&AppConfig::default()).unwrap();

        let (market, _) = kalshi_get_with_bases(
            &clients,
            &db,
            "kalshi:test:fallback",
            "/markets/KXTEST",
            60,
            true,
            &primary,
            &alternate,
            |body| parse_kalshi_single_market(body, "KXTEST"),
        )
        .await
        .unwrap();

        assert_eq!(market.ticker, "KXTEST");
        assert_eq!(
            db.cache_get("kalshi:test:fallback", true)
                .await
                .unwrap()
                .unwrap()
                .body_text,
            valid
        );
        primary_server.join().unwrap();
        alternate_server.join().unwrap();
    }
}
