use chrono::{DateTime, Utc};
use serde::de::{Deserializer, IgnoredAny, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};

use crate::db::Db;
use crate::error::{CvcError, Result};
use crate::sources::{
    FetchSpec, SourceClients, collect_macro_category_markets, deserialize_opt_f64,
    parse_source_json,
};

const GAMMA_BASE: &str = "https://gamma-api.polymarket.com";
const CLOB_BASE: &str = "https://clob.polymarket.com";
const DATA_API_BASE: &str = "https://data-api.polymarket.com";
const TTL_SEARCH_SECS: i64 = 10 * 60;
const TTL_QUOTE_SECS: i64 = 15 * 60;

pub const MACRO_MARKET_CATEGORIES: &[(&str, &str)] = &[
    ("Rates", "Fed interest rates"),
    ("Recession", "US recession"),
    ("Inflation", "US inflation CPI PCE"),
    ("Labor & Growth", "US unemployment payrolls GDP growth"),
];
pub const MACRO_MARKETS_PER_CATEGORY: usize = 3;
/// Minimum total volume (USD) required for a prediction market to appear on the default macro view.
pub const MACRO_MIN_VOLUME_USD: f64 = 10_000.0;
/// Maximum contract expiry horizon (~18 months) for default macro prediction-market signals.
pub const MACRO_MAX_EXPIRY_DAYS: u32 = 548;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "flat market-signals DTO preserving existing serialized schema"
)]
pub struct MarketSignals {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub implied_probability: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bid_ask_spread: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_change_24h: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_24h: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days_to_close: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_change_24h_pp: Option<f64>,
    #[serde(default)]
    pub is_sharp_move_24h: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bid_ask_spread_pp: Option<f64>,
    #[serde(default)]
    pub is_wide_spread: bool,
    #[serde(default)]
    pub is_extreme_prob: bool,
    #[serde(default)]
    pub is_high_volume: bool,
    #[serde(default)]
    pub closing_soon: bool,
}

impl MarketSignals {
    #[must_use]
    pub fn from_raw(
        implied_probability: Option<f64>,
        bid_ask_spread: Option<f64>,
        price_change_24h: Option<f64>,
        volume_24h: Option<f64>,
        days_to_close: Option<u32>,
        volume_usd: Option<f64>,
    ) -> Self {
        let price_change_24h_pp = price_change_24h
            .filter(|v| v.is_finite())
            .map(|c| c * 100.0);
        let is_sharp_move_24h = price_change_24h_pp.is_some_and(|pp| pp.abs() >= 5.0);
        let bid_ask_spread_pp = bid_ask_spread.filter(|v| v.is_finite()).map(|s| s * 100.0);
        let is_wide_spread = bid_ask_spread.is_some_and(|s| s.is_finite() && s > 0.10);
        let is_extreme_prob =
            implied_probability.is_some_and(|p| p.is_finite() && (p >= 0.90 || p <= 0.10));
        let is_high_volume = volume_usd.is_some_and(|v| v.is_finite() && v >= 1_000_000.0);
        let closing_soon = days_to_close.is_some_and(|d| d <= 3);
        Self {
            implied_probability,
            bid_ask_spread,
            price_change_24h,
            volume_24h,
            days_to_close,
            price_change_24h_pp,
            is_sharp_move_24h,
            bid_ask_spread_pp,
            is_wide_spread,
            is_extreme_prob,
            is_high_volume,
            closing_soon,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PredictionMarketCandidate {
    pub venue: String,
    pub external_id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub yes_prob: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_query: Option<String>,
    #[serde(default)]
    pub signals: MarketSignals,
    #[serde(default)]
    pub sibling_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct MarketQuote {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub yes_prob: f64,
    pub volume_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub liquidity_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_interest_usd: Option<f64>,
    pub spread: Option<f64>,
    pub delta_24h: Option<f64>,
    pub delta_7d: Option<f64>,
    pub delta_14d: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GammaEvent {
    slug: Option<String>,
    title: Option<String>,
    markets: Option<Vec<GammaMarket>>,
}

#[derive(Debug, Deserialize)]
struct GammaEventRef {
    slug: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GammaMarket {
    id: Option<String>,
    slug: Option<String>,
    question: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_vec")]
    outcomes: Option<Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_opt_f64_vec")]
    outcome_prices: Option<Vec<f64>>,
    #[serde(default, deserialize_with = "deserialize_opt_string_vec")]
    clob_token_ids: Option<Vec<String>>,
    volume_num: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    volume: Option<f64>,
    liquidity_num: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    liquidity: Option<f64>,
    end_date: Option<String>,
    active: Option<bool>,
    closed: Option<bool>,
    events: Option<Vec<GammaEventRef>>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    best_bid: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    best_ask: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    spread: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    one_day_price_change: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    volume24hr: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct GammaSearchResp {
    events: Option<Vec<GammaEvent>>,
    markets: Option<Vec<GammaMarket>>,
}

fn deserialize_opt_string_vec<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<Vec<String>>, D::Error> {
    struct StrOrVecVisitor;
    impl<'de> Visitor<'de> for StrOrVecVisitor {
        type Value = Option<Vec<String>>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("array of strings or JSON-encoded array string")
        }

        fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_none<E>(self) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_some<D2: Deserializer<'de>>(
            self,
            deserializer: D2,
        ) -> std::result::Result<Self::Value, D2::Error> {
            deserialize_opt_string_vec(deserializer)
        }
        fn visit_str<E>(self, s: &str) -> std::result::Result<Self::Value, E> {
            Ok(serde_json::from_str::<Vec<String>>(s).ok())
        }
        fn visit_seq<A: SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut out = Vec::new();
            while let Some(elem) = seq.next_element::<Option<String>>()? {
                if let Some(s) = elem {
                    out.push(s);
                }
            }
            Ok(Some(out))
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
            Ok(None)
        }
    }
    deserializer.deserialize_any(StrOrVecVisitor)
}

fn deserialize_opt_f64_vec<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<Vec<f64>>, D::Error> {
    struct F64OrStrVisitor;
    impl<'de> Visitor<'de> for F64OrStrVisitor {
        type Value = Option<Vec<f64>>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("array of numbers/strings or JSON-encoded array string")
        }

        fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_none<E>(self) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_some<D2: Deserializer<'de>>(
            self,
            deserializer: D2,
        ) -> std::result::Result<Self::Value, D2::Error> {
            deserialize_opt_f64_vec(deserializer)
        }
        fn visit_str<E>(self, s: &str) -> std::result::Result<Self::Value, E> {
            let Ok(strs) = serde_json::from_str::<Vec<String>>(s) else {
                return Ok(None);
            };
            Ok(strs.iter().map(|p| p.parse::<f64>().ok()).collect())
        }
        fn visit_seq<A: SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut out = Vec::new();
            let mut valid = true;
            while let Some(elem) = seq.next_element::<Option<F64OrStr>>()? {
                match elem.and_then(|v| v.0) {
                    Some(v) => out.push(v),
                    None => valid = false,
                }
            }
            Ok(valid.then_some(out))
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
            Ok(None)
        }
    }
    struct F64OrStr(Option<f64>);
    impl<'de> Deserialize<'de> for F64OrStr {
        fn deserialize<D: Deserializer<'de>>(
            deserializer: D,
        ) -> std::result::Result<Self, D::Error> {
            Ok(F64OrStr(deserialize_opt_f64(deserializer)?))
        }
    }
    deserializer.deserialize_any(F64OrStrVisitor)
}

