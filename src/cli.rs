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

    /// Fetch and display a factual contrarian dossier for a US stock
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

    /// Search live Polymarket and Kalshi markets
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

    /// Display US macro prediction-market probabilities, CFTC COT positioning, and macro headlines
    Macro {
        #[arg(long)]
        refresh: bool,
        #[arg(long)]
        json: bool,
    },

    /// Batch-refresh watchlist caches; explicit new symbols are added to the watchlist
    Sync {
        symbols: Vec<String>,
        #[arg(long)]
        json: bool,
    },

    /// Show local SQLite filename, cache stats, and configured headers/keys without network calls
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
            let d = Box::pin(service.analyze_ticker(&symbol, refresh)).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&d)?);
            } else {
                print_dossier(&d);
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
                    "{:<8} {:<6} {:<9} {:<9} {:<9} {:<11} {:<9} {:<8} ACTIVE_FLAGS",
                    "SYMBOL",
                    "FLAGS",
                    "WIKI_PCT",
                    "NEWS_PCT",
                    "SHORT_PCT",
                    "BUY_USD",
                    "ANALYST%",
                    "PE"
                );
                for r in rows {
                    println!(
                        "{:<8} {:<6} {:<9} {:<9} {:<9} {:<11} {:<9} {:<8} {}",
                        r.symbol,
                        r.flag_count,
                        r.wiki_90d_pctl
                            .map(|v| format!("{v:.1}"))
                            .unwrap_or_else(|| "-".into()),
                        r.news_vel_90d_pctl
                            .map(|v| format!("{v:.1}"))
                            .unwrap_or_else(|| "-".into()),
                        r.finra_short_90d_pctl
                            .map(|v| format!("{v:.1}"))
                            .unwrap_or_else(|| "-".into()),
                        r.insider_discretionary_buys_usd_90d
                            .map(|v| format!("${v:.0}"))
                            .unwrap_or_else(|| "-".into()),
                        r.analyst_buy_pct
                            .map(|v| format!("{v:.1}"))
                            .unwrap_or_else(|| "-".into()),
                        r.pe_ttm
                            .map(|v| format!("{v:.1}"))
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
                    let via = m
                        .matched_query
                        .as_deref()
                        .map(|q| format!(" | via={q}"))
                        .unwrap_or_default();
                    println!(
                        "[{}] {} | id={} | YES={:?} | vol={:?}{via}",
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
            WatchAction::Add { symbol, wiki_slug } => {
                let rec = service.add_or_update_ticker(&symbol, wiki_slug).await?;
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
                println!(
                    "CFTC COT speculative positioning ({} contracts):",
                    r.cftc_macro_cot.len()
                );
                for c in &r.cftc_macro_cot {
                    println!(
                        "  - {} ({}) [{:?}] | net {} ({}% OI) | 4w chg {} | {} pctl 52w (n={})",
                        c.market_name,
                        c.as_of.as_deref().unwrap_or("-"),
                        c.status,
                        fmt_opt_f64(c.noncomm_net_contracts, 0),
                        fmt_opt_f64(c.noncomm_net_pct_oi, 2),
                        fmt_opt_f64(c.noncomm_net_4w_change_contracts, 0),
                        fmt_opt_pctl(c.percentile_52w),
                        c.sample_weeks
                    );
                }
                println!("Macro Headlines ({}):", r.macro_headlines.len());
                for h in r.macro_headlines.iter().take(5) {
                    println!("  - {} [{}] {}", h.date, h.source, h.text);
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
            let report = Box::pin(service.sync_and_status(sym_opt, false)).await?;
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
            let report = Box::pin(service.sync_and_status(None, true)).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("DB File: {}", report.db_path);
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

fn print_dossier(d: &crate::service::TickerDossier) {
    println!("=== {} ({}) [{}] ===", d.symbol, d.name, d.schema);
    println!(
        "Flags: {}",
        if d.empirical_flags.is_empty() {
            "none".to_string()
        } else {
            d.empirical_flags.join(", ")
        }
    );
    if let Some(ch) = &d.changes_since_last_scan {
        if ch.unchanged {
            println!("Since last scan ({}): unchanged", ch.previous_scan_utc);
        } else {
            println!(
                "Since last scan ({}): +flags {:?} | -flags {:?} | deltas {:?}",
                ch.previous_scan_utc, ch.flags_added, ch.flags_removed, ch.metric_deltas
            );
        }
    }
    let q = &d.market_context.quote;
    if let Some(price) = q.price_usd {
        println!(
            "Quote ({}, {}): ${:.2} | chg {} ({}%) | prev close {}",
            q.source.as_deref().unwrap_or("-"),
            q.as_of.as_deref().unwrap_or("-"),
            price,
            fmt_opt_f64(q.change_usd, 2),
            fmt_opt_f64(q.change_pct, 2),
            fmt_opt_f64(q.prev_close_usd, 2),
        );
    }
    let v = &d.market_context.valuation;
    println!(
        "Valuation [{:?}] ({}): P/E {} ({} 5y) | Fwd P/E {} | P/B {} ({} 5y) | EV/EBITDA {} ({} 5y) | FCF yld {}% | OpMgn {}% | NetCash {}% | Buyback {}% | ShareChg {}%{}",
        v.status,
        v.as_of.as_deref().unwrap_or("-"),
        fmt_opt_f64(v.pe_ttm, 1),
        fmt_opt_pctl(v.pe_ttm_5y_pctl),
        fmt_opt_f64(v.forward_pe, 1),
        fmt_opt_f64(v.pb, 1),
        fmt_opt_pctl(v.pb_5y_pctl),
        fmt_opt_f64(v.ev_ebitda, 1),
        fmt_opt_pctl(v.ev_ebitda_5y_pctl),
        fmt_opt_f64(v.fcf_yield_pct, 2),
        fmt_opt_f64(v.operating_margin_ttm_pct, 1),
        fmt_opt_f64(v.net_cash_pct_mcap, 1),
        fmt_opt_f64(v.gross_buyback_yield_pct, 2),
        fmt_opt_f64(v.net_diluted_share_chg_yoy_pct, 2),
        v.confidence_flag
            .as_deref()
            .map(|c| format!(" [{c}]"))
            .unwrap_or_default()
    );
    let r = &d.market_context.analyst_ratings;
    if let Some(total) = r.total_analysts {
        println!(
            "Analyst Ratings [{:?}] ({}): SB {} / B {} / H {} / S {} / SS {} | buy {}% | sell {}% | MoM {}pp (n={})",
            r.status,
            r.as_of.as_deref().unwrap_or("-"),
            fmt_opt_i64(r.strong_buy),
            fmt_opt_i64(r.buy),
            fmt_opt_i64(r.hold),
            fmt_opt_i64(r.sell),
            fmt_opt_i64(r.strong_sell),
            fmt_opt_f64(r.buy_pct, 1),
            fmt_opt_f64(r.sell_pct, 1),
            fmt_opt_f64(r.buy_pct_delta_1m_pp, 2),
            total
        );
    }
    let rev = &d.market_context.eps_revisions;
    println!(
        "EPS Revisions [{:?}] ({}): period {} | est {} | 30d {}% | 90d {}% (snaps={})",
        rev.status,
        rev.as_of.as_deref().unwrap_or("-"),
        rev.target_period.as_deref().unwrap_or("-"),
        fmt_opt_f64(rev.eps_current_usd, 2),
        fmt_opt_f64(rev.rev_30d_pct, 2),
        fmt_opt_f64(rev.rev_90d_pct, 2),
        rev.snapshot_days
    );
    let e = &d.market_context.earnings;
    if let Some(u) = &e.upcoming {
        println!(
            "Next Earnings: {} ({}) | EPS est {} | Rev est {}",
            u.date,
            u.hour.as_deref().unwrap_or("-"),
            fmt_opt_f64(u.eps_estimate_usd, 2),
            fmt_opt_f64(u.revenue_estimate_usd, 0),
        );
    }
    if let Some(surp) = &e.recent_surprises {
        println!(
            "Last {} EPS surprises: {} beats / {} misses",
            surp.rows.len(),
            fmt_opt_usize(e.beats_count),
            fmt_opt_usize(e.misses_count),
        );
        for row in &surp.rows {
            println!(
                "  - {} | actual {} vs est {} | surprise {}%",
                surp.cell(row, "period")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-"),
                surp.cell(row, "actual_eps_usd")
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "-".into()),
                surp.cell(row, "estimate_eps_usd")
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "-".into()),
                surp.cell(row, "surprise_pct")
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "-".into()),
            );
        }
    }
    let f = &d.market_context.sec_fundamentals;
    if f.latest_quarterly_revenue_usd.is_some() || f.latest_quarterly_eps_diluted_usd.is_some() {
        println!(
            "SEC XBRL Actuals ({}): latest Q rev ${} | diluted EPS ${} | YoY rev {}%",
            f.as_of.as_deref().unwrap_or("-"),
            fmt_opt_f64(f.latest_quarterly_revenue_usd, 0),
            fmt_opt_f64(f.latest_quarterly_eps_diluted_usd, 2),
            fmt_opt_f64(f.yoy_revenue_growth_pct, 1),
        );
    }
    let w = &d.attention.wikipedia;
    println!(
        "Wikipedia [{:?}, verified={}] ({}): 7d avg {} | 90d med {} ({}x) | {} pctl (n={}){}{}",
        w.status,
        w.slug_verified,
        w.slug.as_deref().unwrap_or("-"),
        fmt_opt_f64(w.avg_7d_views_per_day, 1),
        fmt_opt_f64(w.median_90d_views_per_day, 1),
        fmt_opt_f64(w.ratio_7d_to_90d_median, 2),
        fmt_opt_pctl(w.percentile_90d),
        w.sample_days,
        w.spike_context
            .map(|c| format!(" [ctx={c:?}]"))
            .unwrap_or_default(),
        w.reason
            .as_deref()
            .map(|r| format!(" — {r}"))
            .unwrap_or_default()
    );
    let nv = &d.attention.news_velocity;
    println!(
        "News Velocity [{:?}] ({}, {}): 3d={} clusters (raw={}, pubs={}) vs med {} ({}x) | {} pctl | z={} | p={} | dom={:?} ({}%){}",
        nv.status,
        nv.baseline_source.as_deref().unwrap_or("-"),
        nv.as_of.as_deref().unwrap_or("-"),
        fmt_opt_usize(nv.unique_clusters_3d),
        fmt_opt_usize(nv.raw_articles_3d),
        fmt_opt_usize(nv.distinct_publishers_3d),
        fmt_opt_f64(nv.median_90d_3d_clusters, 1),
        fmt_opt_f64(nv.ratio_3d_to_90d_median, 2),
        fmt_opt_pctl(nv.percentile_90d),
        fmt_opt_f64(nv.log_mad_z, 2),
        fmt_opt_f64(nv.poisson_tail_p, 4),
        nv.dominant_event_type.as_deref().unwrap_or("-"),
        fmt_opt_f64(nv.catalyst_share_pct, 1),
        nv.reason
            .as_deref()
            .map(|r| format!(" — {r}"))
            .unwrap_or_default()
    );
    let rc = &d.attention.retail_chatter;
    println!(
        "Retail Chatter (ApeWisdom) [{:?}] ({}): rank {} (prev {}) | mentions {} (prev {}) | {} pctl (n={}){}",
        rc.status,
        rc.as_of.as_deref().unwrap_or("-"),
        fmt_opt_i64(rc.rank),
        fmt_opt_i64(rc.rank_24h_ago),
        fmt_opt_i64(rc.mentions_24h),
        fmt_opt_i64(rc.mentions_24h_ago),
        fmt_opt_pctl(rc.percentile_90d),
        rc.sample_days,
        rc.reason
            .as_deref()
            .map(|r| format!(" — {r}"))
            .unwrap_or_default()
    );
    let f = &d.short_volume;
    println!(
        "FINRA Short [{:?}] ({}): 10d avg {}% | 90d med {}% | latest {}% ({}pp) | {} pctl (n={}){}",
        f.status,
        f.as_of.as_deref().unwrap_or("-"),
        fmt_opt_f64(f.avg_10d_short_pct, 1),
        fmt_opt_f64(f.median_90d_short_pct, 1),
        fmt_opt_f64(f.latest_short_pct, 1),
        fmt_opt_f64(f.latest_vs_10d_avg_pp, 2),
        fmt_opt_pctl(f.percentile_90d),
        f.sample_days,
        f.reason
            .as_deref()
            .map(|r| format!(" — {r}"))
            .unwrap_or_default()
    );
    let ins = &d.insiders;
    let owner_10pct_note = ins
        .ten_pct_owner_summary
        .as_ref()
        .map(|t| {
            format!(
                " | 10%-owner buys ${:.0} / sells ${:.0} ({} owners)",
                t.buys_usd, t.sells_usd, t.distinct_owners
            )
        })
        .unwrap_or_default();
    println!(
        "SEC Form 4 (90d) [{:?}]: disc buys {} (${:.0}, {} ins, {} cl) | 10b5-1 sells {} (${:.0}, {} ins) | other sells {} (${:.0}, {} ins, {} cl){}{}",
        ins.status,
        ins.discretionary_buys.tx_count,
        ins.discretionary_buys.total_usd,
        ins.discretionary_buys.distinct_insiders,
        ins.discretionary_buys.cluster_count_14d,
        ins.plan_10b5_1_sells.tx_count,
        ins.plan_10b5_1_sells.total_usd,
        ins.plan_10b5_1_sells.distinct_insiders,
        ins.other_sells.tx_count,
        ins.other_sells.total_usd,
        ins.other_sells.distinct_insiders,
        ins.other_sells.cluster_count_14d,
        owner_10pct_note,
        ins.reason
            .as_deref()
            .map(|r| format!(" — {r}"))
            .unwrap_or_default()
    );
    let pm = &d.prediction_markets;
    if let Some(tbl) = &pm.contracts {
        println!(
            "Linked Prediction Markets [{:?}] ({}):",
            pm.status, pm.linked_count
        );
        for row in &tbl.rows {
            println!(
                "  - [{}] {} ({}) | YES={}% | d7={}pp",
                tbl.cell(row, "venue")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-"),
                tbl.cell(row, "title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-"),
                tbl.cell(row, "relation")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-"),
                tbl.cell(row, "yes_prob_pct")
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "-".into()),
                tbl.cell(row, "delta_7d_pp")
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "-".into()),
            );
        }
    } else if let Some(cand_tbl) = &pm.candidate_markets {
        println!(
            "Prediction Markets [{:?}] — {} auto-discovered unlinked candidate(s):",
            pm.status,
            cand_tbl.rows.len()
        );
        for row in &cand_tbl.rows {
            println!(
                "  - [{}] {} | YES={}% | vol=${} | via={}",
                cand_tbl
                    .cell(row, "venue")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-"),
                cand_tbl
                    .cell(row, "title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-"),
                cand_tbl
                    .cell(row, "yes_prob_pct")
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "-".into()),
                cand_tbl
                    .cell(row, "volume_usd")
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "-".into()),
                cand_tbl
                    .cell(row, "matched_query")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-"),
            );
        }
    } else {
        println!(
            "Prediction Markets [{:?}]: {}",
            pm.status,
            pm.reason.as_deref().unwrap_or("none")
        );
    }
    if let Some(tbl) = &d.market_context.recent_filings.items {
        println!("Recent SEC Filings:");
        for row in tbl.rows.iter().take(5) {
            println!(
                "  - {} {}",
                tbl.cell(row, "date")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-"),
                tbl.cell(row, "summary")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-")
            );
        }
    }
    if !d.untrusted_text.headlines.rows.is_empty() {
        println!(
            "Headlines ({} kept, {} deduped):",
            d.narrative.headlines_count, d.narrative.headlines_deduped
        );
        for row in d.untrusted_text.headlines.rows.iter().take(6) {
            println!(
                "  - [{}] {} [{}] {}",
                d.untrusted_text
                    .headlines
                    .cell(row, "id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-"),
                d.untrusted_text
                    .headlines
                    .cell(row, "date")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-"),
                d.untrusted_text
                    .headlines
                    .cell(row, "source")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-"),
                d.untrusted_text
                    .headlines
                    .cell(row, "text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-")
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

fn fmt_opt_f64(v: Option<f64>, decimals: usize) -> String {
    match v {
        Some(n) => format!("{n:.decimals$}"),
        None => "-".to_string(),
    }
}

fn fmt_opt_i64(v: Option<i64>) -> String {
    match v {
        Some(n) => n.to_string(),
        None => "-".to_string(),
    }
}

fn fmt_opt_usize(v: Option<usize>) -> String {
    match v {
        Some(n) => n.to_string(),
        None => "-".to_string(),
    }
}

fn fmt_opt_pctl(v: Option<f64>) -> String {
    match v {
        Some(n) => format!("{n:.1}th"),
        None => "-".to_string(),
    }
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
        ])
        .unwrap();

        match cli.command {
            Commands::Scan {
                sort_by,
                limit,
                json,
            } => {
                assert_eq!(sort_by, "analyst_buy_asc");
                assert_eq!(limit, 7);
                assert!(json);
            }
            _ => panic!("expected scan command"),
        }
    }

    #[test]
    fn parses_nested_watch_command_and_rejects_missing_symbol() {
        let cli =
            Cli::try_parse_from(["cvc", "watch", "add", "NVDA", "--wiki-slug", "Nvidia"]).unwrap();
        match cli.command {
            Commands::Watch {
                action: WatchAction::Add { symbol, wiki_slug },
            } => {
                assert_eq!(symbol, "NVDA");
                assert_eq!(wiki_slug.as_deref(), Some("Nvidia"));
            }
            _ => panic!("expected watch add command"),
        }

        assert!(Cli::try_parse_from(["cvc", "analyze"]).is_err());
    }
}
