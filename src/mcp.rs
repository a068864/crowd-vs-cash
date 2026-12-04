use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::stdio,
    ServerHandler, ServiceExt,
};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::service::CvcService;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AnalyzeTickerArgs {
    /// US stock ticker or macro ETF symbol (e.g. NVDA, TSLA, TLT, SPY)
    pub symbol: String,
    /// Force bypass of SQLite TTL cache and re-fetch upstream sources (default: false)
    #[serde(default)]
    pub refresh: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScanWatchlistArgs {
    /// Sort criterion: flag_count (default), wiki_pct_desc, news_vel_desc, short_pct_desc, insider_buys_desc, odds_move_desc, gdelt_vol_desc, analyst_buy_desc, analyst_buy_asc, pe_asc, fcf_yield_desc
    #[serde(default = "default_sort")]
    pub sort_by: String,
    /// Maximum number of watchlist rows to return (default: 25)
    #[serde(default = "default_scan_limit")]
    pub limit: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchMarketsArgs {
    /// Search terms or Kalshi series prefix (e.g. "Fed", "NVDA", "recession", "KXFED")
    pub query: String,
    /// Venue filter: all (default), polymarket, or kalshi
    #[serde(default = "default_venue")]
    pub venue: String,
    /// Maximum candidates to return (default: 10)
    #[serde(default = "default_search_limit")]
    pub limit: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LinkMarketArgs {
    /// Ticker symbol to attach the contract to (e.g. NVDA, TLT)
    pub symbol: String,
    /// Prediction market venue: polymarket or kalshi
    pub venue: String,
    /// Polymarket CLOB token_id/slug or Kalshi market ticker (from search_prediction_markets)
    pub external_id: String,
    /// Human-readable contract title
    pub title: String,
    /// Directional relation of a YES outcome to the ticker: bullish, bearish, or macro
    #[serde(default = "default_relation")]
    pub relation: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ManageWatchlistArgs {
    /// Operation: add, update, remove, or list
    pub action: String,
    /// Ticker symbol (required for add, update, remove)
    pub symbol: Option<String>,
    /// Optional Wikipedia article slug override (e.g. "Nvidia", "Apple_Inc.")
    pub wiki_slug: Option<String>,
    /// Optional GDELT DOC query override (e.g. "(\"Nvidia\" OR \"NVDA\")")
    pub gdelt_query: Option<String>,
    /// Optional Google Trends query string (reserved for v1.1 SerpApi)
    pub trends_query: Option<String>,
    /// Mark ticker as a macro/sector ETF (skips SEC Form 4 insider lookup)
    pub is_macro_etf: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MacroRegimeArgs {
    /// Force bypass of SQLite TTL cache (default: false)
    #[serde(default)]
    pub refresh: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SyncStatusArgs {
    /// Optional list of specific symbols to refresh (defaults to entire watchlist)
    pub symbols: Option<Vec<String>>,
    /// If true, only report DB/cache/config health without making network calls (default: false)
    #[serde(default)]
    pub dry_run: bool,
}

fn default_sort() -> String {
    "flag_count".to_string()
}
fn default_scan_limit() -> usize {
    25
}
fn default_venue() -> String {
    "all".to_string()
}
fn default_search_limit() -> usize {
    10
}
fn default_relation() -> String {
    "macro".to_string()
}

#[derive(Clone)]
pub struct CvcMcpServer {
    service: CvcService,
    tool_router: ToolRouter<Self>,
}

impl CvcMcpServer {
    pub fn new(service: CvcService) -> Self {
        Self {
            service,
            tool_router: Self::tool_router(),
        }
    }
}

#[tool_router]
impl CvcMcpServer {
    #[tool(
        name = "analyze_ticker",
        description = "Fetch and return a structured `cvc.ticker_dossier.v3` contrarian dossier for a US stock or macro ETF: attention (Wikipedia with cultural/obituary filter, 90d deduplicated news_velocity + 6-class catalyst breakdown, ApeWisdom retail_chatter, GDELT), issuer-verified Form 4 insiders (with 10%-owner separation & per-tx 10b5-1 guards), FINRA short_volume, prediction_markets, market_context (valuation multiples + 5y percentiles + capital returns, analyst consensus, EPS revisions, earnings, SEC XBRL actuals, deterministic 8-K summaries, CFTC COT), longitudinal changes_since_last_scan, and an isolated final untrusted_text block (H1.., S1..)."
    )]
    async fn analyze_ticker(
        &self,
        Parameters(args): Parameters<AnalyzeTickerArgs>,
    ) -> Result<String, String> {
        let dossier = self
            .service
            .analyze_ticker(&args.symbol, args.refresh)
            .await
            .map_err(|e| e.to_string())?;
        serde_json::to_string(&dossier).map_err(|e| e.to_string())
    }

    #[tool(
        name = "scan_watchlist",
        description = "Scan all cached watchlist tickers and return a ranked table of sample-guarded empirical outlier flags, guarded 90-day Wikipedia/GDELT/FINRA percentiles (0..100), 90-day SEC Form 4 discretionary buy vs 10b5-1/other sell USD totals, and linked prediction-market 7-day shifts (pp)."
    )]
    async fn scan_watchlist(
        &self,
        Parameters(args): Parameters<ScanWatchlistArgs>,
    ) -> Result<String, String> {
        let rows = self
            .service
            .scan_watchlist(&args.sort_by, args.limit)
            .await
            .map_err(|e| e.to_string())?;
        serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())
    }

    #[tool(
        name = "search_prediction_markets",
        description = "Search live Polymarket Gamma and Kalshi v2 prediction markets by keyword or Kalshi series ticker (e.g. KXFED, recession, NVDA) to find real-money crowd probability contracts to inspect or link to a ticker."
    )]
    async fn search_prediction_markets(
        &self,
        Parameters(args): Parameters<SearchMarketsArgs>,
    ) -> Result<String, String> {
        let (markets, source_errors) = self
            .service
            .search_prediction_markets(&args.query, &args.venue, args.limit)
            .await
            .map_err(|e| e.to_string())?;
        serde_json::to_string_pretty(&serde_json::json!({
            "query": args.query,
            "markets": markets,
            "source_errors": source_errors,
        }))
        .map_err(|e| e.to_string())
    }

    #[tool(
        name = "link_prediction_market",
        description = "Bind a Polymarket or Kalshi prediction market contract to a tracked ticker in local SQLite and capture an initial probability snapshot."
    )]
    async fn link_prediction_market(
        &self,
        Parameters(args): Parameters<LinkMarketArgs>,
    ) -> Result<String, String> {
        let (link, snapshot, source_errors) = self
            .service
            .link_prediction_market(
                &args.symbol,
                &args.venue,
                &args.external_id,
                &args.title,
                &args.relation,
            )
            .await
            .map_err(|e| e.to_string())?;
        serde_json::to_string_pretty(&serde_json::json!({
            "link": link,
            "initial_snapshot": snapshot,
            "source_errors": source_errors,
        }))
        .map_err(|e| e.to_string())
    }

    #[tool(
        name = "manage_watchlist",
        description = "Add, update, remove, or list tracked tickers in the local SQLite watchlist. Adding a stock automatically resolves its SEC CIK and suggests a Wikipedia slug."
    )]
    async fn manage_watchlist(
        &self,
        Parameters(args): Parameters<ManageWatchlistArgs>,
    ) -> Result<String, String> {
        match args.action.trim().to_lowercase().as_str() {
            "list" => {
                let list = self
                    .service
                    .list_watchlist()
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::to_string_pretty(&list).map_err(|e| e.to_string())
            }
            "add" | "update" => {
                let sym = args
                    .symbol
                    .as_deref()
                    .ok_or_else(|| "symbol is required for add/update".to_string())?;
                let rec = self
                    .service
                    .add_or_update_ticker(
                        sym,
                        args.wiki_slug,
                        args.gdelt_query,
                        args.trends_query,
                        args.is_macro_etf,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::to_string_pretty(&rec).map_err(|e| e.to_string())
            }
            "remove" => {
                let sym = args
                    .symbol
                    .as_deref()
                    .ok_or_else(|| "symbol is required for remove".to_string())?;
                let deleted = self
                    .service
                    .remove_ticker(sym)
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::to_string_pretty(&serde_json::json!({
                    "symbol": sym.to_uppercase(),
                    "removed": deleted
                }))
                .map_err(|e| e.to_string())
            }
            other => Err(format!(
                "unknown action '{other}'; expected add, update, remove, or list"
            )),
        }
    }

    #[tool(
        name = "macro_regime",
        description = "Fetch current US macro prediction-market probabilities (Polymarket Fed/recession/inflation + Kalshi KXFED), CFTC Commitments of Traders speculative net positioning (S&P 500, 10Y Treasury, gold, crude oil) with 52-week percentiles, 90-day GDELT macro coverage/tone percentiles, and recent headlines."
    )]
    async fn macro_regime(
        &self,
        Parameters(args): Parameters<MacroRegimeArgs>,
    ) -> Result<String, String> {
        let report = self
            .service
            .macro_regime(args.refresh)
            .await
            .map_err(|e| e.to_string())?;
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())
    }

    #[tool(
        name = "sync_and_status",
        description = "Batch-refresh stale SQLite snapshots across the watchlist (or pass dry_run=true to inspect database path, cache hit counts, custom User-Agent configuration, and source health without network calls)."
    )]
    async fn sync_and_status(
        &self,
        Parameters(args): Parameters<SyncStatusArgs>,
    ) -> Result<String, String> {
        let status = self
            .service
            .sync_and_status(args.symbols, args.dry_run)
            .await
            .map_err(|e| e.to_string())?;
        serde_json::to_string_pretty(&status).map_err(|e| e.to_string())
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for CvcMcpServer {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::default();
        info.server_info = Implementation::new("crowd-vs-cash", env!("CARGO_PKG_VERSION"));
        info.capabilities = ServerCapabilities::builder().enable_tools().build();
        info.instructions = Some(
            "Crowd vs. Cash (cvc) contrarian data engine. Returns strictly factual empirical metrics (90d percentiles, SEC Form 4 open-market trades, FINRA short volume, Polymarket/Kalshi odds, and social/news snippets) with zero synthetic composite scores."
                .to_string(),
        );
        info
    }
}

pub async fn run_stdio_server(service: CvcService) -> anyhow::Result<()> {
    let server = CvcMcpServer::new(service);
    let running = server.serve(stdio()).await?;
    running.waiting().await?;
    Ok(())
}