#[derive(Debug, Deserialize)]
struct ClobPriceResp {
    price: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ClobMidpointResp {
    mid: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ClobSpreadResp {
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    spread: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct DataApiHistoryResp {
    data: Option<Vec<DataApiHistoryPoint>>,
}

#[derive(Debug, Deserialize)]
struct DataApiHistoryPoint {
    timestamp: i64,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    price: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct PriceHistoryPoint {
    timestamp: i64,
    price: f64,
}

pub async fn search_markets_with_cache(
    clients: &SourceClients,
    db: &Db,
    query: &str,
    limit: usize,
    ttl_secs: i64,
    force_refresh: bool,
) -> Result<Vec<PredictionMarketCandidate>> {
    let q_trim = query.trim();
    let encoded = urlencoding::encode(q_trim);
    let search_url = format!("{GAMMA_BASE}/public-search?q={encoded}&limit_per_type=15");
    let cache_key = format!("poly:search:{}:{ttl_secs}", q_trim.to_lowercase());

    let search_res = clients
        .cached_get(
            db,
            &clients.http,
            Some(&clients.poly_limiter),
            FetchSpec::new(
                "polymarket",
                &cache_key,
                &search_url,
                ttl_secs,
                force_refresh,
            ),
            parse_gamma_search_json,
        )
        .await;

    if let Ok((mut parsed, _)) = search_res
        && !parsed.is_empty()
    {
        parsed.truncate(limit);
        return Ok(parsed);
    }

    // Fallback: query active high-volume events and match locally by keyword
    let fallback_url = format!(
        "{GAMMA_BASE}/events?active=true&closed=false&order=volume24hr&ascending=false&limit=100"
    );
    let fallback_key = format!("poly:top_active_events:{ttl_secs}");
    let (mut matches, _) = clients
        .cached_get(
            db,
            &clients.http,
            Some(&clients.poly_limiter),
            FetchSpec::new(
                "polymarket",
                &fallback_key,
                &fallback_url,
                ttl_secs,
                force_refresh,
            ),
            |body| parse_gamma_events_filtered(body, q_trim),
        )
        .await?;

    matches.truncate(limit);
    Ok(matches)
}

pub async fn search_macro_markets(
    clients: &SourceClients,
    db: &Db,
    force_refresh: bool,
) -> Result<Vec<PredictionMarketCandidate>> {
    collect_macro_category_markets("polymarket", |query| {
        search_markets_with_cache(
            clients,
            db,
            query,
            MACRO_MARKETS_PER_CATEGORY * 5,
            TTL_SEARCH_SECS,
            force_refresh,
        )
    })
    .await
}

/// Filters out low-volume, overly distant, or non-US contracts for the default macro dashboard.
#[must_use]
pub fn is_high_signal_macro_market(item: &PredictionMarketCandidate, now_ts: i64) -> bool {
    is_us_macro_market(item) && is_high_signal_macro_market_without_geo(item, now_ts)
}

#[must_use]
pub(crate) fn is_high_signal_macro_market_without_geo(
    item: &PredictionMarketCandidate,
    now_ts: i64,
) -> bool {
    let Some(volume) = item.volume_usd.filter(|v| v.is_finite()) else {
        return false;
    };
    if volume < MACRO_MIN_VOLUME_USD {
        return false;
    }
    // Always validate explicit `end_date` against `now_ts` first so cached `days_to_close`
    // values cannot let expired contracts slip through. Support both RFC3339 and YYYY-MM-DD.
    if let Some(end_date) = item.end_date.as_deref()
        && !end_date.trim().is_empty()
    {
        let Some(end_ts) = parse_end_date_ts(end_date) else {
            return false;
        };
        let Some(diff_secs) = end_ts.checked_sub(now_ts) else {
            return false;
        };
        if diff_secs < 0 {
            return false;
        }
        let days = u32::try_from(diff_secs / 86_400).unwrap_or(u32::MAX);
        if days > MACRO_MAX_EXPIRY_DAYS {
            return false;
        }
    } else if let Some(days) = item.signals.days_to_close
        && days > MACRO_MAX_EXPIRY_DAYS
    {
        return false;
    }
    true
}

/// Returns true only for US macro contracts: rejects any non-US country, region, foreign central
/// bank, or foreign currency, and requires an explicit US macro indicator or US Kalshi series.
#[must_use]
pub fn is_us_macro_market(item: &PredictionMarketCandidate) -> bool {
    let url_path = item.url.as_deref().map_or("", |u| {
        u.split_once("://")
            .and_then(|(_, rest)| rest.split_once('/').map(|(_, p)| p))
            .unwrap_or(u)
    });
    let raw = format!("{} {} {url_path}", item.title, item.external_id);
    let normalized = normalize_geo_text(&raw);
    let padded = format!(" {normalized} ");

    const NON_US_PHRASES: &[&str] = &[
        // Regions & global
        " global ",
        " world ",
        " worldwide ",
        " which countries ",
        " imf ",
        " eurozone ",
        " euro area ",
        " european union ",
        " europe ",
        " european ",
        " eu ",
        " g7 ",
        " g20 ",
        " oecd ",
        " brics ",
        " emerging markets ",
        " latam ",
        " latin america ",
        " asia ",
        " asian ",
        // Foreign countries & demonyms
        " south africa ",
        " south african ",
        " china ",
        " chinese ",
        " prc ",
        " uk ",
        " united kingdom ",
        " britain ",
        " british ",
        " england ",
        " canada ",
        " canadian ",
        " japan ",
        " japanese ",
        " germany ",
        " german ",
        " france ",
        " french ",
        " italy ",
        " italian ",
        " spain ",
        " spanish ",
        " brazil ",
        " brazilian ",
        " argentina ",
        " argentine ",
        " mexico ",
        " mexican ",
        " india ",
        " indian ",
        " australia ",
        " australian ",
        " new zealand ",
        " south korea ",
        " south korean ",
        " korea ",
        " korean ",
        " turkey ",
        " turkish ",
        " turkiye ",
        " russia ",
        " russian ",
        " switzerland ",
        " swiss ",
        " sweden ",
        " swedish ",
        " norway ",
        " norwegian ",
        " poland ",
        " polish ",
        " netherlands ",
        " dutch ",
        " belgium ",
        " belgian ",
        " austria ",
        " austrian ",
        " ireland ",
        " irish ",
        " portugal ",
        " portuguese ",
        " greece ",
        " greek ",
        " israel ",
        " israeli ",
        " saudi ",
        " indonesia ",
        " indonesian ",
        " thailand ",
        " thai ",
        " vietnam ",
        " vietnamese ",
        " philippines ",
        " philippine ",
        " malaysia ",
        " malaysian ",
        " singapore ",
        " taiwan ",
        " taiwanese ",
        " hong kong ",
        " colombia ",
        " colombian ",
        " chile ",
        " chilean ",
        " peru ",
        " peruvian ",
        " nigeria ",
        " nigerian ",
        " egypt ",
        " egyptian ",
        " pakistan ",
        " pakistani ",
        " ukraine ",
        " ukrainian ",
        " czech ",
        " czechia ",
        " hungary ",
        " hungarian ",
        " romania ",
        " romanian ",
        " denmark ",
        " danish ",
        " finland ",
        " finnish ",
        " iceland ",
        " venezuela ",
        " venezuelan ",
        // Foreign central banks & currencies
        " ecb ",
        " european central bank ",
        " boe ",
        " bank of england ",
        " boj ",
        " bank of japan ",
        " pboc ",
        " rba ",
        " reserve bank of australia ",
        " rbnz ",
        " boc ",
        " bank of canada ",
        " snb ",
        " riksbank ",
        " norges bank ",
        " rbi ",
        " sarb ",
        " banxico ",
        " bcb ",
        " euro ",
        " eur ",
        " gbp ",
        " sterling ",
        " jpy ",
        " yen ",
        " cny ",
        " rmb ",
        " yuan ",
        " cad ",
        " aud ",
        " nzd ",
        " chf ",
        " zar ",
        " south african rand ",
        " brl ",
        " brazilian real ",
        " ars ",
        " peso ",
        " inr ",
        " rupee ",
        " krw ",
        " korean won ",
        " lira ",
        " iran ",
        " iranian ",
        " hicp ",
        " hm treasury ",
        " ons ",
        " middle east ",
        " uae ",
        " qatar ",
    ];

    if NON_US_PHRASES.iter().any(|phrase| padded.contains(phrase)) {
        return false;
    }

    let ext_lower = item.external_id.to_ascii_lowercase();
    const NON_US_TICKER_PREFIXES: &[&str] = &[
        "kxcanrecession",
        "kxcancpi",
        "kxcangdp",
        "kximfrecess",
        "kxwrecss",
        "wrecss",
        "kxezgdp",
        "kxezcpi",
        "kxesgdp",
        "kxfrgdp",
        "kxdegdp",
        "kxukcpi",
        "kxukgdp",
        "kxjpcpi",
        "kxjpgdp",
        "kxeucpi",
        "kxeugdp",
        "kxchinausgdp",
        "chinausgdp",
        "kxecb",
        "kxboe",
        "kxboj",
        "kxboc",
        "kxrba",
        "kxsnb",
    ];
    if NON_US_TICKER_PREFIXES
        .iter()
        .any(|prefix| ext_lower.starts_with(prefix))
    {
        return false;
    }

    // Require positive US macro context or an official US-scoped Kalshi macro series prefix.
    const US_CONTEXT_PHRASES: &[&str] = &[
        " us ",
        " usa ",
        " united states ",
        " american ",
        " america ",
        " fed ",
        " fomc ",
        " federal reserve ",
        " federal funds ",
        " fed funds ",
        " powell ",
        " bls ",
        " bea ",
        " nber ",
        " treasury ",
        " pce ",
        " personal consumption ",
        " cpi ",
        " nonfarm ",
        " payroll ",
        " payrolls ",
        " jobless ",
    ];
    if US_CONTEXT_PHRASES
        .iter()
        .any(|phrase| padded.contains(phrase))
    {
        return true;
    }

    const US_KALSHI_PREFIXES: &[&str] = &[
        "kxfed",
        "kxratecut",
        "kxratehike",
        "kxemercuts",
        "kxterminalrate",
        "kxcpi",
        "kxpce",
        "kxgdp",
        "kxrecssnber",
        "recssnber",
        "kxnber",
        "kxtechrecess",
        "kxu3",
        "kxpayroll",
        "kxjobless",
        "kxus",
    ];
    item.venue.eq_ignore_ascii_case("kalshi")
        && US_KALSHI_PREFIXES
            .iter()
            .any(|prefix| ext_lower.starts_with(prefix))
}

fn normalize_geo_text(raw: &str) -> String {
    let lowered = raw
        .to_lowercase()
        .replace('\u{2019}', "'")
        .replace("u.s.a.", " usa ")
        .replace("u.s.", " us ")
        .replace("u.k.", " uk ")
        .replace("'s", " ");
    let mut out = String::with_capacity(lowered.len());
    let mut prev_space = true;
    for ch in lowered.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

#[must_use]
pub fn macro_category_matches(item: &PredictionMarketCandidate, category: &str) -> bool {
    if !is_us_macro_market(item) {
        return false;
    }
    let haystack = format!("{} {}", item.title, item.external_id).to_lowercase();
    let keywords: &[&str] = match category {
        "Rates" => &[
            "federal reserve",
            "interest rate",
            "fomc",
            "fed rate",
            "fed funds",
            "federal funds",
            "the fed",
            "rate cut",
            "rate hike",
            "terminal rate",
            "kxfed",
            "kxratecut",
            "kxratehike",
            "kxemercuts",
            "kxterminalrate",
        ],
        "Recession" => &[
            "recession",
            "nber",
            "kxrecession",
            "kxrecssnber",
            "recssnber",
            "kxtechrecess",
        ],
        "Inflation" => &[
            "inflation",
            "cpi",
            "pce",
            "consumer price",
            "personal consumption",
            "kxinflation",
            "kxcpi",
            "kxpce",
        ],
        "Labor & Growth" => &[
            "unemployment",
            "jobless",
            "payroll",
            "nonfarm",
            "employment",
            "gdp",
            "gross domestic product",
            "economic growth",
            "kxu3",
            "kxpayroll",
            "kxjobless",
            "kxgdp",
        ],
        _ => return false,
    };
    keywords.iter().any(|keyword| haystack.contains(keyword))
}

/// Fetches live YES probability and historical shifts for a linked Polymarket `external_id`.
/// `external_id` can be a CLOB YES `token_id` (long numeric string) or a Gamma market `slug`/`id`.
pub async fn fetch_market_quote(
    clients: &SourceClients,
    db: &Db,
    external_id: &str,
    force_refresh: bool,
) -> Result<MarketQuote> {
    let (token_id, meta_prob, volume_usd, liquidity_usd, mut spread, market_url, market_title) =
        if external_id.len() > 20 && external_id.chars().all(|c| c.is_ascii_digit()) {
            let url = format!(
                "{GAMMA_BASE}/markets?clob_token_ids={}",
                urlencoding::encode(external_id)
            );
            let cache_key = format!("poly:gamma_tok:{external_id}");
            match resolve_gamma_market_by_url(
                clients,
                db,
                &cache_key,
                &url,
                external_id,
                force_refresh,
            )
            .await
            {
                Ok(meta) => (
                    external_id.to_string(),
                    meta.fields.1,
                    meta.fields.2,
                    meta.liquidity_usd,
                    meta.fields.3,
                    meta.url,
                    meta.title,
                ),
                Err(e) => {
                    tracing::warn!(external_id, error = %e, "Polymarket Gamma metadata lookup failed for CLOB token");
                    (external_id.to_string(), None, None, None, None, None, None)
                }
            }
        } else {
            let meta = resolve_gamma_market(clients, db, external_id, force_refresh).await?;
            (
                meta.fields.0,
                meta.fields.1,
                meta.fields.2,
                meta.liquidity_usd,
                meta.fields.3,
                meta.url,
                meta.title,
            )
        };

    // Fetch live CLOB spread first, then use CLOB midpoint only on tight books (<= 10pp)
    // and last-trade-price / Gamma outcomePrices otherwise (never one-sided best ask).
    let mut yes_prob = meta_prob;
    let mut last_clob_err: Option<CvcError> = None;
    if !token_id.is_empty() {
        if spread.is_none() {
            let spread_url = format!(
                "{CLOB_BASE}/spread?token_id={}",
                urlencoding::encode(&token_id)
            );
            let spread_key = format!("poly:clob_spread:{token_id}");
            match clients
                .cached_get(
                    db,
                    &clients.http,
                    Some(&clients.poly_limiter),
                    FetchSpec::new(
                        "polymarket",
                        &spread_key,
                        &spread_url,
                        TTL_QUOTE_SECS,
                        force_refresh,
                    ),
                    |body| {
                        parse_clob_spread_json(body).ok_or_else(|| {
                            CvcError::source("polymarket", "CLOB spread is missing or invalid")
                        })
                    },
                )
                .await
            {
                Ok((parsed_spread, _)) => spread = Some(parsed_spread),
                Err(e @ CvcError::Db(_)) => return Err(e),
                Err(e) => {
                    tracing::debug!(token_id, error = %e, "Polymarket CLOB spread fetch failed");
                    last_clob_err = Some(e);
                }
            }
        }

        let tight_book = spread.is_some_and(|s| s.is_finite() && (0.0..=0.10).contains(&s));
        if tight_book {
            let mid_url = format!(
                "{CLOB_BASE}/midpoint?token_id={}",
                urlencoding::encode(&token_id)
            );
            let mid_key = format!("poly:clob_mid:{token_id}");
            match clients
                .cached_get(
                    db,
                    &clients.http,
                    Some(&clients.poly_limiter),
                    FetchSpec::new(
                        "polymarket",
                        &mid_key,
                        &mid_url,
                        TTL_QUOTE_SECS,
                        force_refresh,
                    ),
                    |body| {
                        let resp: ClobMidpointResp =
                            parse_source_json("polymarket", "CLOB midpoint JSON", body)?;
                        resp.mid
                            .and_then(|price| price.parse::<f64>().ok())
                            .filter(|price| price.is_finite() && (0.0..=1.0).contains(price))
                            .ok_or_else(|| {
                                CvcError::source(
                                    "polymarket",
                                    "CLOB midpoint is missing or invalid",
                                )
                            })
                    },
                )
                .await
            {
                Ok((p, _)) => yes_prob = Some(p),
                Err(e @ CvcError::Db(_)) => return Err(e),
                Err(e) => {
                    tracing::debug!(token_id, error = %e, "Polymarket CLOB midpoint fetch failed");
                    last_clob_err = Some(e);
                }
            }
        } else {
            let last_url = format!(
                "{CLOB_BASE}/last-trade-price?token_id={}",
                urlencoding::encode(&token_id)
            );
            let last_key = format!("poly:clob_last:{token_id}");
            match clients
                .cached_get(
                    db,
                    &clients.http,
                    Some(&clients.poly_limiter),
                    FetchSpec::new(
                        "polymarket",
                        &last_key,
                        &last_url,
                        TTL_QUOTE_SECS,
                        force_refresh,
                    ),
                    |body| {
                        let resp: ClobPriceResp =
                            parse_source_json("polymarket", "CLOB last-trade JSON", body)?;
                        resp.price
                            .and_then(|price| price.parse::<f64>().ok())
                            .filter(|price| price.is_finite() && (0.0..=1.0).contains(price))
                            .ok_or_else(|| {
                                CvcError::source(
                                    "polymarket",
                                    "CLOB last-trade price is missing or invalid",
                                )
                            })
                    },
                )
                .await
            {
                Ok((p, _)) => yes_prob = Some(p),
                Err(e @ CvcError::Db(_)) => return Err(e),
                Err(e) => {
                    tracing::debug!(token_id, error = %e, "Polymarket CLOB last-trade fetch failed");
                    last_clob_err = Some(e);
                }
            }
        }
    }

    let prob = match yes_prob {
        Some(p) => p,
        None => {
            return Err(last_clob_err.unwrap_or_else(|| {
                CvcError::source(
                    "polymarket",
                    format!("unable to resolve price for {external_id}"),
                )
            }));
        }
    };

    // Fetch 14d Data API v2 price history for delta calculations
    let (delta_24h, delta_7d, delta_14d) = if token_id.is_empty() {
        (None, None, None)
    } else {
        fetch_price_history_deltas(clients, db, &token_id, prob, force_refresh).await
    };

    Ok(MarketQuote {
        title: market_title,
        yes_prob: prob,
        volume_usd,
        liquidity_usd,
        open_interest_usd: None,
        spread,
        delta_24h,
        delta_7d,
        delta_14d,
        url: market_url,
    })
}

/// Parsed `(token_id, yes_prob, volume_usd, spread)` metadata from a Gamma market response.
pub type GammaMarketQuoteFields = (String, Option<f64>, Option<f64>, Option<f64>);

#[derive(Debug, Clone)]
struct GammaMarketMeta {
    fields: GammaMarketQuoteFields,
    liquidity_usd: Option<f64>,
    url: Option<String>,
    title: Option<String>,
}

async fn resolve_gamma_market(
    clients: &SourceClients,
    db: &Db,
    slug_or_id: &str,
    force_refresh: bool,
) -> Result<GammaMarketMeta> {
    let url = if slug_or_id.chars().all(|c| c.is_ascii_digit()) {
        format!("{GAMMA_BASE}/markets/{}", urlencoding::encode(slug_or_id))
    } else {
        format!(
            "{GAMMA_BASE}/markets?slug={}",
            urlencoding::encode(slug_or_id)
        )
    };
    let cache_key = format!("poly:gamma_mkt:{slug_or_id}");
    resolve_gamma_market_by_url(clients, db, &cache_key, &url, slug_or_id, force_refresh).await
}

async fn resolve_gamma_market_by_url(
    clients: &SourceClients,
    db: &Db,
    cache_key: &str,
    url: &str,
    label: &str,
    force_refresh: bool,
) -> Result<GammaMarketMeta> {
    let (meta, _) = clients
        .cached_get(
            db,
            &clients.http,
            Some(&clients.poly_limiter),
            FetchSpec::new("polymarket", cache_key, url, TTL_QUOTE_SECS, force_refresh),
            |body| {
                let parsed = parse_gamma_market_metadata(body, label)?;
                let (token_id, prob, _, _) = &parsed.fields;
                if token_id.is_empty() && prob.is_none() {
                    Err(CvcError::source(
                        "polymarket",
                        format!("no market found for {label}"),
                    ))
                } else {
                    Ok(parsed)
                }
            },
        )
        .await?;

    Ok(meta)
}

/// Pure parser for Gamma single-market (or 1-element array) metadata JSON.
pub fn parse_gamma_market_quote_json(body: &str, label: &str) -> Result<GammaMarketQuoteFields> {
    parse_gamma_market_metadata(body, label).map(|meta| meta.fields)
}

fn parse_gamma_market_metadata(body: &str, label: &str) -> Result<GammaMarketMeta> {
    let mkt: GammaMarket = if body.trim_start().starts_with('[') {
        let list: Vec<GammaMarket> =
            parse_source_json("polymarket", "Gamma market array JSON", body)?;
        list.into_iter()
            .next()
            .ok_or_else(|| CvcError::source("polymarket", format!("no market found for {label}")))?
    } else {
        parse_source_json("polymarket", "Gamma market JSON", body)?
    };

    let yes_idx = yes_index(&mkt.outcomes);
    let token_id = yes_idx
        .and_then(|idx| extract_indexed_string(&mkt.clob_token_ids, idx))
        .unwrap_or_default();
    let prob = yes_idx.and_then(|idx| extract_yes_prob(&mkt.outcome_prices, idx));
    let vol = extract_volume(&mkt);
    let liquidity_usd = extract_liquidity(&mkt);
    let spread = extract_gamma_spread(&mkt);
    let event_slug = mkt.events.as_ref().and_then(|events| {
        events
            .iter()
            .filter_map(|event| event.slug.as_deref())
            .find(|slug| !slug.trim().is_empty())
    });
    let url = polymarket_event_url(event_slug, mkt.slug.as_deref());
    let title = mkt
        .question
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    Ok(GammaMarketMeta {
        fields: (token_id, prob, vol, spread),
        liquidity_usd,
        url,
        title,
    })
}

/// Pure parser for Polymarket CLOB `/spread?token_id=...` JSON response.
#[must_use]
pub fn parse_clob_spread_json(body: &str) -> Option<f64> {
    let resp: ClobSpreadResp = serde_json::from_str(body).ok()?;
    resp.spread.filter(|s| (0.0..=1.0).contains(s))
}

fn parse_price_history_json(body: &str) -> Result<Vec<PriceHistoryPoint>> {
    let resp: DataApiHistoryResp =
        parse_source_json("polymarket", "Data API price history JSON", body)?;
    let Some(rows) = resp.data else {
        return Err(CvcError::source(
            "polymarket",
            "Data API price history is missing its data array",
        ));
    };
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            row.price
                .filter(|p| p.is_finite() && (0.0..=1.0).contains(p))
                .map(|price| PriceHistoryPoint {
                    timestamp: row.timestamp,
                    price,
                })
        })
        .collect())
}

async fn fetch_price_history_deltas(
    clients: &SourceClients,
    db: &Db,
    token_id: &str,
    current_prob: f64,
    force_refresh: bool,
) -> (Option<f64>, Option<f64>, Option<f64>) {
    let url = format!(
        "{DATA_API_BASE}/v2/prices-history?token_id={}&interval=1m&bucket_seconds=3600",
        urlencoding::encode(token_id)
    );
    let cache_key = format!("poly:hist:v2:{token_id}");
    let (pts, _) = match clients
        .cached_get(
            db,
            &clients.http,
            Some(&clients.poly_limiter),
            FetchSpec::new(
                "polymarket",
                &cache_key,
                &url,
                TTL_QUOTE_SECS,
                force_refresh,
            ),
            parse_price_history_json,
        )
        .await
    {
        Ok(res) => res,
        Err(e) => {
            tracing::warn!(token_id, error = %e, "Polymarket price history fetch failed");
            return (None, None, None);
        }
    };

    if pts.is_empty() {
        return (None, None, None);
    }

    let now = Utc::now().timestamp();
    compute_price_history_deltas(&pts, current_prob, now)
}

fn compute_price_history_deltas(
    pts: &[PriceHistoryPoint],
    current_prob: f64,
    now: i64,
) -> (Option<f64>, Option<f64>, Option<f64>) {
    // Compare history points against the latest history point (same midpoint/last basis)
    // to avoid half-spread skew from live CLOB ask quotes.
    let current_ref = nearest_prob_before(pts, now, 6 * 3_600).unwrap_or(current_prob);
    let d1 = nearest_prob_before(pts, now - 86_400, 12 * 3_600).map(|old| current_ref - old);
    let d7 = nearest_prob_before(pts, now - 7 * 86_400, 3 * 86_400).map(|old| current_ref - old);
    let d14 = nearest_prob_before(pts, now - 14 * 86_400, 3 * 86_400).map(|old| current_ref - old);
    (d1, d7, d14)
}

fn extract_gamma_spread(mkt: &GammaMarket) -> Option<f64> {
    match (mkt.best_bid, mkt.best_ask) {
        (Some(b), Some(a)) if a > 0.0 && a >= b => Some(a - b),
        (Some(_), Some(_)) => None, // explicit 0/0 or inverted book: ignore raw spread=0
        _ => mkt.spread.filter(|s| (0.0..=1.0).contains(s)),
    }
}

fn nearest_prob_before(
    pts: &[PriceHistoryPoint],
    target_ts: i64,
    tolerance_secs: i64,
) -> Option<f64> {
    let max_diff = u64::try_from(tolerance_secs).unwrap_or(0);
    pts.iter()
        .filter(|pt| pt.price.is_finite())
        .min_by_key(|pt| pt.timestamp.abs_diff(target_ts))
        .filter(|pt| pt.timestamp.abs_diff(target_ts) <= max_diff)
        .map(|pt| pt.price)
}

pub fn parse_gamma_search_json(body: &str) -> Result<Vec<PredictionMarketCandidate>> {
    let resp: GammaSearchResp = parse_source_json("polymarket", "Gamma search JSON", body)?;
    if resp.events.is_none() && resp.markets.is_none() {
        return Err(CvcError::source(
            "polymarket",
            "Gamma search response has no events or markets array",
        ));
    }

    let mut out = Vec::new();
    if let Some(events) = resp.events {
        for ev in events {
            collect_event_candidates(ev, &mut out);
        }
    }
    if out.is_empty()
        && let Some(markets) = resp.markets
    {
        for m in markets {
            if let Some(c) = market_to_candidate(m, None) {
                out.push(c);
            }
        }
    }
    Ok(out)
}

pub fn parse_gamma_events_filtered(
    body: &str,
    query: &str,
) -> Result<Vec<PredictionMarketCandidate>> {
    let events: Vec<GammaEvent> = parse_source_json("polymarket", "Gamma events JSON", body)?;
    let terms: Vec<String> = {
        let raw: Vec<String> = query
            .to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(std::string::ToString::to_string)
            .collect();
        let substantive: Vec<String> = raw
            .iter()
            .filter(|t| t.len() >= 3 || matches!(t.as_str(), "uk" | "eu"))
            .cloned()
            .collect();
        if substantive.is_empty() {
            raw
        } else {
            substantive
        }
    };

    let mut out = Vec::new();
    for ev in events {
        let ev_title = ev.title.clone().unwrap_or_default().to_lowercase();
        let ev_slug = ev.slug.clone();
        for m in ev.markets.unwrap_or_default() {
            if m.closed == Some(true) || m.active == Some(false) {
                continue;
            }
            let q = m.question.clone().unwrap_or_default().to_lowercase();
            let hay_tokens: std::collections::HashSet<&str> = q
                .split(|c: char| !c.is_ascii_alphanumeric())
                .chain(ev_title.split(|c: char| !c.is_ascii_alphanumeric()))
                .filter(|t| !t.is_empty())
                .collect();
            let matches = terms.is_empty()
                || terms.iter().any(|t| {
                    if t.len() <= 3 {
                        hay_tokens.contains(t.as_str())
                    } else {
                        q.contains(t.as_str()) || ev_title.contains(t.as_str())
                    }
                });
            if matches && let Some(c) = market_to_candidate(m, ev_slug.as_deref()) {
                out.push(c);
            }
        }
    }
    crate::sources::sort_candidates_by_volume_desc(&mut out);
    Ok(out)
}

fn collect_event_candidates(ev: GammaEvent, out: &mut Vec<PredictionMarketCandidate>) {
    let ev_slug = ev.slug.clone();
    for m in ev.markets.unwrap_or_default() {
        if m.closed == Some(true) || m.active == Some(false) {
            continue;
        }
        if let Some(c) = market_to_candidate(m, ev_slug.as_deref()) {
            out.push(c);
        }
    }
}

fn market_to_candidate(
    m: GammaMarket,
    event_slug: Option<&str>,
) -> Option<PredictionMarketCandidate> {
    if m.closed == Some(true) || m.active == Some(false) {
        return None;
    }
    let raw_title = m.question.clone()?;
    let title = crate::sources::clean_snippet(&raw_title, 220);
    if title.is_empty() {
        return None;
    }
    // Prefer the CLOB YES token_id (resolved from the outcomes labels), else
    // slug or numeric id
    let yes_idx = yes_index(&m.outcomes);
    if m.outcomes.is_none() {
        tracing::warn!(
            market = ?m.slug,
            "Polymarket outcomes missing; assuming first-position YES"
        );
    }
    let external_id = yes_idx
        .and_then(|idx| extract_indexed_string(&m.clob_token_ids, idx))
        .or_else(|| m.slug.clone())
        .or_else(|| m.id.clone())?;
    let event_slug = event_slug.or_else(|| {
        m.events
            .as_ref()?
            .iter()
            .find_map(|event| event.slug.as_deref())
    });
    let url = polymarket_event_url(event_slug, m.slug.as_deref());
    let yes_prob = yes_idx
        .and_then(|idx| extract_yes_prob(&m.outcome_prices, idx))
        .map(crate::stats::round4);
    let spread = extract_gamma_spread(&m);
    let volume_usd = extract_volume(&m).map(crate::stats::round2);
    let signals = MarketSignals::from_raw(
        yes_prob,
        spread,
        m.one_day_price_change
            .filter(|v| v.is_finite() && (-1.0..=1.0).contains(v)),
        m.volume24hr,
        days_to_close(m.end_date.as_deref()),
        volume_usd,
    );
    Some(PredictionMarketCandidate {
        venue: "polymarket".to_string(),
        external_id,
        title,
        yes_prob,
        volume_usd,
        end_date: m.end_date,
        url,
        matched_query: None,
        signals,
        sibling_count: 0,
    })
}

fn polymarket_event_url(event_slug: Option<&str>, market_slug: Option<&str>) -> Option<String> {
    event_slug
        .or(market_slug)
        .map(str::trim)
        .filter(|slug| !slug.is_empty())
        .map(|slug| format!("https://polymarket.com/event/{slug}"))
}

/// Resolves the "Yes" outcome index from the `outcomes` label array.
/// - `outcomes == None`: legacy first-position fallback (caller warns).
/// - `outcomes == Some(...)`: requires an explicit `"yes"` label; non-Yes/No binary or
///   multi-outcome markets and malformed outcome strings return `None`.
fn yes_index(outcomes: &Option<Vec<String>>) -> Option<usize> {
    let Some(labels) = outcomes else {
        return Some(0);
    };
    labels
        .iter()
        .position(|l| l.trim().eq_ignore_ascii_case("yes"))
}

fn extract_yes_prob(val: &Option<Vec<f64>>, idx: usize) -> Option<f64> {
    let probs = val.as_ref()?;
    if probs
        .iter()
        .any(|p| !p.is_finite() || !(0.0..=1.0).contains(p))
    {
        return None;
    }
    // Reject degenerate all-zero outcome price vectors (e.g., ["0.0", "0.0"]).
    if probs.len() >= 2 && probs.iter().sum::<f64>() <= 0.0 {
        return None;
    }
    probs.get(idx).copied()
}

fn extract_indexed_string(val: &Option<Vec<String>>, idx: usize) -> Option<String> {
    val.as_ref()?.get(idx).cloned()
}

fn extract_volume(m: &GammaMarket) -> Option<f64> {
    m.volume_num
        .or(m.volume)
        .filter(|v| v.is_finite() && *v >= 0.0)
}

fn extract_liquidity(m: &GammaMarket) -> Option<f64> {
    m.liquidity_num
        .or(m.liquidity)
        .filter(|v| v.is_finite() && *v >= 0.0)
}

pub(crate) fn parse_end_date_ts(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.timestamp());
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        return d.and_hms_opt(23, 59, 59).map(|dt| dt.and_utc().timestamp());
    }
    None
}

