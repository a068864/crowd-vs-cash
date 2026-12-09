use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::stdio,
};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::service::{CvcService, MacroRegimeOptions, MacroSection};
use crate::stats::MacroDiffWindow;

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct AnalyzeTickerArgs {
    /// US stock ticker symbol (e.g. NVDA, TSLA, AAPL)
    pub symbol: String,
    /// Force bypass of SQLite TTL cache and re-fetch upstream sources (default: false)
    #[serde(default)]
    pub refresh: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct FundamentalForensicsArgs {
    /// US ticker symbol already tracked in the watchlist (e.g. NVDA, AAPL)
    pub symbol: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct GetTickerDiffArgs {
    /// US ticker symbol
    pub symbol: String,
    /// Baseline: last (default), 7d, 30d, or YYYY-MM-DD
    pub since: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct GetWatchlistDiffArgs {
    /// Baseline: last (default), 7d, 30d, or YYYY-MM-DD
    pub since: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct ScanWatchlistArgs {
    /// Sort criterion: `flag_count` (default), `wiki_pct_desc`, `news_vel_desc`, `short_pct_desc`, `insider_buys_desc`, `odds_move_desc`, `analyst_buy_desc`, `analyst_buy_asc`, `pe_asc`, `fcf_yield_desc`
    #[serde(default = "default_sort")]
    pub sort_by: String,
    /// Maximum number of watchlist rows to return (default: 25)
    #[serde(default = "default_scan_limit")]
    pub limit: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct SearchMarketsArgs {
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
pub(crate) struct LinkMarketArgs {
    /// Ticker symbol to attach the contract to (e.g. NVDA, AAPL)
    pub symbol: String,
    /// Polymarket CLOB `token_id/slug` or Kalshi market ticker (from `search_prediction_markets`)
    pub contract_id: String,
    /// Directional relation of a YES outcome to the ticker: bullish, bearish, or macro
    #[serde(default = "default_relation")]
    pub relation: String,
    /// Causal coupling basis: direct_settlement, macro_proxy (default), or narrative_only
    #[serde(default)]
    pub link_basis: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct ManageWatchlistArgs {
    /// Operation: add, update, remove, or list
    pub action: String,
    /// Ticker symbol (required for add, update, remove)
    pub symbol: Option<String>,
    /// Optional Wikipedia article slug override (e.g. "Nvidia", "`Apple_Inc`.")
    pub wiki_slug: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct MacroRegimeArgs {
    /// Force bypass of SQLite TTL cache (default: false)
    #[serde(default)]
    pub refresh: bool,
    /// Optional historical diff window comparing against local SQLite snapshots: "7d" or "30d"
    #[serde(default)]
    pub diff: Option<String>,
    /// Optional section filter: "odds", "cot", "fred", "news", or "flags"
    #[serde(default)]
    pub section: Option<String>,
    /// When true, return only the synthesis banner, extreme/divergence flags, optional diff, and catalysts
    #[serde(default)]
    pub compact: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct SyncStatusArgs {
    /// Optional symbols to refresh; new symbols are permanently added to the watchlist (defaults to existing watchlist)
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
pub(crate) struct CvcMcpServer {
    service: CvcService,
    tool_router: ToolRouter<Self>,
}

impl CvcMcpServer {
    pub(crate) fn new(service: CvcService) -> Self {
        Self {
            service,
            tool_router: Self::tool_router(),
        }
    }
}

#[doc(hidden)]
pub async fn invoke_analyze_ticker_json(
    service: CvcService,
    symbol: &str,
    refresh: bool,
) -> std::result::Result<String, String> {
    CvcMcpServer::new(service)
        .analyze_ticker(Parameters(AnalyzeTickerArgs {
            symbol: symbol.to_string(),
            refresh,
        }))
        .await
}

#[tool_router]
impl CvcMcpServer {
    #[tool(
        name = "analyze_ticker",
        description = "Return a compact `cvc.ticker_dossier` JSON for a US stock: data_completeness (deterministic confidence_cap, degraded/caveat roll-up, optional_enhancers_inactive), divergence_context (Marks-pillar flag partition), attention (Wikipedia, 90d news_velocity, ApeWisdom retail_chatter), narrative counts, issuer-verified Form 4 insiders, FINRA short_volume, prediction_markets, market_context (quote, valuation with ev_components/fcf_yield_basis/suppressed_multiples + 5y percentiles, analyst ratings, EPS revisions, earnings, SEC XBRL, 8-K/13D filings), fundamental_context (XBRL forensics, reverse-DCF expectations with _pct/_pp fields, capital allocation, filing text diffs, deterministic forensic_summary with value_trap_gate_active & archetype_tags), changes_since_last_scan, and final untrusted_text (H1..)."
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
        name = "get_fundamental_forensics",
        description = "Read-only (no network) fundamental forensics for a tracked ticker: XBRL accounting forensics (SBC-adjusted FCF, 5y dilution, Sloan accruals, Piotroski F-score, Beneish M-score, working-capital divergence, ROIC), reverse-DCF implied-growth sensitivity grid (with _pct/_pp fields) vs realized 5y FCF CAGR, capital deployment waterfall / buyback efficiency / refinancing stress with FRED credit spreads, issuer class from SEC SIC, YoY 10-K/DEF 14A section diffs + 8-K priority events, and deterministic forensic_summary (value_trap_gate_active, archetype_tags, suppressed_metrics, filing_diff_risk_keywords)."
    )]
    async fn get_fundamental_forensics(
        &self,
        Parameters(args): Parameters<FundamentalForensicsArgs>,
    ) -> Result<String, String> {
        let context = self
            .service
            .get_fundamental_forensics(&args.symbol)
            .await
            .map_err(|e| e.to_string())?;
        serde_json::to_string(&context).map_err(|e| e.to_string())
    }

    #[tool(
        name = "get_ticker_diff",
        description = "Compare a ticker's latest stored daily snapshot with the prior trading day or a 7d/30d/explicit-date baseline; read-only, no network I/O."
    )]
    async fn get_ticker_diff(
        &self,
        Parameters(args): Parameters<GetTickerDiffArgs>,
    ) -> Result<String, String> {
        let report = self
            .service
            .get_ticker_diff(&args.symbol, args.since.as_deref())
            .await
            .map_err(|e| e.to_string())?;
        serde_json::to_string(&report).map_err(|e| e.to_string())
    }

    #[tool(
        name = "get_watchlist_diff",
        description = "Return compact stored-snapshot diffs for every watchlist ticker; read-only, no network I/O."
    )]
    async fn get_watchlist_diff(
        &self,
        Parameters(args): Parameters<GetWatchlistDiffArgs>,
    ) -> Result<String, String> {
        let reports = self
            .service
            .get_watchlist_diff(args.since.as_deref())
            .await
            .map_err(|e| e.to_string())?;
        serde_json::to_string(&reports).map_err(|e| e.to_string())
    }

    #[tool(
        name = "scan_watchlist",
        description = "Scan cached watchlist tickers and return ranked rows with empirical flags, guarded 90d Wikipedia/FINRA/news_velocity percentiles (0..100), ApeWisdom rank, 90d Form 4 buy/sell USD totals, analyst buy %, P/E, FCF yield %, and 7d prediction-market shifts (pp)."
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
        serde_json::to_string(&rows).map_err(|e| e.to_string())
    }

    #[tool(
        name = "search_prediction_markets",
        description = "Search live Polymarket Gamma and Kalshi prediction markets by ticker, keyword, or Kalshi series prefix (e.g. NVDA, recession, KXFED). Ticker queries automatically expand via SEC company name and recurring catalyst keywords extracted from recent headlines."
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
        serde_json::to_string(&serde_json::json!({
            "query": args.query,
            "markets": markets,
            "source_errors": source_errors,
        }))
        .map_err(|e| e.to_string())
    }

    #[tool(
        name = "link_prediction_market",
        description = "Bind a Polymarket or Kalshi contract to a tracked ticker by contract_id (venue and title are resolved automatically) with a causal LinkBasis (direct_settlement, macro_proxy, narrative_only) and capture an initial probability snapshot."
    )]
    async fn link_prediction_market(
        &self,
        Parameters(args): Parameters<LinkMarketArgs>,
    ) -> Result<String, String> {
        let basis = match args.link_basis.as_deref() {
            Some(raw) => crate::db::repo::LinkBasis::parse_cli(raw).ok_or_else(|| {
                format!(
                    "unsupported link_basis '{raw}'; expected direct_settlement, macro_proxy, or narrative_only"
                )
            })?,
            None => crate::db::repo::LinkBasis::MacroProxy,
        };
        let (link, snapshot, source_errors) = self
            .service
            .link_prediction_market_with_basis(
                &args.symbol,
                &args.contract_id,
                &args.relation,
                basis,
            )
            .await
            .map_err(|e| e.to_string())?;
        serde_json::to_string(&serde_json::json!({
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
                serde_json::to_string(&list).map_err(|e| e.to_string())
            }
            "add" | "update" => {
                let sym = args
                    .symbol
                    .as_deref()
                    .ok_or_else(|| "symbol is required for add/update".to_string())?;
                let rec = self
                    .service
                    .add_or_update_ticker(sym, args.wiki_slug)
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::to_string(&rec).map_err(|e| e.to_string())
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
                let normalized_sym =
                    crate::service::normalize_symbol(sym).map_err(|e| e.to_string())?;
                serde_json::to_string(&serde_json::json!({
                    "symbol": normalized_sym,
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
        description = "Fetch the US macro divergence & regime dashboard: data_completeness (deterministic confidence_cap, missing/stale core series, view_filtered), macro_diagnostics (Sahm supply-vs-demand labor_decomposition, 4-stage causal transmission_chain, UST COT basis-trade caveats, expired contract flags), auto-generated factual synthesis banner & extreme/divergence flags; normalized implied Fed rate path (Cut/Hold/Hike) and cross-venue Kalshi/Polymarket spreads; CFTC COT positioning (Legacy + TFF/Disaggregated) with Copper/Gold; FRED + derived series with absolute historical level_band (Net Liquidity, HY-IG, SOFR-IORB bps, Sahm Rule, Spot VIX, VIX/VIX3M, Yield Curve states) plus daily Treasury TGA & debt; deduplicated macro headlines with 30d velocity; optional 7d/30d diff, section/compact filtering, and upcoming catalyst calendar."
    )]
    async fn macro_regime(
        &self,
        Parameters(args): Parameters<MacroRegimeArgs>,
    ) -> Result<String, String> {
        let diff = match args.diff.as_deref() {
            Some(raw) => Some(
                MacroDiffWindow::parse(raw)
                    .ok_or_else(|| format!("unsupported diff '{raw}'; expected '7d' or '30d'"))?,
            ),
            None => None,
        };
        let section = match args.section.as_deref() {
            Some(raw) => Some(MacroSection::parse(raw).ok_or_else(|| {
                format!("unsupported section '{raw}'; expected odds, cot, fred, news, or flags")
            })?),
            None => None,
        };
        let report = self
            .service
            .macro_regime_with_options(MacroRegimeOptions {
                force_refresh: args.refresh,
                diff,
                section,
                compact: args.compact,
            })
            .await
            .map_err(|e| e.to_string())?;
        serde_json::to_string(&report).map_err(|e| e.to_string())
    }

    #[tool(
        name = "sync_and_status",
        description = "Batch-refresh stale SQLite snapshots across the watchlist. Explicit new symbols are permanently added to the watchlist. Pass dry_run=true to inspect the database filename, cache hit counts, custom User-Agent configuration, and source health without network calls or watchlist changes."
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
        serde_json::to_string(&status).map_err(|e| e.to_string())
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for CvcMcpServer {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::default();
        info.server_info = Implementation::new("crowd-vs-cash", env!("CARGO_PKG_VERSION"));
        info.capabilities = ServerCapabilities::builder().enable_tools().build();
        info.instructions = Some(
            "Crowd vs. Cash (cvc) contrarian data engine. Returns strictly factual empirical metrics (attention/news velocity, ApeWisdom chatter, Form 4 insiders, FINRA short volume, valuation/XBRL/consensus, CFTC COT, Polymarket/Kalshi odds, and untrusted text) with zero synthetic scores."
                .to_string(),
        );
        info
    }
}

pub async fn run_stdio_server(service: CvcService) -> crate::error::Result<()> {
    let server = CvcMcpServer::new(service);
    let running = server
        .serve(stdio())
        .await
        .map_err(|e| crate::error::CvcError::Mcp(e.to_string()))?;
    running
        .waiting()
        .await
        .map_err(|e| crate::error::CvcError::Mcp(e.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::AppConfig, db::Db, sources::SourceClients};

    #[test]
    fn tool_schemas_serialize_with_expected_names_and_required_arguments() {
        let tools = CvcMcpServer::tool_router().list_all();
        let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_ref()).collect();
        assert_eq!(
            names,
            [
                "analyze_ticker",
                "get_fundamental_forensics",
                "get_ticker_diff",
                "get_watchlist_diff",
                "link_prediction_market",
                "macro_regime",
                "manage_watchlist",
                "scan_watchlist",
                "search_prediction_markets",
                "sync_and_status",
            ]
        );

        let serialized = serde_json::to_value(&tools).unwrap();
        let analyze = serialized
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "analyze_ticker")
            .unwrap();
        assert_eq!(analyze["inputSchema"]["type"], "object");
        assert_eq!(
            analyze["inputSchema"]["required"],
            serde_json::json!(["symbol"])
        );
        assert!(analyze["inputSchema"]["properties"]["refresh"].is_object());

        let ticker_diff = serialized
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "get_ticker_diff")
            .unwrap();
        assert_eq!(
            ticker_diff["inputSchema"]["required"],
            serde_json::json!(["symbol"])
        );
        assert!(ticker_diff["inputSchema"]["properties"]["since"].is_object());
        let watchlist_diff = serialized
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "get_watchlist_diff")
            .unwrap();
        assert!(watchlist_diff["inputSchema"]["properties"]["since"].is_object());
    }

    #[tokio::test]
    async fn manage_watchlist_dispatch_returns_json_and_rejects_unknown_actions() {
        let db = Db::open_in_memory().await.unwrap();
        let config = AppConfig::default();
        let clients = SourceClients::new(&config).unwrap();
        let server = CvcMcpServer::new(CvcService::from_parts(config, db, clients));

        let listed = server
            .manage_watchlist(Parameters(ManageWatchlistArgs {
                action: "list".into(),
                symbol: None,
                wiki_slug: None,
            }))
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&listed).unwrap(),
            serde_json::json!([])
        );

        let error = server
            .manage_watchlist(Parameters(ManageWatchlistArgs {
                action: "invalid".into(),
                symbol: None,
                wiki_slug: None,
            }))
            .await
            .unwrap_err();
        assert!(error.contains("unknown action 'invalid'"));

        // Missing symbol validation for add and remove
        let add_err = server
            .manage_watchlist(Parameters(ManageWatchlistArgs {
                action: "add".into(),
                symbol: None,
                wiki_slug: None,
            }))
            .await
            .unwrap_err();
        assert!(add_err.contains("symbol is required"));

        let remove_res = server
            .manage_watchlist(Parameters(ManageWatchlistArgs {
                action: "remove".into(),
                symbol: Some("nvda".into()),
                wiki_slug: None,
            }))
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&remove_res).unwrap(),
            serde_json::json!({ "symbol": "NVDA", "removed": false })
        );

        // scan_watchlist empty + invalid sort_by
        let scan_empty = server
            .scan_watchlist(Parameters(ScanWatchlistArgs {
                sort_by: "flag_count".into(),
                limit: 10,
            }))
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&scan_empty).unwrap(),
            serde_json::json!([])
        );
        let sort_err = server
            .scan_watchlist(Parameters(ScanWatchlistArgs {
                sort_by: "bogus".into(),
                limit: 10,
            }))
            .await
            .unwrap_err();
        assert!(sort_err.contains("unsupported sort_by"));

        // link_prediction_market validation errors (no network hit)
        let bad_id = server
            .link_prediction_market(Parameters(LinkMarketArgs {
                symbol: "NVDA".into(),
                contract_id: "bad id!".into(),
                relation: "bullish".into(),
                link_basis: None,
            }))
            .await
            .unwrap_err();
        assert!(bad_id.contains("contract_id"));

        let bad_rel = server
            .link_prediction_market(Parameters(LinkMarketArgs {
                symbol: "NVDA".into(),
                contract_id: "KX1".into(),
                relation: "neutral".into(),
                link_basis: None,
            }))
            .await
            .unwrap_err();
        assert!(bad_rel.contains("unsupported relation"));

        // sync_and_status dry_run returns valid JSON without network calls
        let status_json = server
            .sync_and_status(Parameters(SyncStatusArgs {
                symbols: None,
                dry_run: true,
            }))
            .await
            .unwrap();
        let status_val: serde_json::Value = serde_json::from_str(&status_json).unwrap();
        assert_eq!(status_val["tracked_tickers"], 0);
        assert_eq!(status_val["synced_symbols"], serde_json::json!([]));

        // macro_regime validation rejects invalid diff and section before network work
        let bad_diff = server
            .macro_regime(Parameters(MacroRegimeArgs {
                refresh: false,
                diff: Some("14d".into()),
                section: None,
                compact: false,
            }))
            .await
            .unwrap_err();
        assert!(bad_diff.contains("unsupported diff"));

        let bad_section = server
            .macro_regime(Parameters(MacroRegimeArgs {
                refresh: false,
                diff: None,
                section: Some("invalid".into()),
                compact: false,
            }))
            .await
            .unwrap_err();
        assert!(bad_section.contains("unsupported section"));

        // manage_watchlist remove normalizes whitespace and leading '$' in its JSON echo
        let removed_json = server
            .manage_watchlist(Parameters(ManageWatchlistArgs {
                action: "remove".into(),
                symbol: Some(" $aapl ".into()),
                wiki_slug: None,
            }))
            .await
            .unwrap();
        let removed_val: serde_json::Value = serde_json::from_str(&removed_json).unwrap();
        assert_eq!(removed_val["symbol"], "AAPL");
        assert_eq!(removed_val["removed"], false);
    }
}
