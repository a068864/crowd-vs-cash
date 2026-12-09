use super::*;

pub(crate) fn render_sync(r: &SyncStatusReport, theme: &Theme) -> String {
    if r.tracked_tickers == 0 && r.synced_symbols.is_empty() {
        let mut out = format!(
            "{}\n{}\n",
            theme.warning("Your watchlist is empty; no companies were processed."),
            theme.muted("Market-wide snapshots were attempted.")
        );
        if !r.source_errors.is_empty() {
            out.push('\n');
            out.push_str(&theme.warning(
                "Some market-wide updates failed. Available cached values were retained.",
            ));
            out.push('\n');
            append_source_errors(&mut out, &r.source_errors, theme);
        }
        writeln!(out, "\n{}", theme.header("Get started:")).unwrap();
        writeln!(out, "  1. cvc watch add <SYMBOL>").unwrap();
        writeln!(out, "  2. cvc sync <SYMBOL>").unwrap();
        writeln!(out, "  3. cvc scan").unwrap();
        return out;
    }
    let mut out = String::new();
    if r.source_errors.is_empty() {
        writeln!(out, "{}", theme.positive("WATCHLIST UPDATE — COMPLETE")).unwrap();
    } else {
        writeln!(
            out,
            "{}",
            theme.warning("WATCHLIST UPDATE — COMPLETED WITH WARNINGS")
        )
        .unwrap();
    }
    writeln!(out, "{}\n", theme.divider(48)).unwrap();

    kv_line(
        &mut out,
        "  ",
        22,
        "Companies processed",
        &theme.symbol(&r.synced_symbols.len().to_string()),
        theme,
    );
    if !r.synced_symbols.is_empty() {
        let joined = r.synced_symbols.join(", ");
        writeln!(
            out,
            "{}",
            format_wrapped_detail(theme, 2, &joined, theme.max_width())
        )
        .unwrap();
    }
    let warn_count = r.source_errors.len();
    let warn_str = warn_count.to_string();
    kv_line(
        &mut out,
        "  ",
        22,
        "Source warnings",
        &if warn_count == 0 {
            theme.positive(&warn_str)
        } else {
            theme.warning(&warn_str)
        },
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        22,
        "Active cache entries",
        &format!("{} of {}", r.cache_entries_active, r.cache_entries_total),
        theme,
    );
    if r.source_errors.is_empty() {
        writeln!(
            out,
            "\n{}",
            theme.muted("No source warnings were reported.")
        )
        .unwrap();
    } else {
        writeln!(
            out,
            "\n{}",
            theme.muted("Available cached values were retained.")
        )
        .unwrap();
        append_source_errors(&mut out, &r.source_errors, theme);
    }
    out
}