pub(crate) fn days_to_close(end_date: Option<&str>) -> Option<u32> {
    let end_ts = parse_end_date_ts(end_date?)?;
    let now_ts = Utc::now().timestamp();
    if end_ts <= now_ts {
        return None;
    }
    let days = (end_ts - now_ts) / 86_400;
    Some(u32::try_from(days).unwrap_or(u32::MAX))
}

#[cfg(test)]
mod delta_tests {
    use super::{
        PriceHistoryPoint, compute_price_history_deltas, days_to_close, nearest_prob_before,
        parse_gamma_market_metadata, parse_gamma_market_quote_json, parse_price_history_json,
    };

    #[test]
    fn gamma_quote_metadata_keeps_event_url_title_and_supports_legacy_payloads() {
        let meta = parse_gamma_market_metadata(
            r#"{
                "slug":"market-slug",
                "question":"Will Anthropic announce bankruptcy?",
                "clobTokenIds":["123"],
                "events":[{"slug":"canonical-event"}],
                "liquidityNum":15250.5
            }"#,
            "test",
        )
        .unwrap();
        assert_eq!(meta.fields.0, "123");
        assert_eq!(meta.liquidity_usd, Some(15250.5));
        assert_eq!(
            meta.url.as_deref(),
            Some("https://polymarket.com/event/canonical-event")
        );
        assert_eq!(
            meta.title.as_deref(),
            Some("Will Anthropic announce bankruptcy?")
        );

