use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::{FetchSpec, HttpProfile, SourceClients};

pub(super) const FINNHUB_BASE: &str = "https://finnhub.io/api/v1";

/// Maps hyphenated US share-class symbols (`BRK-B`, `BF-B`) to Finnhub's dotted
/// NYSE/CTA convention (`BRK.B`, `BF.B`) for upstream query parameters while keeping
/// other tickers unchanged.
pub(super) fn finnhub_query_symbol(symbol: &str) -> String {
    let upper = symbol.trim().to_uppercase();
    if let Some((base, cls)) = crate::sources::split_share_class(&upper, false)
        && base.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return format!("{base}.{cls}");
    }
    upper
}

pub(super) async fn finnhub_get<T, F>(
    clients: &SourceClients,
    db: &Db,
    cache_key: &str,
    url: &str,
    ttl_secs: i64,
    force_refresh: bool,
    parser: F,
) -> Result<T>
where
    F: Fn(&str) -> Result<T> + Copy,
{
    if !clients.has_finnhub() {
        return Err(CvcError::source(
            "finnhub",
            "FINNHUB_API_KEY not configured",
        ));
    }

    clients
        .get_cached(
            db,
            HttpProfile::Finnhub,
            Some(&clients.finnhub_limiter),
            FetchSpec::new("finnhub", cache_key, url, ttl_secs, force_refresh),
            parser,
        )
        .await
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal helper factoring symbol endpoint construction across Finnhub endpoints"
)]
pub(super) async fn finnhub_get_symbol<T, F>(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    endpoint_path: &str,
    extra_query: &str,
    cache_prefix: &str,
    ttl_secs: i64,
    force_refresh: bool,
    parser: F,
) -> Result<T>
where
    F: Fn(&str, &str) -> Result<T> + Copy,
{
    let sym = symbol.trim().to_uppercase();
    let query_sym = finnhub_query_symbol(&sym);
    let encoded = urlencoding::encode(&query_sym);
    let url = format!("{FINNHUB_BASE}{endpoint_path}?symbol={encoded}{extra_query}");
    let cache_key = format!("finnhub:{cache_prefix}:{query_sym}");
    finnhub_get(
        clients,
        db,
        &cache_key,
        &url,
        ttl_secs,
        force_refresh,
        |body| parser(body, &sym),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::finnhub_query_symbol;

    #[test]
    fn finnhub_query_symbol_maps_hyphenated_share_classes_to_dots() {
        assert_eq!(finnhub_query_symbol("BRK-B"), "BRK.B");
        assert_eq!(finnhub_query_symbol(" bf-b "), "BF.B");
        assert_eq!(finnhub_query_symbol("BRK.B"), "BRK.B");
        assert_eq!(finnhub_query_symbol("AAPL"), "AAPL");
        assert_eq!(finnhub_query_symbol("A-BC"), "A-BC");
    }
}
