use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::{FetchSpec, HttpProfile, SourceClients};

pub(super) const FINNHUB_BASE: &str = "https://finnhub.io/api/v1";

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
