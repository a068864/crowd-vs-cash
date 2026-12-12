use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::{FetchSpec, HttpProfile, SourceClients};

pub(super) const FINNHUB_BASE: &str = "https://finnhub.io/api/v1";

/// Maps hyphenated US share-class symbols (`BRK-B`, `BF-B`) to Finnhub's dotted
/// NYSE/CTA convention (`BRK.B`, `BF.B`) for upstream query parameters while keeping
/// other tickers unchanged.
pub(super) fn finnhub_query_symbol(symbol: &str) -> String {
    let upper = symbol.trim().to_uppercase();
    if let Some((base, cls)) = upper.split_once('-')
        && !base.is_empty()
        && base.chars().all(|c| c.is_ascii_alphanumeric())
        && cls.len() == 1
        && cls.chars().all(|c| c.is_ascii_alphabetic())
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

    let (parsed, _) = clients
        .cached_get_profile(
            db,
            HttpProfile::Finnhub,
            Some(&clients.finnhub_limiter),
            FetchSpec::new("finnhub", cache_key, url, ttl_secs, force_refresh),
            parser,
        )
        .await?;

    Ok(parsed)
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
