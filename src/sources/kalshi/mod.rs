mod catalog;
mod markets;

use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::{FetchSpec, SourceClients};

pub use catalog::{KalshiSeriesEntry, match_series_entries, parse_kalshi_series_json};
pub use markets::{
    fetch_market_quote, parse_kalshi_candle_deltas, parse_kalshi_events_filtered,
    parse_kalshi_markets_json, search_macro_markets, search_markets, search_markets_with_cache,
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
                &clients.default_http,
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

#[allow(clippy::too_many_arguments)]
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
    match clients
        .cached_get(
            db,
            &clients.default_http,
            Some(&clients.kalshi_limiter),
            FetchSpec::new("kalshi", cache_key, &primary_url, ttl_secs, force_refresh),
            parser,
        )
        .await
    {
        Ok((parsed, _)) => Ok(parsed),
        Err(_) => {
            let alt_url = format!("{alt_base}{path}");
            let (parsed, _) = clients
                .cached_get(
                    db,
                    &clients.default_http,
                    Some(&clients.kalshi_limiter),
                    FetchSpec::new("kalshi", cache_key, &alt_url, ttl_secs, force_refresh),
                    parser,
                )
                .await?;
            Ok(parsed)
        }
    }
}

#[cfg(test)]
mod fallback_tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::kalshi_get_with_bases;
    use super::markets::parse_kalshi_single_market;
    use crate::config::AppConfig;
    use crate::db::Db;
    use crate::sources::SourceClients;

    fn serve_once(body: &'static str) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 2048];
            let _ = stream.read(&mut request).unwrap();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        (format!("http://{address}"), handle)
    }

    #[tokio::test]
    async fn invalid_primary_market_is_not_cached_and_uses_alternate_host() {
        let (primary, primary_server) = serve_once("{\"market\":null}");
        let valid = "{\"market\":{\"ticker\":\"KXTEST\",\"yes_bid\":40.0,\"yes_ask\":44.0}}";
        let (alternate, alternate_server) = serve_once(valid);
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