        let fallback = parse_gamma_market_metadata(r#"{"slug":"market-slug"}"#, "test").unwrap();
        assert_eq!(
            fallback.url.as_deref(),
            Some("https://polymarket.com/event/market-slug")
        );
        assert!(fallback.title.is_none());
        let legacy = parse_gamma_market_metadata(r#"{"id":"1"}"#, "test").unwrap();
        assert!(legacy.url.is_none());
    }

    #[tokio::test]
    async fn fallback_cache_key_separates_search_ttls() {
        use super::search_markets_with_cache;
        use crate::config::AppConfig;
        use crate::db::Db;
        use crate::sources::SourceClients;

        let db = Db::open_in_memory().await.unwrap();
        let clients = SourceClients::new(&AppConfig::default()).unwrap();
        db.cache_put("poly:search:fed:60", r#"{"events":[]}"#, 3_600)
            .await
            .unwrap();
        db.cache_put("poly:top_active_events:{ttl_secs}", "[]", 3_600)
            .await
            .unwrap();
        db.cache_put(
            "poly:top_active_events:60",
            r#"[{"slug":"fed","title":"Fed","markets":[{"id":"1","question":"Fed cut"}]}]"#,
            3_600,
        )
        .await
        .unwrap();

        let markets = search_markets_with_cache(&clients, &db, "fed", 10, 60, false)
            .await
            .unwrap();
        assert_eq!(markets.len(), 1);
        assert_eq!(markets[0].external_id, "1");
    }

    #[test]
    fn past_close_has_no_days_to_close() {
        assert_eq!(days_to_close(Some("2000-01-01T00:00:00Z")), None);
        assert!(days_to_close(Some("2999-01-01T00:00:00Z")).is_some());
    }

    #[test]
    fn recent_single_point_cannot_become_its_own_24h_baseline() {
        let now = 1_800_000_000;
        let recent = [PriceHistoryPoint {
            timestamp: now - 300,
            price: 0.5,
        }];
        assert_eq!(nearest_prob_before(&recent, now - 86_400, 12 * 3_600), None);
        let valid = [PriceHistoryPoint {
            timestamp: now - 86_400,
            price: 0.4,
        }];
        assert_eq!(
            nearest_prob_before(&valid, now - 86_400, 12 * 3_600),
            Some(0.4)
        );
        assert_eq!(
            nearest_prob_before(&recent, now - 7 * 86_400, 3 * 86_400),
            None
        );
    }

    #[test]
    fn clob_deltas_use_history_basis_and_zero_book_ignores_zero_spread() {
        let now = 1_800_000_000;
        let pts = [
            PriceHistoryPoint {
                timestamp: now - 86_400,
                price: 0.50,
            },
            PriceHistoryPoint {
                timestamp: now - 1_800,
                price: 0.50,
            },
        ];
        // Even if live CLOB ask is 0.60, flat midpoint history yields 0.0 delta (no half-spread skew).
        let (d1, _, _) = compute_price_history_deltas(&pts, 0.60, now);
        assert_eq!(d1, Some(0.0));

        let zero_book_with_zero_spread = r#"{
            "clobTokenIds": "[\"tok\"]",
            "outcomePrices": "[\"0.50\",\"0.50\"]",
            "bestBid": "0.0",
            "bestAsk": "0.0",
            "spread": "0.0"
        }"#;
        let (_, _, _, spread) =
            parse_gamma_market_quote_json(zero_book_with_zero_spread, "z").unwrap();
        assert_eq!(spread, None);
    }

    #[test]
    fn reordered_outcomes_resolve_the_yes_side() {
        // outcomes ["No", "Yes"] with prices ["0.75", "0.25"]: the crowd is
        // 75% YES, so the YES probability is 0.25 and the YES token is second.
        let meta = parse_gamma_market_metadata(
            r#"{
                "slug":"fed-cut",
                "question":"Will the Fed cut rates in June?",
                "outcomes":["No","Yes"],
                "outcomePrices":["0.75","0.25"],
                "clobTokenIds":["tok-no","tok-yes"]
            }"#,
            "test",
        )
        .unwrap();
        assert!((meta.fields.1.unwrap() - 0.25).abs() < 1e-9);
        assert_eq!(meta.fields.0, "tok-yes");
    }

