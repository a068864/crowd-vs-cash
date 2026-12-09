use chrono::Utc;
use serde::Deserialize;

use crate::db::Db;
use crate::db::repo::RetailChatterRecord;
use crate::error::Result;
use crate::sources::{FetchSpec, SourceClients, deserialize_opt_i64, parse_source_json};

const APEWISDOM_BASE: &str = "https://apewisdom.io/api/v1.0/filter/all-stocks/page";
const TTL_APEWISDOM_SECS: i64 = 4 * 3_600;
const APEWISDOM_PAGES: usize = 2; // Top 200 discussed tickers across Reddit + 4chan /biz

#[derive(Debug, Deserialize)]
struct ApeWisdomResp {
    results: Vec<ApeWisdomRow>,
}

#[derive(Debug, Deserialize)]
struct ApeWisdomRow {
    #[serde(default, deserialize_with = "deserialize_opt_i64")]
    rank: Option<i64>,
    ticker: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_i64")]
    mentions: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_i64")]
    upvotes: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_i64")]
    rank_24h_ago: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_i64")]
    mentions_24h_ago: Option<i64>,
}

/// Fetches zero-key global Reddit + 4chan `/biz` retail mention ranks (top 200 stocks) from `ApeWisdom`.
/// Cached globally for 4 hours so every watchlist ticker shares the same 2 HTTP requests.
pub async fn fetch_apewisdom_retail_chatter(
    clients: &SourceClients,
    db: &Db,
    force_refresh: bool,
) -> Result<Vec<RetailChatterRecord>> {
    let now_dt = Utc::now();
    let today = now_dt.format("%Y-%m-%d").to_string();
    let now = now_dt.timestamp();
    let mut by_symbol: std::collections::BTreeMap<String, RetailChatterRecord> =
        std::collections::BTreeMap::new();

    for page in 1..=APEWISDOM_PAGES {
        let url = format!("{APEWISDOM_BASE}/{page}");
        let cache_key = format!("apewisdom:all-stocks:{today}:p{page}");
        let (rows, _) = clients
            .cached_get(
                db,
                &clients.http,
                Some(&clients.social_limiter),
                FetchSpec::new(
                    "apewisdom",
                    &cache_key,
                    &url,
                    TTL_APEWISDOM_SECS,
                    force_refresh,
                ),
                |body| parse_apewisdom_json(body, &today, now),
            )
            .await?;
        for row in rows {
            by_symbol.entry(row.symbol.clone()).or_insert(row);
        }
    }

    Ok(by_symbol.into_values().collect())
}

/// Pure parser for `ApeWisdom` `all-stocks` JSON page.
pub fn parse_apewisdom_json(
    body: &str,
    trade_date: &str,
    now_ts: i64,
) -> Result<Vec<RetailChatterRecord>> {
    let parsed: ApeWisdomResp = parse_source_json("apewisdom", "ApeWisdom JSON", body)?;

    let mut out = Vec::with_capacity(parsed.results.len());
    for row in parsed.results {
        let Some(raw_sym) = row.ticker else {
            continue;
        };
        let sym = raw_sym.trim().trim_start_matches('$').to_uppercase();
        if sym.is_empty() || sym.len() > 12 {
            continue;
        }
        out.push(RetailChatterRecord {
            symbol: sym,
            trade_date: trade_date.to_string(),
            source: "apewisdom".to_string(),
            rank: row.rank.filter(|r| *r > 0),
            rank_24h_ago: row.rank_24h_ago.filter(|r| *r > 0),
            mentions_24h: row.mentions.filter(|m| *m >= 0),
            mentions_24h_ago: row.mentions_24h_ago.filter(|m| *m >= 0),
            upvotes_24h: row.upvotes.filter(|u| *u >= 0),
            updated_at: now_ts,
        });
    }
    Ok(out)
}
