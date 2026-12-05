use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::{FetchSpec, SourceClients};

pub(super) const FINNHUB_BASE: &str = "https://finnhub.io/api/v1";

pub(super) async fn finnhub_get<F>(
    clients: &SourceClients,
    db: &Db,
    cache_key: &str,
    url: &str,
    ttl_secs: i64,
    force_refresh: bool,
    validator: F,
) -> Result<String>
where
    F: Fn(&str) -> Result<()> + Copy,
{
    let client = clients
        .finnhub_http
        .as_ref()
        .ok_or_else(|| CvcError::source("finnhub", "FINNHUB_API_KEY not configured"))?;

    let (body, _) = clients
        .cached_get(
            db,
            client,
            Some(&clients.finnhub_limiter),
            FetchSpec::new("finnhub", cache_key, url, ttl_secs, force_refresh),
            validator,
        )
        .await?;

    Ok(body)
}
