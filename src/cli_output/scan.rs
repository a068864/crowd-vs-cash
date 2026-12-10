use super::*;

const SCAN_COLS: &[Col] = &[
    Col::left("Symbol", 7),
    Col::right("Signals", 7),
    Col::right("Attention", 16),
    Col::right("News", 16),
    Col::right("Short", 16),
    Col::right("Insider buys", 13),
    Col::right("Buy ratings", 12),
    Col::right("P/E", 12),
];

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn render_scan(rows: &[WatchlistScanRow], sort_by: &str, theme: &Theme) -> String {
    render_scan_with_freshness(rows, sort_by, None, theme)
}

pub(crate) fn render_scan_with_freshness(
    rows: &[WatchlistScanRow],
    sort_by: &str,
    freshness: Option<&crate::service::WatchlistCacheFreshness>,
    theme: &Theme,
) -> String {
    let mut out = String::new();
    if rows.is_empty() {
        let _ = writeln!(
            out,
            "{}",
            theme.muted("Your watchlist is empty or has no cached rows.")
        );
        append_get_started(&mut out, "cvc scan", theme);
        return out;
    }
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
        "{}",
        theme.muted(&format!(
            "{} · Sorted by {sort_label} · Cached data only",
            plural(rows.len(), "company", "companies")
        ))
    );
    if let Some(f) = freshness.filter(|f| f.tracked_count > 0 && f.is_stale) {
        let msg = match f.stalest_age_hours {
            Some(age) => format!(
                "Cache status: STALE — cached watchlist data exceeds TTL (oldest {age:.1}h); run cvc sync to refresh."
            ),
            None => "Cache status: STALE — cached watchlist data exceeds TTL; run cvc sync to refresh."
                .to_string(),
        };
        append_wrapped_text(&mut out, "", "", &msg, theme, Tone::Warning);
    }
    out.push('\n');
    append_table_header(&mut out, "", SCAN_COLS, 2, 113, theme);

    for (idx, r) in rows.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let signals_raw = r.flag_count.to_string();
        let attention_raw = fmt_opt_pctl_short(r.wiki_90d_pctl);
        let news_raw = fmt_opt_pctl_short(r.news_vel_90d_pctl);
        let short_raw = fmt_opt_pctl_short(r.finra_short_90d_pctl);
        let buys_raw = fmt_opt_compact_usd(r.insider_discretionary_buys_usd_90d);
        let buy_ratings_raw = fmt_opt_pct(r.analyst_buy_pct);
        let pe_raw = fmt_opt_f64(r.pe_ttm, 1);

        let cells = [
            (r.symbol.as_str(), Tone::Symbol),
            (
                signals_raw.as_str(),
                if r.flag_count > 0 {
                    Tone::Symbol
                } else {
                    Tone::Muted
                },
            ),
            (
                attention_raw.as_str(),
                if r.wiki_status == MetricStatus::Suspect {
                    Tone::Warning
                } else {
                    tone_from_attention_band(r.wiki_percentile_band)
                },
            ),
            (
                news_raw.as_str(),
                tone_from_attention_band(r.news_vel_percentile_band),
            ),
            (
                short_raw.as_str(),
                tone_from_short_band(r.finra_short_percentile_band),
            ),
            (
                buys_raw.as_str(),
                match r.insider_regime {
                    InsiderRegime::NetBuying | InsiderRegime::Mixed => Tone::Positive,
                    InsiderRegime::ClusteredSelling | InsiderRegime::Quiet => Tone::Muted,
                },
            ),
            (
                buy_ratings_raw.as_str(),
                match r.analyst_crowding {
                    AnalystCrowding::CrowdedBuy => Tone::Warning,
                    AnalystCrowding::CrowdedSellHold => Tone::Positive,
                    AnalystCrowding::Neutral => Tone::Plain,
                    AnalystCrowding::Unrated => Tone::Muted,
                },
            ),
            (
                pe_raw.as_str(),
                if r.pe_ttm.is_none() {
                    Tone::Muted
                } else {
                    match r.pe_valuation_band {
                        Some(PercentileBand::BottomDecile | PercentileBand::BottomQuintile) => {
                            Tone::Positive
                        }
                        Some(PercentileBand::TopQuintile | PercentileBand::TopDecile) => {
                            Tone::Danger
                        }
                        _ => Tone::Plain,
                    }
                },
            ),
        ];
        append_table_row(&mut out, "", SCAN_COLS, &cells, 2, theme);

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
        if !r.degraded_sources.is_empty() {
            let list = r
                .degraded_sources
                .iter()
                .map(|ds| format!("{} ({})", ds.source_name, ds.failure_kind.as_str()))
                .collect::<Vec<_>>()
                .join(", ");
            let prefix = theme.detail_line(2, "degraded: ");
            for line in wrap_plain_text(
                &list,
                theme.max_width().saturating_sub(12),
                theme.max_width().saturating_sub(5),
            )
            .into_iter()
            .enumerate()
            {
                if line.0 == 0 {
                    let _ = writeln!(out, "{prefix}{}", theme.warning(&line.1));
                } else {
                    let _ = writeln!(out, "     {}", theme.warning(&line.1));
                }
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
                pe_valuation_band: Some(PercentileBand::BottomQuintile),
                analyst_crowding: AnalystCrowding::CrowdedBuy,
                wiki_percentile_band: Some(PercentileBand::BottomQuintile),
                news_vel_percentile_band: Some(PercentileBand::Neutral),
                finra_short_percentile_band: Some(PercentileBand::TopDecile),
                insider_regime: InsiderRegime::Mixed,
                ..Default::default()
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
                analyst_crowding: AnalystCrowding::CrowdedBuy,
                finra_short_percentile_band: Some(PercentileBand::TopDecile),
                ..Default::default()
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
                ..Default::default()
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