    #[test]
    fn binary_outcomes_without_a_yes_side_yield_no_probability() {
        let meta = parse_gamma_market_metadata(
            r#"{
                "slug":"up-or-down",
                "question":"Up or down?",
                "outcomes":["Up","Down"],
                "outcomePrices":["0.60","0.40"],
                "clobTokenIds":["tok-up","tok-down"]
            }"#,
            "test",
        )
        .unwrap();
        assert!(
            meta.fields.1.is_none(),
            "a first-position price is not a YES probability"
        );
    }

    #[test]
    fn one_day_price_change_outside_unit_range_is_dropped() {
        let body = r#"[{"slug":"ev","title":"Test event","markets":[{
            "slug":"m","question":"Will the test pass?",
            "outcomes":["Yes","No"],
            "outcomePrices":["0.50","0.50"],
            "oneDayPriceChange":"105",
            "volume24hr":"1000",
            "active":true,
            "closed":false
        }]}]"#;
        let out = super::parse_gamma_events_filtered(body, "").unwrap();
        assert_eq!(out.len(), 1);
        assert!(
            out[0].signals.price_change_24h.is_none(),
            "105 is not a valid daily probability change: {:?}",
            out[0].signals.price_change_24h
        );
    }

    #[test]
    fn parses_data_api_v2_price_history_and_filters_invalid_prices() {
        let body = r#"{
            "data": [
                {"timestamp": 1794373200, "price": 0.095, "resolution_seconds": 3600},
                {"timestamp": 1794376800, "price": "0.125", "resolution_seconds": 3600},
                {"timestamp": 1794380400, "price": null, "resolution_seconds": 3600},
                {"timestamp": 1794384000, "price": -0.01, "resolution_seconds": 3600},
                {"timestamp": 1794387600, "price": 1.05, "resolution_seconds": 3600},
                {"timestamp": 1796965609, "price": 0.0255, "resolution_seconds": 0}
            ],
            "pagination": {"limit": 10000, "offset": 0, "has_more": false, "next_cursor": null}
        }"#;
        let pts = parse_price_history_json(body).expect("valid Data API v2 payload");
        assert_eq!(
            pts,
            vec![
                PriceHistoryPoint {
                    timestamp: 1794373200,
                    price: 0.095,
                },
                PriceHistoryPoint {
                    timestamp: 1794376800,
                    price: 0.125,
                },
                PriceHistoryPoint {
                    timestamp: 1796965609,
                    price: 0.0255,
                },
            ],
            "should retain valid numeric/string unit-range prices and filter null/out-of-range rows"
        );
    }

    #[test]
    fn rejects_missing_data_or_malformed_price_history_json() {
        let legacy = r#"{"history":[{"t":1794373200,"p":0.5}]}"#;
        assert!(
            parse_price_history_json(legacy).is_err(),
            "legacy CLOB history payload without `data` array must fail"
        );
        assert!(
            parse_price_history_json("not-json").is_err(),
            "malformed JSON must fail"
        );
    }
}
