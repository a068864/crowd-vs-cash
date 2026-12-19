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
        append_get_started(&mut out, "cvc scan", theme);
        return out;
    }
    let mut out = String::new();
    if r.source_errors.is_empty() {
        append_wrapped_text(
            &mut out,
            "",
            "",
            "WATCHLIST UPDATE — COMPLETE",
            theme,
            Tone::Positive,
        );
    } else {
        append_wrapped_text(
            &mut out,
            "",
            "",
            "WATCHLIST UPDATE — COMPLETED WITH WARNINGS",
            theme,
            Tone::Warning,
        );
    }
    let _ = writeln!(out, "{}\n", theme.divider(theme.max_width().min(48)));

    kv_tone(
        &mut out,
        "  ",
        "Companies processed",
        &r.synced_symbols.len().to_string(),
        Tone::Symbol,
        theme,
    );
    if !r.synced_symbols.is_empty() {
        append_detail_wrapped(&mut out, &r.synced_symbols.join(", "), Tone::Plain, theme);
    }
    let warn_count = r.source_errors.len();
    kv_tone(
        &mut out,
        "  ",
        "Source warnings",
        &warn_count.to_string(),
        if warn_count == 0 {
            Tone::Positive
        } else {
            Tone::Warning
        },
        theme,
    );
    kv(
        &mut out,
        "  ",
        "Active cache entries",
        &format!("{} of {}", r.cache_entries_active, r.cache_entries_total),
        theme,
    );
    if r.source_errors.is_empty() {
        let _ = writeln!(
            out,
            "\n{}",
            theme.muted("No source warnings were reported.")
        );
    } else {
        let _ = writeln!(
            out,
            "\n{}",
            theme.muted("Available cached values were retained.")
        );
        append_source_errors(&mut out, &r.source_errors, theme);
    }
    out
}

#[cfg(test)]
pub(crate) fn render_status(r: &SyncStatusReport, db_path: &Path, theme: &Theme) -> String {
    render_status_with_freshness(
        r,
        db_path,
        None,
        crate::config::DEFAULT_MAX_MARKET_CACHE_AGE_HOURS,
        crate::config::DEFAULT_MAX_SEC_CACHE_AGE_HOURS,
        theme,
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "legacy CLI status renderer predating complexity ratchet"
)]
pub(crate) fn render_status_with_freshness(
    r: &SyncStatusReport,
    db_path: &Path,
    freshness: Option<&crate::service::WatchlistCacheFreshness>,
    max_mkt_hours: f64,
    max_sec_hours: f64,
    theme: &Theme,
) -> String {
    let mut out = String::new();
    let finnhub = r.active_optional_sources.contains(&"finnhub");
    let fred = r.active_optional_sources.contains(&"fred");
    let _ = writeln!(out, "{}", theme.header("LOCAL DATA"));
    let display_db = crate::config::normalize_path(db_path.to_path_buf());
    kv(
        &mut out,
        "  ",
        "Database",
        &display_db.display().to_string(),
        theme,
    );
    kv(
        &mut out,
        "  ",
        "Watchlist",
        &plural(r.tracked_tickers, "company", "companies"),
        theme,
    );
    kv(
        &mut out,
        "  ",
        "Cache",
        &format!(
            "{} active entries, {} expired",
            r.cache_entries_active, r.cache_entries_expired
        ),
        theme,
    );
    let (ttl_text, ttl_tone) = match freshness {
        Some(f) if f.tracked_count > 0 && f.is_stale => {
            let detail = f.stalest_age_hours.map_or_else(
                || "missing cached data".to_string(),
                |age| format!("oldest cached data is {age:.1}h old"),
            );
            (
                format!(
                    "STALE — {detail} (market TTL {max_mkt_hours}h, SEC TTL {max_sec_hours}h); run cvc sync"
                ),
                Tone::Warning,
            )
        }
        Some(f) if f.tracked_count > 0 => (
            format!("Fresh (market TTL {max_mkt_hours}h, SEC TTL {max_sec_hours}h)"),
            Tone::Positive,
        ),
        _ => (
            format!("Market TTL {max_mkt_hours}h, SEC TTL {max_sec_hours}h"),
            Tone::Muted,
        ),
    };
    kv_tone(&mut out, "  ", "Cache TTL", &ttl_text, ttl_tone, theme);
    let _ = writeln!(
        out,
        "\n{} {}",
        theme.header("DATA SOURCES"),
        theme.muted("· offline status; no source checks performed")
    );
    kv_tone(
        &mut out,
        "  ",
        "SEC / Wikipedia",
        "Available",
        Tone::Positive,
        theme,
    );
    kv_tone(
        &mut out,
        "  ",
        "Finnhub",
        if finnhub {
            "Configured"
        } else {
            "Not configured"
        },
        if finnhub {
            Tone::Positive
        } else {
            Tone::Warning
        },
        theme,
    );
    kv_tone(
        &mut out,
        "  ",
        "FRED",
        if fred { "Configured" } else { "Not configured" },
        if fred { Tone::Positive } else { Tone::Warning },
        theme,
    );
    kv_tone(
        &mut out,
        "  ",
        "Seeking Alpha",
        "Available",
        Tone::Positive,
        theme,
    );
    kv_tone(
        &mut out,
        "  ",
        "SEC identity",
        if r.has_custom_sec_user_agent {
            "Custom contact configured"
        } else {
            "Using default contact"
        },
        if r.has_custom_sec_user_agent {
            Tone::Positive
        } else {
            Tone::Muted
        },
        theme,
    );
    kv_tone(
        &mut out,
        "  ",
        "Wikipedia identity",
        if r.has_custom_wiki_user_agent {
            "Custom contact configured"
        } else {
            "Using default contact"
        },
        if r.has_custom_wiki_user_agent {
            Tone::Positive
        } else {
            Tone::Muted
        },
        theme,
    );
    if !finnhub || !fred {
        let _ = writeln!(out, "\n{}", theme.warning("LIMITED DATA"));
        if !finnhub {
            append_wrapped_text(
                &mut out,
                "  ",
                "  ",
                "Finnhub: Quotes, valuation, analyst, earnings, and company-news sections are limited.",
                theme,
                Tone::Plain,
            );
        }
        if !fred {
            append_wrapped_text(
                &mut out,
                "  ",
                "  ",
                "FRED: Macro rates, credit, inflation, labor, and liquidity series are unavailable.",
                theme,
                Tone::Plain,
            );
        }
        let env_path = display_db
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map_or_else(
                || {
                    crate::config::normalize_path(std::path::PathBuf::from("~/.crowd-vs-cash/.env"))
                        .display()
                        .to_string()
                },
                |p| p.join(".env").display().to_string(),
            );
        let _ = writeln!(out, "\n{}", theme.header("How to fix:"));
        if !finnhub {
            append_wrapped_text(
                &mut out,
                "  ",
                "  ",
                &format!("Add FINNHUB_API_KEY to {env_path}, then run cvc sync."),
                theme,
                Tone::Plain,
            );
        }
        if !fred {
            append_wrapped_text(
                &mut out,
                "  ",
                "  ",
                &format!("Add FRED_API_KEY to {env_path}, then run cvc macro."),
                theme,
                Tone::Plain,
            );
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
            ..Default::default()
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
