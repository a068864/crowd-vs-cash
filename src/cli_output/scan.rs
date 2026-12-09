use super::*;

pub(crate) fn render_scan(rows: &[WatchlistScanRow], sort_by: &str, theme: &Theme) -> String {
    if rows.is_empty() {
        return format!(
            "{}\n\n{}\n  1. cvc watch add <SYMBOL>\n  2. cvc sync <SYMBOL>\n  3. cvc scan\n",
            theme.muted("Your watchlist is empty or has no cached rows."),
            theme.header("Get started:")
        );
    }
    let mut out = String::new();
    let _ = writeln!(out, "{}", theme.header("WATCHLIST SCAN"));
    let sort_label = match sort_by {
        "flag_count" => "Flag count",
        "wiki_pct_desc" => "Wiki attention",
        "news_vel_desc" => "News attention",
        "short_pct_desc" => "Short volume",
        "insider_buys_desc" => "Insider buys",
        "odds_move_desc" => "Odds move",
        "analyst_buy_desc" | "analyst_buy_asc" => "Buy ratings",
        "pe_asc" => "P/E",
        "fcf_yield_desc" => "FCF yield",
        _ => sort_by,
    };
    let _ = writeln!(
        out,
        "{}\n",
        theme.muted(&format!(
            "{} · Sorted by {sort_label} · Cached data only",
            plural(rows.len(), "company", "companies")
        ))
    );
    let header_line = format!(
        "{} {}  {}  {}  {}  {}  {}  {}",
        pad_right("Symbol", 8, |s| theme.muted(s)),
        pad_left("Signals", 7, |s| theme.muted(s)),
        pad_left("Attention", 16, |s| theme.muted(s)),
        pad_left("News", 16, |s| theme.muted(s)),
        pad_left("Short", 16, |s| theme.muted(s)),
        pad_left("Insider buys", 13, |s| theme.muted(s)),
        pad_left("Buy ratings", 12, |s| theme.muted(s)),
        pad_left("P/E", 12, |s| theme.muted(s)),
    );
    let _ = writeln!(out, "{header_line}");
    let _ = writeln!(out, "{}", theme.divider(113));

    for (idx, r) in rows.iter().enumerate() {
        if idx > 0 {
            let _ = writeln!(out);
        }
        let signals_raw = r.flag_count.to_string();
        let attention_raw = fmt_opt_pctl_short(r.wiki_90d_pctl);
        let news_raw = fmt_opt_pctl_short(r.news_vel_90d_pctl);
        let short_raw = fmt_opt_pctl_short(r.finra_short_90d_pctl);
        let buys_raw = fmt_opt_compact_usd(r.insider_discretionary_buys_usd_90d);
        let buy_ratings_raw = fmt_opt_pct(r.analyst_buy_pct);
        let pe_raw = fmt_opt_f64(r.pe_ttm, 1);

        let pe_is_cheap = r
            .empirical_flags
            .iter()
            .any(|f| f == "valuation_pe_bottom_quintile_5y");
        let pe_is_rich = r
            .empirical_flags
            .iter()
            .any(|f| f == "valuation_pe_top_quintile_5y");

        let line1 = format!(
            "{} {}  {}  {}  {}  {}  {}  {}",
            pad_right(&r.symbol, 8, |s| theme.symbol(s)),
            pad_left(&signals_raw, 7, |s| {
                if r.flag_count > 0 {
                    theme.symbol(s)
                } else {
                    theme.muted(s)
                }
            }),
            pad_left(&attention_raw, 16, |s| {
                if r.wiki_status == MetricStatus::Suspect {
                    theme.warning(s)
                } else {
                    style_attention_pctl(r.wiki_90d_pctl, s, theme)
                }
            }),
            pad_left(&news_raw, 16, |s| style_attention_pctl(
                r.news_vel_90d_pctl,
                s,
                theme
            )),
            pad_left(&short_raw, 16, |s| style_short_pctl(
                r.finra_short_90d_pctl,
                s,
                theme
            )),
            pad_left(&buys_raw, 13, |s| {
                match r.insider_discretionary_buys_usd_90d {
                    Some(v) if v > 0.0 => theme.positive(s),
                    _ => theme.muted(s),
                }
            }),
            pad_left(&buy_ratings_raw, 12, |s| match r.analyst_buy_pct {
                None => theme.muted(s),
                Some(b) if b >= crate::stats::ANALYST_CROWDED_BUY_PCT => theme.warning(s),
                Some(b) if b <= crate::stats::ANALYST_CROWDED_SELL_HOLD_PCT => theme.positive(s),
                _ => theme.plain_text(s),
            }),
            pad_left(&pe_raw, 12, |s| {
                if r.pe_ttm.is_none() {
                    theme.muted(s)
                } else if pe_is_cheap {
                    theme.positive(s)
                } else if pe_is_rich {
                    theme.danger(s)
                } else {
                    theme.plain_text(s)
                }
            }),
        );
        let _ = writeln!(out, "{line1}");

        if !r.empirical_flags.is_empty() {
            let styled_flags: Vec<String> = r
                .empirical_flags
                .iter()
                .map(|f| style_flag(f, &human_flag(f), theme))
                .collect();
            let prefix = theme.detail_line(2, "");
            for flag_line in
                wrap_styled_items(&styled_flags, "; ", &prefix, "     ", theme.max_width())
            {
                let _ = writeln!(out, "{flag_line}");
            }
        }
    }
    let _ = writeln!(
        out,
        "\n{}",
        theme.muted("Percentiles compare each company with its own 90-day history.")
    );
    let _ = writeln!(
        out,
        "{}",
        theme.muted("FINRA short-volume share is not short interest.")
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_missing_attention_renders_em_dash() {
        assert_eq!(fmt_opt_pctl_short(None), "—");
    }

    #[test]
    fn scan_aligns_columns_identically_with_and_without_ansi_and_never_overflows() {
        let rows = vec![
            WatchlistScanRow {
                symbol: "ORCL".into(),
                name: "Oracle".into(),
                flag_count: 5,
                empirical_flags: vec![
                    "finra_short_top_decile".into(),
                    "analyst_crowded_buy".into(),
                    "valuation_pe_bottom_quintile_5y".into(),
                    "valuation_pb_bottom_quintile_5y".into(),
                    "valuation_ev_ebitda_bottom_quintile_5y".into(),
                ],
                wiki_status: MetricStatus::Ok,
                wiki_90d_pctl: Some(20.0),
                wiki_7d_vs_90d_ratio: Some(0.91),
                finra_short_90d_pctl: Some(94.0),
                finra_short_10d_avg_pct: Some(34.9),
                insider_discretionary_buys_usd_90d: Some(3_480_000.0),
                insider_other_sells_usd_90d: Some(399_120.0),
                insider_10b5_1_sells_usd_90d: Some(4_940_000.0),
                analyst_buy_pct: Some(85.1),
                analyst_count: Some(47),
                news_vel_90d_pctl: Some(55.0),
                retail_chatter_rank: Some(51),
                pe_ttm: Some(16.0),
                fcf_yield_pct: Some(-9.5),
                max_odds_delta_7d_pp: None,
            },
            WatchlistScanRow {
                symbol: "EU".into(),
                name: "Encore Energy".into(),
                flag_count: 2,
                empirical_flags: vec![
                    "insider_cluster_buying".into(),
                    "valuation_pb_bottom_quintile_5y".into(),
                ],
                wiki_status: MetricStatus::Suspect,
                wiki_90d_pctl: None,
                wiki_7d_vs_90d_ratio: None,
                finra_short_90d_pctl: Some(90.0),
                finra_short_10d_avg_pct: Some(45.0),
                insider_discretionary_buys_usd_90d: Some(0.0),
                insider_other_sells_usd_90d: None,
                insider_10b5_1_sells_usd_90d: None,
                analyst_buy_pct: Some(91.7),
                analyst_count: Some(12),
                news_vel_90d_pctl: None,
                retail_chatter_rank: None,
                pe_ttm: None,
                fcf_yield_pct: None,
                max_odds_delta_7d_pp: None,
            },
        ];

        let plain = render_scan(&rows, "flag_count", &Theme::plain());
        let colored = render_scan(&rows, "flag_count", &Theme::colored());

        assert!(plain.contains("Short-volume share in top 10% of 90-day history"));
        assert!(plain.contains("EV/EBITDA in bottom 20% of 5-year history"));
        assert!(!plain.contains('…'));
        assert!(colored.contains("\x1b["));

        let plain_metric_widths: Vec<usize> = plain
            .lines()
            .filter(|l| l.starts_with("Symbol") || l.starts_with("ORCL") || l.starts_with("EU"))
            .map(visible_width)
            .collect();
        let color_metric_widths: Vec<usize> = colored
            .lines()
            .filter(|l| l.contains("Symbol") || l.contains("ORCL") || l.contains("EU\x1b[0m"))
            .map(visible_width)
            .collect();
        assert_eq!(plain_metric_widths, vec![113, 113, 113]);
        assert_eq!(color_metric_widths, vec![113, 113, 113]);

        for line in plain.lines().chain(colored.lines()) {
            assert!(
                visible_width(line) <= 120,
                "scan line overflow ({}): {line}",
                visible_width(line)
            );
        }
    }

    #[test]
    fn scan_row_without_flags_has_no_dash_branch() {
        let rendered = render_scan(
            &[WatchlistScanRow {
                symbol: "AAPL".into(),
                name: "Apple".into(),
                flag_count: 0,
                empirical_flags: Vec::new(),
                wiki_status: MetricStatus::Missing,
                wiki_90d_pctl: None,
                wiki_7d_vs_90d_ratio: None,
                finra_short_90d_pctl: None,
                finra_short_10d_avg_pct: None,
                insider_discretionary_buys_usd_90d: None,
                insider_other_sells_usd_90d: None,
                insider_10b5_1_sells_usd_90d: None,
                analyst_buy_pct: None,
                analyst_count: None,
                news_vel_90d_pctl: None,
                retail_chatter_rank: None,
                pe_ttm: None,
                fcf_yield_pct: None,
                max_odds_delta_7d_pp: None,
            }],
            "flag_count",
            &Theme::plain(),
        );
        assert!(
            !rendered.contains("└─ —"),
            "empty-flag row still renders a dash branch: {rendered}"
        );
    }
}
