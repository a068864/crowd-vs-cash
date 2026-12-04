use chrono::Utc;
use serde::Deserialize;

use crate::db::repo::RetailChatterRecord;
use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::SourceClients;

const APEWISDOM_BASE: &str = "https://apewisdom.io/api/v1.0/filter/all-stocks/page";
const TTL_APEWISDOM_SECS: i64 = 4 * 3_600;
const APEWISDOM_PAGES: usize = 2; // Top 200 discussed tickers across Reddit + 4chan /biz

#[derive(Debug, Deserialize)]
struct ApeWisdomResp {
    #[serde(default)]
    results: Vec<ApeWisdomRow>,
}

#[derive(Debug, Deserialize)]
struct ApeWisdomRow {
    rank: Option<i64>,
    ticker: Option<String>,
    mentions: Option<serde_json::Value>,
    upvotes: Option<serde_json::Value>,
    rank_24h_ago: Option<serde_json::Value>,
    mentions_24h_ago: Option<serde_json::Value>,
}

/// Syncs zero-key global Reddit + 4chan `/biz` retail mention ranks (top 200 stocks) from ApeWisdom.
/// Cached globally for 4 hours so every watchlist ticker shares the same 2 HTTP requests.
pub async fn sync_apewisdom_retail_chatter(
    clients: &SourceClients,
    db: &Db,
    force_refresh: bool,
) -> Result<usize> {
    let today = Utc::now().format("%Y-%m-%d").to_string();
    let now = Utc::now().timestamp();
    let mut all_rows: Vec<RetailChatterRecord> = Vec::new();
    let mut last_err: Option<CvcError> = None;

    for page in 1..=APEWISDOM_PAGES {
        let url = format!("{APEWISDOM_BASE}/{page}");
        let cache_key = format!("apewisdom:all-stocks:p{page}");
        match clients
            .cached_get(
                db,
                &clients.default_http,
                Some(&clients.social_limiter),
                "apewisdom",
                &cache_key,
                &url,
                TTL_APEWISDOM_SECS,
                force_refresh,
            )
            .await
        {
            Ok((body, _)) => match parse_apewisdom_json(&body, &today, now) {
                Ok(rows) => all_rows.extend(rows),
                Err(e) => last_err = Some(e),
            },
            Err(e) => last_err = Some(e),
        }
    }

    if all_rows.is_empty() {
        if let Some(err) = last_err {
            return Err(err);
        }
        return Ok(0);
    }

    let n = all_rows.len();
    db.upsert_retail_chatter_daily(&all_rows).await?;
    Ok(n)
}

/// Pure parser for ApeWisdom `all-stocks` JSON page.
pub fn parse_apewisdom_json(
    body: &str,
    trade_date: &str,
    now_ts: i64,
) -> Result<Vec<RetailChatterRecord>> {
    let parsed: ApeWisdomResp = serde_json::from_str(body).map_err(|e| CvcError::Source {
        source_name: "apewisdom".into(),
        message: format!("failed parsing ApeWisdom JSON: {e}"),
    })?;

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
            rank_24h_ago: parse_opt_i64(row.rank_24h_ago.as_ref()).filter(|r| *r > 0),
            mentions_24h: parse_opt_i64(row.mentions.as_ref()).filter(|m| *m >= 0),
            mentions_24h_ago: parse_opt_i64(row.mentions_24h_ago.as_ref()).filter(|m| *m >= 0),
            upvotes_24h: parse_opt_i64(row.upvotes.as_ref()).filter(|u| *u >= 0),
            updated_at: now_ts,
        });
    }
    Ok(out)
}

fn parse_opt_i64(v: Option<&serde_json::Value>) -> Option<i64> {
    match v? {
        serde_json::Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.round() as i64)),
        serde_json::Value::String(s) => s.trim().replace(',', "").parse::<i64>().ok(),
        _ => None,
    }
}
