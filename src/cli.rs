use clap::{Parser, Subcommand};

use crate::service::CvcService;

#[derive(Debug, Parser)]
#[command(
    name = "cvc",
    version,
    about = "Crowd vs. Cash — Contrarian investing data engine (stdio MCP server + CLI)"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Run as an MCP server over stdio (for Antigravity, Claude Code, Codex, Cursor, Gemini CLI)
    Mcp,

    /// Fetch and display a factual contrarian dossier for a US stock or macro ETF
    Analyze {
        symbol: String,
        #[arg(long)]
        refresh: bool,
        #[arg(long)]
        json: bool,
    },

    /// Scan all cached watchlist tickers sorted by an objective empirical metric
    Scan {
        #[arg(long, default_value = "flag_count")]
        sort_by: String,
        #[arg(long, default_value_t = 25)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },

    /// Search live Polymarket and Kalshi v2 markets
    SearchMarkets {
        query: String,
        #[arg(long, default_value = "all")]
        venue: String,
        #[arg(long, default_value_t = 10)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },

    /// Link a Polymarket or Kalshi contract to a ticker
    Link {
        symbol: String,
        venue: String,
        external_id: String,
        title: String,
        #[arg(long, default_value = "macro")]
        relation: String,
    },

    /// Manage the local SQLite watchlist
    Watch {
        #[command(subcommand)]
        action: WatchAction,
    },

    /// Display US macro prediction-market probabilities and GDELT macro tone
    Macro {
        #[arg(long)]
        refresh: bool,
        #[arg(long)]
        json: bool,
    },

    /// Batch-refresh watchlist caches (useful for OS cron or /schedule)
    Sync {
        symbols: Vec<String>,
        #[arg(long)]
        json: bool,
    },

    /// Show local SQLite path, cache stats, and configured headers/keys without network calls
    Status {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum WatchAction {
    Add {
        symbol: String,
        #[arg(long)]
        wiki_slug: Option<String>,
        #[arg(long)]
        gdelt_query: Option<String>,
        #[arg(long)]
        etf: bool,
    },
    Remove {
        symbol: String,
    },
    List {
        #[arg(long)]
        json: bool,
    },
}

pub async fn run_cli(cli: Cli, service: CvcService) -> anyhow::Result<()> {
    match cli.command {
        Commands::Mcp => crate::mcp::run_stdio_server(service).await,
        Commands::Analyze {
            symbol,
            refresh,
            json,
        } => {
            let d = service.analyze_ticker(&symbol, refresh).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&d)?);
            } else {
                println!("=== {} ({}) ===", d.symbol, d.name);
                println!(
                    "Flags: {}",
                    if d.empirical_flags.is_empty() {
                        "none".to_string()
                    } else {
                        d.empirical_flags.join(", ")
                    }
                );
                if let Some(w) = &d.wikipedia {
                    println!(
                        "Wikipedia ({}): 7d avg {:.1} | 90d med {:.1} ({:.2}x) | {:.1}th pct (n={})",
                        w.slug.as_deref().unwrap_or("-"),
                        w.latest_7d_avg,
                        w.baseline_90d_median,
                        w.ratio_7d_to_90d_median.unwrap_or(0.0),
                        w.percentile_90d,
                        w.sample_days
                    );
                }
                if let Some(g) = &d.gdelt {
                    println!(
                        "GDELT: tone {:?} ({:?}th pct) | vol {:?} ({:?}th pct) (n={})",
                        g.latest_7d_avg_tone,
                        g.tone_percentile_90d,
                        g.latest_7d_avg_vol_share,
                        g.vol_percentile_90d,
                        g.sample_days
                    );
                }
                if let Some(f) = &d.finra_short {
                    println!(
                        "FINRA Short ({}): 10d avg {:.1}% | 90d med {:.1}% | {:.1}th pct (n={})",
                        f.latest_trade_date,
                        f.avg_10d_short_ratio * 100.0,
                        f.median_90d_short_ratio * 100.0,
                        f.percentile_90d,
                        f.sample_days
                    );
                }
                if let Some(ins) = &d.insiders_90d {
                    println!(
                        "SEC Form 4 (90d): {} buys (${:.0}, {} buyers) | {} sells (${:.0}, {} sellers)",
                        ins.buys_count,
                        ins.buys_usd,
                        ins.distinct_buyers,
                        ins.sells_count,
                        ins.sells_usd,
                        ins.distinct_sellers
                    );
                }
                if !d.linked_markets.is_empty() {
                    println!("Linked Prediction Markets:");
                    for m in &d.linked_markets {
                        println!(
                            "  - [{}] {} ({}) | YES={:?} | d7={:?}",
                            m.venue, m.title, m.relation, m.yes_prob, m.delta_7d
                        );
                    }
                }
                if !d.source_errors.is_empty() {
                    println!("Source Warnings:");
                    for err in &d.source_errors {
                        println!("  ! {}: {}", err.source, err.message);
                    }
                }
            }
            Ok(())
        }
        Commands::Scan {
            sort_by,
            limit,
            json,
        } => {
            let rows = service.scan_watchlist(&sort_by, limit).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else if rows.is_empty() {
                println!("Watchlist is empty. Run `cvc watch add NVDA` or `cvc analyze NVDA`.");
            } else {
                println!(
                    "{:<8} {:<6} {:<10} {:<10} {:<12} {}",
                    "SYMBOL", "FLAGS", "WIKI_PCT", "SHORT_PCT", "BUY_USD", "ACTIVE_FLAGS"
                );
                for r in rows {
                    println!(
                        "{:<8} {:<6} {:<10} {:<10} {:<12} {}",
                        r.symbol,
                        r.flag_count,
                        r.wiki_90d_pct
                            .map(|v| format!("{v:.1}"))
                            .unwrap_or_else(|| "-".into()),
                        r.finra_short_90d_pct
                            .map(|v| format!("{v:.1}"))
                            .unwrap_or_else(|| "-".into()),
                        r.insider_buys_usd_90d
                            .map(|v| format!("${v:.0}"))
                            .unwrap_or_else(|| "-".into()),
                        if r.empirical_flags.is_empty() {
                            "-".to_string()
                        } else {
                            r.empirical_flags.join(",")
                        }
                    );
                }
            }
            Ok(())
        }
        Commands::SearchMarkets {
            query,
            venue,
            limit,
            json,
        } => {
            let (markets, errors) = service
                .search_prediction_markets(&query, &venue, limit)
                .await?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "markets": markets,
                        "source_errors": errors
                    }))?
                );
            } else {
                for m in markets {
                    println!(
                        "[{}] {} | id={} | YES={:?} | vol={:?}",
                        m.venue, m.title, m.external_id, m.yes_prob, m.volume_usd
                    );
                }
                for e in errors {
                    eprintln!("warning ({}): {}", e.source, e.message);
                }
            }
            Ok(())
        }
        Commands::Link {
            symbol,
            venue,
            external_id,
            title,
            relation,
        } => {
            let (link, snap, errors) = service
                .link_prediction_market(&symbol, &venue, &external_id, &title, &relation)
                .await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "link": link,
                    "initial_snapshot": snap,
                    "source_errors": errors
                }))?
            );
            Ok(())
        }
        Commands::Watch { action } => match action {
            WatchAction::Add {
                symbol,
                wiki_slug,
                gdelt_query,
                etf,
            } => {
                let rec = service
                    .add_or_update_ticker(
                        &symbol,
                        wiki_slug,
                        gdelt_query,
                        None,
                        if etf { Some(true) } else { None },
                    )
                    .await?;
                println!("{}", serde_json::to_string_pretty(&rec)?);
                Ok(())
            }
            WatchAction::Remove { symbol } => {
                let removed = service.remove_ticker(&symbol).await?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "symbol": symbol.to_uppercase(),
                        "removed": removed
                    }))?
                );
                Ok(())
            }
            WatchAction::List { json } => {
                let list = service.list_watchlist().await?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&list)?);
                } else {
                    for t in list {
                        println!(
                            "{:<8} {:<24} cik={:<10} wiki={}",
                            t.symbol,
                            t.name,
                            t.cik.as_deref().unwrap_or("-"),
                            t.wiki_slug.as_deref().unwrap_or("-")
                        );
                    }
                }
                Ok(())
            }
        },
        Commands::Macro { refresh, json } => {
            let r = service.macro_regime(refresh).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
            } else {
                println!("=== Macro Regime ({}) ===", r.as_of_utc);
                println!("Polymarket ({} markets):", r.polymarket_macro.len());
                for m in r.polymarket_macro.iter().take(5) {
                    println!("  - {} | YES={:?}", m.title, m.yes_prob);
                }
                println!("Kalshi ({} markets):", r.kalshi_macro.len());
                for m in r.kalshi_macro.iter().take(5) {
                    println!("  - {} ({}) | YES={:?}", m.title, m.external_id, m.yes_prob);
                }
                if let Some(g) = &r.gdelt_recession_inflation {
                    println!(
                        "GDELT Recession/Inflation: tone {:?} ({:?}th pct) | vol {:?} ({:?}th pct)",
                        g.latest_7d_avg_tone,
                        g.tone_percentile_90d,
                        g.latest_7d_avg_vol_share,
                        g.vol_percentile_90d
                    );
                }
            }
            Ok(())
        }
        Commands::Sync { symbols, json } => {
            let sym_opt = if symbols.is_empty() {
                None
            } else {
                Some(symbols)
            };
            let report = service.sync_and_status(sym_opt, false).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Synced {} symbols ({} total tracked). Cache: {}/{} active.",
                    report.synced_symbols.len(),
                    report.tracked_tickers,
                    report.cache_entries_active,
                    report.cache_entries_total
                );
            }
            Ok(())
        }
        Commands::Status { json } => {
            let report = service.sync_and_status(None, true).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("DB Path: {}", report.db_path);
                println!("Tracked Tickers: {}", report.tracked_tickers);
                println!(
                    "Cache: {} active / {} total",
                    report.cache_entries_active, report.cache_entries_total
                );
                println!(
                    "Custom User-Agents: SEC={}, Wiki={}",
                    report.has_custom_sec_user_agent, report.has_custom_wiki_user_agent
                );
                println!(
                    "Active Optional Sources: {:?}",
                    report.active_optional_sources
                );
            }
            Ok(())
        }
    }
}