pub(crate) fn render_status(r: &SyncStatusReport, db_path: &Path, theme: &Theme) -> String {
    let mut out = String::new();
    let finnhub = r.active_optional_sources.contains(&"finnhub");
    let fred = r.active_optional_sources.contains(&"fred");
    writeln!(out, "{}", theme.header("LOCAL DATA")).unwrap();
    kv_line(
        &mut out,
        "  ",
        22,
        "Database",
        &db_path.display().to_string(),
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        22,
        "Watchlist",
        &plural(r.tracked_tickers, "company", "companies"),
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        22,
        "Cache",
        &format!(
            "{} active entries, {} expired",
            r.cache_entries_active,
            r.cache_entries_total - r.cache_entries_active
        ),
        theme,
    );
    writeln!(
        out,
        "\n{} {}",
        theme.header("DATA SOURCES"),
        theme.muted("· offline status; no source checks performed")
    )
    .unwrap();
    kv_line(
        &mut out,
        "  ",
        22,
        "SEC / Wikipedia",
        &theme.positive("Available"),
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        22,
        "Finnhub",
        &if finnhub {
            theme.positive("Configured")
        } else {
            theme.warning("Not configured")
        },
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        22,
        "FRED",
        &if fred {
            theme.positive("Configured")
        } else {
            theme.warning("Not configured")
        },
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        22,
        "Seeking Alpha",
        &theme.positive("Available"),
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        22,
        "SEC identity",
        &if r.has_custom_sec_user_agent {
            theme.positive("Custom contact configured")
        } else {
            theme.muted("Using default contact")
        },
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        22,
        "Wikipedia identity",
        &if r.has_custom_wiki_user_agent {
            theme.positive("Custom contact configured")
        } else {
            theme.muted("Using default contact")
        },
        theme,
    );
    if !finnhub || !fred {
        writeln!(out, "\n{}", theme.warning("LIMITED DATA")).unwrap();
        if !finnhub {
            writeln!(
                out,
                "  Finnhub: Quotes, valuation, analyst, earnings, and company-news sections are limited."
            )
            .unwrap();
        }
        if !fred {
            writeln!(
                out,
                "  FRED: Macro rates, credit, inflation, labor, and liquidity series are unavailable."
            )
            .unwrap();
        }
        let env_path = db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map_or_else(
                || "~/.crowd-vs-cash/.env".to_string(),
                |p| p.join(".env").display().to_string().replace('\\', "/"),
            );
        writeln!(out, "\n{}", theme.header("How to fix:")).unwrap();
        if !finnhub {
            writeln!(
                out,
                "  Add FINNHUB_API_KEY to {env_path}, then run cvc sync."
            )
            .unwrap();
        }
        if !fred {
            writeln!(out, "  Add FRED_API_KEY to {env_path}, then run cvc macro.").unwrap();
        }
    }
    append_source_errors(&mut out, &r.source_errors, theme);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status_report() -> SyncStatusReport {
        SyncStatusReport {
            db_path: "test.db".to_string(),
            tracked_tickers: 1,
            synced_symbols: vec!["NVDA".to_string()],
            cache_entries_total: 12,
            cache_entries_active: 10,
            has_custom_sec_user_agent: false,
            has_custom_wiki_user_agent: false,
            active_optional_sources: vec![],
            quota_ledger: vec![],
            source_errors: vec![],
        }
    }

    #[test]
    fn partial_sync_is_not_reported_as_success() {
        let mut report = status_report();
        report.source_errors.push(SourceErrorRecord::new(
            "finnhub_quote",
            "HTTP 429 for url (https://secret.example/query?key=secret)",
        ));
        let output = render_sync(&report, &Theme::plain());
        assert!(output.contains("COMPLETED WITH WARNINGS"));
        assert!(!output.contains("WATCHLIST UPDATE — COMPLETE\n"));
        assert!(output.contains("Rate limit reached"));
        assert!(output.contains("cached data is unchanged"));
        assert!(!output.contains("Next:"));
        assert!(!output.contains("Inspect a company:"));
        assert!(!output.contains("secret.example"));
    }

    #[test]
    fn empty_sync_and_status_have_clear_next_steps() {
        let mut report = status_report();
        report.tracked_tickers = 0;
        report.synced_symbols.clear();
        let sync = render_sync(&report, &Theme::plain());
        assert!(sync.contains("watchlist is empty"));
        assert!(sync.contains("cvc watch add <SYMBOL>"));
        assert!(!sync.contains("COMPLETE"));

        let status = render_status(&report, Path::new("test.db"), &Theme::plain());
        assert!(status.contains("offline status; no source checks performed"));
        assert!(status.contains("Finnhub             Not configured"));
        assert!(status.contains("FRED                Not configured"));
        assert!(status.contains("How to fix:"));
        assert!(status.contains("FINNHUB_API_KEY"));
        assert!(status.contains("FRED_API_KEY"));
        assert!(!status.contains("Next:"));
        assert!(!status.contains("Raw data:"));
    }

    #[test]
    fn empty_sync_still_reports_market_wide_source_failures() {
        let mut report = status_report();
        report.tracked_tickers = 0;
        report.synced_symbols.clear();
        report.source_errors.push(SourceErrorRecord::new(
            "apewisdom",
            "HTTP 500 for url (https://secret.example/query?key=secret)",
        ));
        let output = render_sync(&report, &Theme::plain());
        assert!(output.contains("Market-wide snapshots were attempted"));
        assert!(output.contains("Some market-wide updates failed"));
        assert!(output.contains("ApeWisdom: Refresh failed"));
        assert!(!output.contains("secret.example"));
    }
}
