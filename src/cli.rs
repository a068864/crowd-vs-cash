use std::io::{self, IsTerminal, Write as _};
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

use crate::cli_output as output;
use crate::cli_style::Theme;
use crate::error::CvcError;
use crate::service::{
    CvcService, MacroRegimeOptions, MacroRegimeReport, MacroSection, MarketSearchOptions,
    TickerDossier, validate_snapshot_since,
};
use crate::stats::{MacroDiffWindow, MetricStatus};

const SORT_FIELDS: &[&str] = &[
    "flag_count",
    "wiki_pct_desc",
    "news_vel_desc",
    "short_pct_desc",
    "insider_buys_desc",
    "odds_move_desc",
    "analyst_buy_desc",
    "analyst_buy_asc",
    "pe_asc",
    "fcf_yield_desc",
];

#[derive(Debug, Parser)]
#[command(
    name = "cvc",
    version,
    arg_required_else_help = true,
    about = "Compare market attention with real-money positioning for US stocks",
    after_help = "Get started:\n  cvc watch add <SYMBOL>\n  cvc sync <SYMBOL>\n  cvc analyze <SYMBOL>\n\nEveryday commands:\n  watch add/list/remove   Manage your local watchlist\n  sync                    Update cached watchlist data\n  scan                    Compare cached watchlist signals\n  analyze                 Inspect one company\n  search-markets          Find prediction markets\n  macro                   Review US macro positioning\n\nUse --json on research commands for machine-readable output.\nRun cvc <COMMAND> --help for arguments and examples.\n\nSet NO_COLOR=1 to disable colored output."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

impl Cli {
    /// Validate values before opening the database or making network requests.
    pub fn validate(&self) -> crate::error::Result<()> {
        match &self.command {
            Commands::Scan {
                sort_by,
                limit,
                diff,
                since,
                ..
            } => {
                let sort_by = normalize_sort(sort_by);
                if !SORT_FIELDS.contains(&sort_by.as_str()) {
                    return Err(CvcError::InvalidArg(format!(
                        "Unsupported sort field '{sort_by}'. Choose: {}",
                        SORT_FIELDS.join(", ")
                    )));
                }
                validate_limit("scan", *limit, 100)?;
                if *diff {
                    validate_snapshot_since(Some(since))?;
                }
            }
            Commands::Diff { since, .. } => {
                validate_snapshot_since(Some(since))?;
            }
            Commands::Briefing { format, .. } => {
                if !matches!(
                    format.trim().to_ascii_lowercase().as_str(),
                    "html" | "markdown" | "md"
                ) {
                    return Err(CvcError::InvalidArg(format!(
                        "Unsupported briefing format '{format}'. Choose html or markdown."
                    )));
                }
            }
            Commands::SearchMarkets {
                query,
                venue,
                limit,
                sort,
                max_per_event,
                extreme,
                min_move_24h,
                min_volume,
                min_volume_24h,
                max_spread,
                ..
            } => {
                if query.trim().is_empty() {
                    return Err(CvcError::InvalidArg(
                        "Empty search query. Enter a ticker, company, or topic.".to_string(),
                    ));
                }
                if !matches!(
                    venue.trim().to_lowercase().as_str(),
                    "all" | "polymarket" | "kalshi"
                ) {
                    return Err(CvcError::InvalidArg(format!(
                        "Unsupported venue '{venue}'. Choose all, polymarket, or kalshi."
                    )));
                }
                validate_limit("search-markets", *limit, 30)?;
                if !matches!(
                    sort.trim().to_lowercase().as_str(),
                    "volume" | "volume-24h" | "price-change-24h" | "close-time"
                ) {
                    return Err(CvcError::InvalidArg(format!(
                        "Unsupported market sort '{sort}'. Choose volume, volume-24h, price-change-24h, or close-time."
                    )));
                }
                if *max_per_event == 0 {
                    return Err(CvcError::InvalidArg(
                        "--max-per-event must be at least 1".to_string(),
                    ));
                }
                for (name, value) in [
                    ("--extreme", *extreme),
                    ("--min-move-24h", *min_move_24h),
                    ("--min-volume", *min_volume),
                    ("--min-volume-24h", *min_volume_24h),
                    ("--max-spread", *max_spread),
                ] {
                    if let Some(value) = value
                        && (!value.is_finite() || value < 0.0)
                    {
                        return Err(CvcError::InvalidArg(format!(
                            "{name} must be a finite, nonnegative number"
                        )));
                    }
                }
                if extreme.is_some_and(|value| value > 0.5) {
                    return Err(CvcError::InvalidArg(
                        "--extreme must be between 0 and 0.5".to_string(),
                    ));
                }
                if max_spread.is_some_and(|value| value > 1.0) {
                    return Err(CvcError::InvalidArg(
                        "--max-spread must be between 0 and 1".to_string(),
                    ));
                }
            }
            Commands::Link { relation, .. } => {
                if !matches!(
                    relation.trim().to_lowercase().as_str(),
                    "bullish" | "bearish" | "macro"
                ) {
                    return Err(CvcError::InvalidArg(format!(
                        "Unsupported relation '{relation}'. Choose bullish, bearish, or macro."
                    )));
                }
            }
            Commands::Macro { diff, section, .. } => {
                if let Some(raw_diff) = diff.as_deref()
                    && MacroDiffWindow::parse(raw_diff).is_none()
                {
                    return Err(CvcError::InvalidArg(format!(
                        "Unsupported --diff window '{raw_diff}'. Choose 7d or 30d."
                    )));
                }
                if let Some(raw_section) = section.as_deref()
                    && MacroSection::parse(raw_section).is_none()
                {
                    return Err(CvcError::InvalidArg(format!(
                        "Unsupported --section '{raw_section}'. Choose odds, cot, fred, news, or flags."
                    )));
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn validate_limit(command: &str, limit: usize, max: usize) -> crate::error::Result<()> {
    if !(1..=max).contains(&limit) {
        return Err(CvcError::InvalidArg(format!(
            "Invalid --limit {limit} for {command}. Choose a value from 1 to {max}."
        )));
    }
    Ok(())
}

fn normalize_sort(sort_by: &str) -> String {
    if sort_by.eq_ignore_ascii_case("flag-count") {
        "flag_count".to_string()
    } else {
        sort_by.to_lowercase()
    }
}

/// One-line fetch notice on stderr so TTY users know why output is delayed;
/// piped and JSON output stay clean.
fn notify_fetch(theme: &Theme, message: &str) {
    if theme.is_tty() {
        let mut stderr = io::stderr().lock();
        let _ = writeln!(stderr, "{}", theme.muted(message));
    }
}

fn is_broken_pipe(err: &io::Error) -> bool {
    if err.kind() == io::ErrorKind::BrokenPipe {
        return true;
    }
    #[cfg(windows)]
    if matches!(err.raw_os_error(), Some(109 | 232)) {
        return true;
    }
    false
}

fn map_stdout_error(err: io::Error) -> CvcError {
    if is_broken_pipe(&err) {
        CvcError::BrokenPipe
    } else {
        CvcError::Io(err)
    }
}

fn write_stdout(text: &str) -> crate::error::Result<()> {
    let mut stdout = io::stdout().lock();
    stdout
        .write_all(text.as_bytes())
        .map_err(map_stdout_error)?;
    stdout.flush().map_err(map_stdout_error)
}

fn write_stdout_line(text: &str) -> crate::error::Result<()> {
    let mut stdout = io::stdout().lock();
    stdout
        .write_all(text.as_bytes())
        .map_err(map_stdout_error)?;
    stdout.write_all(b"\n").map_err(map_stdout_error)?;
    stdout.flush().map_err(map_stdout_error)
}

#[derive(Debug, Clone, Copy, Default, Args)]
pub struct UrlOutputArgs {
    /// Include source URLs in human-readable output
    #[arg(long, overrides_with = "no_urls")]
    pub urls: bool,
    /// Omit source URLs from human-readable output (default)
    #[arg(long, overrides_with = "urls")]
    pub no_urls: bool,
}

impl UrlOutputArgs {
    #[must_use]
    pub fn show_urls(self) -> bool {
        self.urls && !self.no_urls
    }
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Advanced: connect cvc to an AI assistant using MCP over stdio
    #[command(
        after_help = "Standard output is reserved for JSON-RPC messages. Logs use stderr.\nSee README.md for assistant setup instructions."
    )]
    Mcp,

    /// Fetch and display a factual contrarian dossier for a US stock
    #[command(
        after_help = "Confirmed new symbols are cached locally without changing your watchlist; unconfirmed symbols are rejected.\n\nExample:\n  cvc analyze <SYMBOL>\n  cvc analyze <SYMBOL> --refresh\n  cvc analyze <SYMBOL> --urls\n  cvc analyze <SYMBOL> --json"
    )]
    Analyze {
        /// US ticker symbol, such as NVDA, TSLA, or AAPL
        symbol: String,
        /// Bypass cached data and refresh upstream sources
        #[arg(long)]
        refresh: bool,
        #[command(flatten)]
        url_output: UrlOutputArgs,
        /// Print the unchanged structured dossier for scripts
        #[arg(long)]
        json: bool,
    },

    /// Rank cached watchlist companies by an empirical metric
    #[command(
        after_help = "Sort fields:\n  flag_count (default; alias: flag-count)\n  wiki_pct_desc, news_vel_desc, short_pct_desc\n  insider_buys_desc, odds_move_desc\n  analyst_buy_desc, analyst_buy_asc, pe_asc, fcf_yield_desc\n\nExample:\n  cvc scan --sort-by <FIELD> --limit <N>"
    )]
    Scan {
        /// Sort field; see the list below
        #[arg(long, default_value = "flag_count", value_name = "FIELD")]
        sort_by: String,
        /// Maximum rows to show (1-100)
        #[arg(long, default_value_t = 25, value_name = "N")]
        limit: usize,
        /// Print structured rows for scripts
        #[arg(long)]
        json: bool,
        /// Print stored snapshot changes before the scan table
        #[arg(long)]
        diff: bool,
        /// Baseline for --diff: last, 7d, 30d, or YYYY-MM-DD
        #[arg(long, default_value = "last", requires = "diff")]
        since: String,
    },

    /// Compare the latest stored snapshot with a prior trading day or lookback baseline
    Diff {
        /// US ticker symbol, such as NVDA
        symbol: String,
        /// Baseline for the comparison: last, 7d, 30d, or YYYY-MM-DD
        #[arg(long, default_value = "last")]
        since: String,
        #[arg(long)]
        json: bool,
    },

    /// Search live Polymarket and Kalshi markets
    #[command(
        after_help = "Examples:\n  cvc search-markets \"<QUERY>\"\n  cvc search-markets <SYMBOL> --venue <VENUE> --limit <N>\n  cvc search-markets \"<QUERY>\" --sort <FIELD> --min-volume-24h <AMOUNT> --max-spread <PROBABILITY>"
    )]
    SearchMarkets {
        /// Ticker, company, topic, or Kalshi series prefix
        query: String,
        /// Venue filter: all, polymarket, or kalshi
        #[arg(long, default_value = "all", value_name = "VENUE")]
        venue: String,
        /// Maximum matches to show (1-30)
        #[arg(long, default_value_t = 10, value_name = "N")]
        limit: usize,
        /// Sort: volume, volume-24h, price-change-24h, or close-time
        #[arg(long, default_value = "volume", value_name = "FIELD")]
        sort: String,
        /// Maximum contracts to show from each event
        #[arg(long, default_value_t = 1, value_name = "N")]
        max_per_event: usize,
        /// Only probabilities within this distance of 0 or 1 (0-0.5)
        #[arg(long, value_name = "PROBABILITY")]
        extreme: Option<f64>,
        /// Minimum absolute 24-hour probability move (for example 0.05)
        #[arg(long, value_name = "PROBABILITY")]
        min_move_24h: Option<f64>,
        /// Maximum days until the contract closes
        #[arg(long, value_name = "DAYS")]
        max_days: Option<u32>,
        /// Minimum lifetime volume
        #[arg(long, value_name = "AMOUNT")]
        min_volume: Option<f64>,
        /// Minimum 24-hour volume
        #[arg(long, value_name = "AMOUNT")]
        min_volume_24h: Option<f64>,
        /// Maximum YES bid/ask spread (for example 0.05)
        #[arg(long, value_name = "PROBABILITY")]
        max_spread: Option<f64>,
        /// Bypass cached search responses
        #[arg(long)]
        no_cache: bool,
        #[command(flatten)]
        url_output: UrlOutputArgs,
        /// Print structured markets and `source_errors` for scripts
        #[arg(long)]
        json: bool,
    },

    /// Link a Polymarket or Kalshi contract to a ticker
    #[command(
        after_help = "Example:\n  cvc link <SYMBOL> <CONTRACT_ID> --relation <RELATION>\n\nRedirected output remains JSON for compatibility; use --json to request it explicitly."
    )]
    Link {
        /// US ticker symbol to associate with the market
        symbol: String,
        /// Contract ID from cvc search-markets
        contract_id: String,
        /// YES-outcome relation to the ticker: bullish, bearish, or macro
        #[arg(long, default_value = "macro", value_name = "RELATION")]
        relation: String,
        /// Causal coupling basis: direct_settlement, macro_proxy, or narrative_only
        #[arg(long, default_value = "macro_proxy", value_name = "BASIS")]
        basis: String,
        /// Print structured link, `initial_snapshot`, and `source_errors`
        #[arg(long)]
        json: bool,
    },

    /// Remove a previously linked prediction-market contract from a ticker
    #[command(
        after_help = "Example:\n  cvc unlink <SYMBOL> <CONTRACT_ID>\n\nRedirected output remains JSON for compatibility; use --json to request it explicitly."
    )]
    Unlink {
        /// US ticker symbol the contract is linked to
        symbol: String,
        /// Contract ID from cvc search-markets
        contract_id: String,
        /// Print structured unlink result
        #[arg(long)]
        json: bool,
    },

    /// Manage the local watchlist
    Watch {
        #[command(subcommand)]
        action: WatchAction,
    },

    /// Display macro prediction markets, CFTC positioning, FRED indicators, and regime synthesis
    Macro {
        /// Bypass cached data and refresh upstream sources
        #[arg(long)]
        refresh: bool,
        /// Compare against a prior local snapshot: 7d or 30d
        #[arg(long, value_name = "WINDOW")]
        diff: Option<String>,
        /// Filter output to a single section: odds, cot, fred, news, or flags
        #[arg(long, value_name = "SECTION")]
        section: Option<String>,
        /// Render only the Regime/Divergence Banner, extreme flags, optional diff, and catalysts
        #[arg(long)]
        compact: bool,
        #[command(flatten)]
        url_output: UrlOutputArgs,
        /// Print the unchanged structured macro report
        #[arg(long)]
        json: bool,
    },

    /// Update watchlist or specific ticker caches using normal cache expiry
    #[command(
        after_help = "Examples:\n  cvc sync                 Update the existing watchlist\n  cvc sync <SYMBOL>...     Cache or update specific companies without altering your watchlist\n\nThis respects cache TTLs. Use analyze --refresh or macro --refresh to bypass them."
    )]
    Sync {
        /// Optional ticker symbols; defaults to the existing watchlist
        symbols: Vec<String>,
        /// Print the unchanged structured sync report
        #[arg(long)]
        json: bool,
    },

    /// Show local storage, cache statistics, and source configuration offline
    Status {
        /// Print the unchanged structured status report
        #[arg(long)]
        json: bool,
    },

    /// Generate a self-contained HTML or Markdown watchlist briefing with filing redlines
    Briefing {
        /// Output format: html (default) or markdown
        #[arg(long, default_value = "html", value_name = "FORMAT")]
        format: String,
        /// Optional file path to write the rendered briefing to instead of stdout
        #[arg(long, value_name = "PATH")]
        output: Option<PathBuf>,
        /// Refresh watchlist caches before generating the briefing
        #[arg(long)]
        refresh: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum WatchAction {
    /// Add a company or refresh its company identifiers
    Add {
        /// US ticker symbol, such as NVDA
        symbol: String,
        /// Optional Wikipedia article slug, such as Nvidia or `Apple_Inc`.
        #[arg(long, value_name = "SLUG")]
        wiki_slug: Option<String>,
        /// Print the unchanged structured ticker record (JSON is forced when stdout is redirected)
        #[arg(long)]
        json: bool,
    },
    /// Remove a ticker from your watchlist while preserving its cached local history
    Remove {
        /// US ticker symbol to remove
        symbol: String,
        /// Skip the interactive confirmation
        #[arg(long)]
        yes: bool,
        /// Print the unchanged structured removal result without prompting
        /// (when stdout is redirected without --json, JSON is still emitted and removal requires --yes)
        #[arg(long)]
        json: bool,
    },
    /// Show all companies on the watchlist
    List {
        /// Print structured ticker records for scripts
        #[arg(long)]
        json: bool,
    },
}

pub async fn run_cli(cli: Cli, service: CvcService) -> crate::error::Result<()> {
    cli.validate()?;
    let theme = Theme::detect();
    match cli.command {
        Commands::Mcp => crate::mcp::run_stdio_server(service).await,
        Commands::Analyze {
            symbol,
            refresh,
            url_output,
            json,
        } => {
            if refresh {
                notify_fetch(
                    &theme,
                    &format!(
                        "Fetching upstream data for {symbol} — slow sources can take a minute."
                    ),
                );
            }
            let d = Box::pin(service.analyze_ticker(&symbol, refresh)).await?;
            if json {
                write_stdout_line(&serde_json::to_string_pretty(&d)?)?;
            } else {
                let freshness = service.ticker_cache_freshness(&symbol).await.ok();
                write_stdout(&output::render_dossier_with_freshness(
                    &d,
                    url_output.show_urls(),
                    freshness.as_ref(),
                    &theme,
                ))?;
            }
            if is_total_dossier_failure(&d) {
                return Err(CvcError::TotalSourceFailure {
                    command: "analyze",
                    warning_count: d.source_errors.len().max(d.degraded_sources.len()),
                });
            }
            Ok(())
        }
        Commands::Scan {
            sort_by,
            limit,
            json,
            diff,
            since,
        } => {
            let sort_by = normalize_sort(&sort_by);
            let rows = service.scan_watchlist(&sort_by, limit).await?;
            let diff_reports = if diff {
                Some(service.get_watchlist_diff(Some(&since)).await?)
            } else {
                None
            };
            if json {
                if let Some(reports) = diff_reports {
                    write_stdout_line(&serde_json::to_string_pretty(&serde_json::json!({
                        "scan": rows,
                        "diff": reports,
                    }))?)?;
                } else {
                    write_stdout_line(&serde_json::to_string_pretty(&rows)?)?;
                }
            } else {
                if let Some(reports) = &diff_reports {
                    let titles = service
                        .get_watchlist_market_titles()
                        .await
                        .unwrap_or_default();
                    write_stdout(&output::render_watchlist_diff(reports, &theme, &titles))?;
                }
                let freshness = service.watchlist_cache_freshness().await.ok();
                write_stdout(&output::render_scan_with_freshness(
                    &rows,
                    &sort_by,
                    freshness.as_ref(),
                    &theme,
                ))?;
            }
            Ok(())
        }
        Commands::Diff {
            symbol,
            since,
            json,
        } => {
            let report = service.get_ticker_diff(&symbol, Some(&since)).await?;
            if json {
                write_stdout_line(&serde_json::to_string_pretty(&report)?)?;
            } else {
                let titles = service.get_market_titles(&symbol).await?;
                write_stdout(&output::render_snapshot_diff_report(
                    &report, &theme, &titles,
                ))?;
            }
            Ok(())
        }
        Commands::SearchMarkets {
            query,
            venue,
            limit,
            sort,
            max_per_event,
            extreme,
            min_move_24h,
            max_days,
            min_volume,
            min_volume_24h,
            max_spread,
            no_cache,
            url_output,
            json,
        } => {
            let options = MarketSearchOptions {
                sort: sort.to_lowercase(),
                max_per_event,
                extreme,
                min_move_24h,
                max_days,
                min_volume,
                min_volume_24h,
                max_spread,
                no_cache,
            };
            let (markets, errors) = service
                .search_prediction_markets_with_options(&query, &venue, limit, options)
                .await?;
            if json {
                write_stdout_line(&serde_json::to_string_pretty(&serde_json::json!({
                    "markets": markets,
                    "source_errors": errors
                }))?)?;
            } else {
                write_stdout(&output::render_markets(
                    &query,
                    &markets,
                    &errors,
                    url_output.show_urls(),
                    &theme,
                ))?;
            }
            Ok(())
        }
        Commands::Link {
            symbol,
            contract_id,
            relation,
            basis,
            json,
        } => {
            let link_basis = crate::db::repo::LinkBasis::parse_cli(&basis).ok_or_else(|| {
                CvcError::InvalidArg(format!(
                    "unsupported link_basis '{basis}'; expected direct_settlement, macro_proxy, or narrative_only"
                ))
            })?;
            let (link, snap, errors) = service
                .link_prediction_market_with_basis(&symbol, &contract_id, &relation, link_basis)
                .await?;
            if json || !io::stdout().is_terminal() {
                write_stdout_line(&serde_json::to_string_pretty(&serde_json::json!({
                    "link": link,
                    "initial_snapshot": snap,
                    "source_errors": errors
                }))?)?;
            } else {
                write_stdout(&output::render_link(&link, snap.as_ref(), &errors, &theme))?;
            }
            Ok(())
        }
        Commands::Unlink {
            symbol,
            contract_id,
            json,
        } => {
            let normalized_symbol = crate::service::normalize_symbol(&symbol)?;
            let removed = service
                .unlink_prediction_market(&normalized_symbol, &contract_id)
                .await?;
            let Some(removed_link) = removed else {
                return Err(CvcError::NotFound(format!(
                    "No active link matches {normalized_symbol} / {contract_id}."
                )));
            };
            if json || !io::stdout().is_terminal() {
                write_stdout_line(&serde_json::to_string_pretty(&serde_json::json!({
                    "unlinked": removed_link,
                }))?)?;
            } else {
                write_stdout(&output::render_unlink(Some(&removed_link), &theme))?;
            }
            Ok(())
        }
        Commands::Watch { action } => match action {
            WatchAction::Add {
                symbol,
                wiki_slug,
                json,
            } => {
                let rec = service.add_or_update_ticker(&symbol, wiki_slug).await?;
                if json || !io::stdout().is_terminal() {
                    write_stdout_line(&serde_json::to_string_pretty(&rec)?)?;
                } else {
                    write_stdout(&output::render_watch_added(&rec, &theme))?;
                }
                Ok(())
            }
            WatchAction::Remove { symbol, yes, json } => {
                let normalized_symbol = crate::service::normalize_symbol(&symbol)?;
                if !service
                    .db
                    .get_ticker(&normalized_symbol)
                    .await?
                    .is_some_and(|t| t.is_watched())
                {
                    return Err(CvcError::NotFound(format!(
                        "{normalized_symbol} is not on your watchlist; nothing was removed."
                    )));
                }
                let is_tty = io::stdin().is_terminal() && io::stdout().is_terminal();
                if !is_tty && !yes && !json {
                    return Err(CvcError::InvalidArg(
                        "cannot confirm ticker removal outside an interactive terminal; re-run with --yes to confirm".into(),
                    ));
                }
                if is_tty && !json && !yes && !confirm_remove(&normalized_symbol)? {
                    write_stdout_line("Removal cancelled. No local data was changed.")?;
                    return Ok(());
                }
                let removed = service.remove_ticker(&normalized_symbol).await?;
                if json || !io::stdout().is_terminal() {
                    write_stdout_line(&serde_json::to_string_pretty(&serde_json::json!({
                        "symbol": normalized_symbol,
                        "removed": removed
                    }))?)?;
                } else {
                    write_stdout(&output::render_watch_removed(
                        &normalized_symbol,
                        removed,
                        &theme,
                    ))?;
                }
                Ok(())
            }
            WatchAction::List { json } => {
                let list = service.list_watchlist().await?;
                if json {
                    write_stdout_line(&serde_json::to_string_pretty(&list)?)?;
                } else {
                    write_stdout(&output::render_watchlist(&list, &theme))?;
                }
                Ok(())
            }
        },
        Commands::Macro {
            refresh,
            diff,
            section,
            compact,
            url_output,
            json,
        } => {
            if refresh {
                notify_fetch(
                    &theme,
                    "Fetching upstream macro data — slow sources can take a minute.",
                );
            }
            let diff_window = diff.as_deref().and_then(MacroDiffWindow::parse);
            let parsed_section = section.as_deref().and_then(MacroSection::parse);
            let r = service
                .macro_regime_with_options(MacroRegimeOptions {
                    force_refresh: refresh,
                    diff: diff_window,
                    section: parsed_section,
                    compact,
                })
                .await?;
            if json {
                write_stdout_line(&serde_json::to_string_pretty(&r)?)?;
            } else {
                write_stdout(&output::render_macro_with_options(
                    &r,
                    url_output.show_urls(),
                    parsed_section,
                    compact,
                    &theme,
                ))?;
            }
            if is_total_macro_failure(&r) {
                return Err(CvcError::TotalSourceFailure {
                    command: "macro",
                    warning_count: r
                        .source_errors
                        .len()
                        .max(r.data_completeness.degraded_feeds.len()),
                });
            }
            Ok(())
        }
        Commands::Sync { symbols, json } => {
            notify_fetch(
                &theme,
                "Updating watchlist caches — slow sources can take a minute.",
            );
            let r = service
                .sync_and_status(
                    if symbols.is_empty() {
                        None
                    } else {
                        Some(symbols)
                    },
                    false,
                )
                .await?;
            if json {
                write_stdout_line(&serde_json::to_string_pretty(&r)?)?;
            } else {
                write_stdout(&output::render_sync(&r, &theme))?;
            }
            // Exit non-zero when the local database refused writes so callers see the sync
            // actually failed instead of reading success-shaped output.
            if r.source_errors
                .iter()
                .any(|e| crate::error::is_storage_error(&e.message))
            {
                return Err(crate::error::CvcError::SyncStorageFailure);
            }
            Ok(())
        }
        Commands::Status { json } => {
            let r = service.sync_and_status(None, true).await?;
            if json {
                write_stdout_line(&serde_json::to_string_pretty(&r)?)?;
            } else {
                let freshness = service.watchlist_cache_freshness().await.ok();
                write_stdout(&output::render_status_with_freshness(
                    &r,
                    &service.config.db_path,
                    freshness.as_ref(),
                    service.config.max_market_cache_age_hours,
                    service.config.max_sec_cache_age_hours,
                    &theme,
                ))?;
            }
            Ok(())
        }
        Commands::Briefing {
            format,
            output,
            refresh,
        } => {
            if refresh {
                notify_fetch(
                    &theme,
                    "Refreshing watchlist data for briefing — slow sources can take a minute.",
                );
            }
            let watchlist = service.list_watchlist().await?;
            let mut dossiers = Vec::with_capacity(watchlist.len());
            for ticker in watchlist {
                dossiers.push(Box::pin(service.analyze_ticker(&ticker.symbol, refresh)).await?);
            }
            let rendered = match format.trim().to_ascii_lowercase().as_str() {
                "markdown" | "md" => output::render_watchlist_briefing_markdown(&dossiers),
                _ => output::render_watchlist_briefing_html(&dossiers),
            };
            if let Some(path) = output {
                std::fs::write(&path, rendered)?;
            } else {
                write_stdout(&rendered)?;
            }
            Ok(())
        }
    }
}

fn confirm_remove(symbol: &str) -> crate::error::Result<bool> {
    write_stdout(&format!(
        "Remove {symbol} from your watchlist?\n\
         Cached historical metrics, filing diffs, and snapshots are preserved. [y/N] "
    ))?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}

fn is_total_dossier_failure(d: &TickerDossier) -> bool {
    let has_failed_sources = !d.source_errors.is_empty() || !d.degraded_sources.is_empty();
    if !has_failed_sources
        || d.data_completeness.thin_count > 0
        || d.data_completeness.suspect_count > 0
    {
        return false;
    }
    let only_unconfirmed_insiders = d.data_completeness.ok_dimensions.as_slice() == ["insiders"]
        && d.insiders.as_of.is_none()
        && d.degraded_sources
            .iter()
            .any(|ds| ds.source_name == "edgar" && ds.last_good_sync_utc.is_none());
    d.data_completeness.ok_dimensions.is_empty() || only_unconfirmed_insiders
}

fn is_total_macro_failure(r: &MacroRegimeReport) -> bool {
    let has_failed_sources =
        !r.source_errors.is_empty() || !r.data_completeness.degraded_feeds.is_empty();
    let has_any_usable_feed = !r.fred_macro.is_empty()
        || !r.treasury_daily.is_empty()
        || !r.cftc_macro_cot.is_empty()
        || !r.cross_venue_markets.is_empty()
        || !r.implied_fed_path.is_empty()
        || !r.polymarket_macro.is_empty()
        || !r.kalshi_macro.is_empty()
        || !r.macro_headlines.is_empty()
        || r.macro_news_velocity
            .as_ref()
            .is_some_and(|nv| nv.status != MetricStatus::Missing);
    has_failed_sources && !has_any_usable_feed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_table_cells_follow_column_names() {
        let table = crate::stats::CompactTable::new(
            &["second", "first"],
            vec![vec![serde_json::json!(2), serde_json::json!(1)]],
        );
        assert_eq!(
            table.cell(&table.rows[0], "first"),
            Some(&serde_json::json!(1))
        );
        assert_eq!(table.cell(&table.rows[0], "missing"), None);
        assert_eq!(table.cell(&[], "first"), None);
    }

    #[test]
    fn parses_scan_sort_limit_and_output_flags() {
        let cli = Cli::try_parse_from([
            "cvc",
            "scan",
            "--sort-by",
            "analyst_buy_asc",
            "--limit",
            "7",
            "--json",
            "--diff",
            "--since",
            "7d",
        ])
        .unwrap();
        cli.validate().unwrap();
        match cli.command {
            Commands::Scan {
                sort_by,
                limit,
                json,
                diff,
                since,
            } => {
                assert_eq!(sort_by, "analyst_buy_asc");
                assert_eq!(limit, 7);
                assert!(json);
                assert!(diff);
                assert_eq!(since, "7d");
            }
            _ => panic!("expected scan command"),
        }
    }

    #[test]
    fn parses_single_ticker_snapshot_diff() {
        let cli = Cli::try_parse_from(["cvc", "diff", "nvda", "--since", "2026-01-01", "--json"])
            .unwrap();
        cli.validate().unwrap();
        match cli.command {
            Commands::Diff {
                symbol,
                since,
                json,
            } => {
                assert_eq!(symbol, "nvda");
                assert_eq!(since, "2026-01-01");
                assert!(json);
            }
            _ => panic!("expected diff command"),
        }

        let bad_diff = Cli::try_parse_from(["cvc", "diff", "nvda", "--since", "bad"]).unwrap();
        assert!(bad_diff.validate().is_err());
        let bad_scan = Cli::try_parse_from(["cvc", "scan", "--diff", "--since", "0d"]).unwrap();
        assert!(bad_scan.validate().is_err());
    }

    #[test]
    fn parses_nested_watch_commands_and_new_output_flags() {
        let cli = Cli::try_parse_from([
            "cvc",
            "watch",
            "add",
            "NVDA",
            "--wiki-slug",
            "Nvidia",
            "--json",
        ])
        .unwrap();
        match cli.command {
            Commands::Watch {
                action:
                    WatchAction::Add {
                        symbol,
                        wiki_slug,
                        json,
                    },
            } => {
                assert_eq!(symbol, "NVDA");
                assert_eq!(wiki_slug.as_deref(), Some("Nvidia"));
                assert!(json);
            }
            _ => panic!("expected watch add command"),
        }
        let cli =
            Cli::try_parse_from(["cvc", "watch", "remove", "NVDA", "--yes", "--json"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Watch {
                action: WatchAction::Remove {
                    yes: true,
                    json: true,
                    ..
                }
            }
        ));
        assert!(Cli::try_parse_from(["cvc", "analyze"]).is_err());
    }

    #[test]
    fn parses_market_signal_options() {
        let cli = Cli::try_parse_from([
            "cvc",
            "search-markets",
            "Fed rates",
            "--sort",
            "price-change-24h",
            "--max-per-event",
            "3",
            "--min-move-24h",
            "0.02",
            "--max-days",
            "30",
            "--min-volume",
            "1000",
            "--min-volume-24h",
            "100",
            "--max-spread",
            "0.05",
            "--extreme",
            "0.1",
            "--no-cache",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Commands::SearchMarkets {
                sort,
                max_per_event: 3,
                extreme: Some(0.1),
                min_move_24h: Some(0.02),
                max_days: Some(30),
                min_volume: Some(1000.0),
                min_volume_24h: Some(100.0),
                max_spread: Some(0.05),
                no_cache: true,
                ..
            } if sort == "price-change-24h"
        ));
    }

    #[test]
    fn validates_values_before_service_work() {
        for args in [
            vec!["cvc", "scan", "--sort-by", "bogus"],
            vec!["cvc", "scan", "--limit", "0"],
            vec!["cvc", "search-markets", "Fed", "--venue", "bogus"],
            vec!["cvc", "search-markets", "Fed", "--limit", "31"],
            vec!["cvc", "search-markets", "Fed", "--sort", "bogus"],
            vec!["cvc", "search-markets", "Fed", "--max-per-event", "0"],
            vec!["cvc", "search-markets", "Fed", "--min-volume-24h=-1"],
            vec!["cvc", "search-markets", "Fed", "--max-spread", "2"],
            vec!["cvc", "link", "NVDA", "id", "--relation", "bogus"],
        ] {
            let cli = Cli::try_parse_from(args).unwrap();
            assert!(cli.validate().is_err());
        }
        let alias = Cli::try_parse_from(["cvc", "scan", "--sort-by", "flag-count"]).unwrap();
        alias.validate().unwrap();
        assert_eq!(normalize_sort("flag-count"), "flag_count");
    }

    #[test]
    fn parses_url_toggle_flags_with_default_hidden_and_last_flag_wins() {
        let cases: &[(&[&str], bool)] = &[
            (&["cvc", "analyze", "NVDA"], false),
            (&["cvc", "analyze", "NVDA", "--urls"], true),
            (&["cvc", "analyze", "NVDA", "--no-urls"], false),
            (&["cvc", "analyze", "NVDA", "--urls", "--no-urls"], false),
            (&["cvc", "analyze", "NVDA", "--no-urls", "--urls"], true),
            (&["cvc", "search-markets", "Fed"], false),
            (&["cvc", "search-markets", "Fed", "--urls"], true),
            (
                &["cvc", "search-markets", "Fed", "--urls", "--no-urls"],
                false,
            ),
            (&["cvc", "macro"], false),
            (&["cvc", "macro", "--urls"], true),
            (&["cvc", "macro", "--no-urls"], false),
            (&["cvc", "macro", "--no-urls", "--urls"], true),
        ];

        for (args, expected) in cases {
            let cli = Cli::try_parse_from(*args).unwrap();
            cli.validate().unwrap();
            let actual = match cli.command {
                Commands::Analyze { url_output, .. }
                | Commands::SearchMarkets { url_output, .. }
                | Commands::Macro { url_output, .. } => url_output.show_urls(),
                _ => panic!("unexpected command for {args:?}"),
            };
            assert_eq!(actual, *expected, "args={args:?}");
        }
    }

    #[test]
    fn parses_and_validates_macro_diff_section_and_compact_flags() {
        let ok = Cli::try_parse_from([
            "cvc",
            "macro",
            "--diff",
            "7d",
            "--section",
            "fred",
            "--compact",
        ])
        .unwrap();
        ok.validate().unwrap();
        assert!(matches!(
            ok.command,
            Commands::Macro {
                diff: Some(ref d),
                section: Some(ref s),
                compact: true,
                ..
            } if d == "7d" && s == "fred"
        ));

        for bad in [
            vec!["cvc", "macro", "--diff", "14d"],
            vec!["cvc", "macro", "--section", "bogus"],
        ] {
            let cli = Cli::try_parse_from(bad).unwrap();
            assert!(cli.validate().is_err());
        }
        // Padded venue/sort/relation arguments match service-layer trimming.
        let padded_search = Cli::try_parse_from([
            "cvc",
            "search-markets",
            "Fed",
            "--venue",
            " kalshi ",
            "--sort",
            " volume ",
        ])
        .unwrap();
        padded_search.validate().unwrap();
        let padded_link =
            Cli::try_parse_from(["cvc", "link", "NVDA", "mkt-1", "--relation", " bullish "])
                .unwrap();
        padded_link.validate().unwrap();
        let ok_link =
            Cli::try_parse_from(["cvc", "link", "NVDA", "mkt-1", "--relation", "bullish"]).unwrap();
        ok_link.validate().unwrap();
        Cli::try_parse_from(["cvc", "unlink", "NVDA", "mkt-1"])
            .unwrap()
            .validate()
            .unwrap();
    }
}
