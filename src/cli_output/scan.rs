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

#[cfg(test)]
pub(crate) fn render_scan(rows: &[WatchlistScanRow], sort_by: &str, theme: &Theme) -> String {
    render_scan_with_freshness(rows, sort_by, None, theme)
}

const SCAN_TABLE_MIN_WIDTH: usize = 113;

#[expect(
    clippy::too_many_lines,
    reason = "legacy CLI table renderer predating complexity ratchet"
)]
pub(crate) fn render_scan_with_freshness(
    rows: &[WatchlistScanRow],
    sort_by: &str,
    freshness: Option<&crate::service::WatchlistCacheFreshness>,
    theme: &Theme,
) -> String {
    let mut out = String::new();
    if rows.is_empty() {
        append_wrapped_text(
            &mut out,
            "",
            "",
            "Your watchlist is empty or has no cached rows.",
            theme,
            Tone::Muted,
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
    let subtitle = format!(
        "{} · Sorted by {sort_label} · Cached data only",
        plural(rows.len(), "company", "companies")
    );
    append_wrapped_text(&mut out, "", "", &subtitle, theme, Tone::Muted);
    if let Some(f) = freshness.filter(|f| f.tracked_count > 0 && f.is_stale) {
        let msg = match f.stalest_age_hours {
            Some(age) => format!(
                "Cache status: STALE — cached watchlist data exceeds TTL (oldest {age:.1}h); run cvc sync to refresh."
            ),
            None => {
                "Cache status: STALE — cached watchlist data exceeds TTL; run cvc sync to refresh."
                    .to_string()
            }
        };
        append_wrapped_text(&mut out, "", "", &msg, theme, Tone::Warning);
    }
    out.push('\n');
    let compact_cards = theme.max_width() < SCAN_TABLE_MIN_WIDTH;
    if compact_cards {
        let _ = writeln!(out, "{}", theme.divider(theme.max_width()));
    } else {
        append_table_header(&mut out, "", SCAN_COLS, 2, SCAN_TABLE_MIN_WIDTH, theme);
    }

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
        let pe_raw = match r.pe_ttm {
            Some(pe) if pe.is_finite() && pe > 200.0 => ">200x".to_string(),
            other => fmt_opt_f64(other, 1),
        };

        let attention_tone = if r.wiki_status == MetricStatus::Suspect {
            Tone::Warning
        } else {
            tone_from_attention_band(r.wiki_percentile_band)
        };
        let news_tone = tone_from_attention_band(r.news_vel_percentile_band);
        let short_tone = tone_from_short_band(r.finra_short_percentile_band);
        let buys_tone = match r.insider_regime {
            InsiderRegime::NetBuying | InsiderRegime::Mixed => Tone::Positive,
            InsiderRegime::ClusteredSelling | InsiderRegime::Quiet => Tone::Muted,
        };
        let buy_ratings_tone = match r.analyst_crowding {
            AnalystCrowding::CrowdedBuy => Tone::Warning,
            AnalystCrowding::CrowdedSellHold => Tone::Positive,
            AnalystCrowding::Neutral => Tone::Plain,
            AnalystCrowding::Unrated => Tone::Muted,
        };
        let pe_tone = if r.pe_ttm.is_none() {
            Tone::Muted
        } else {
            match r.pe_valuation_band {
                Some(PercentileBand::BottomDecile | PercentileBand::BottomQuintile) => {
                    Tone::Positive
                }
                Some(PercentileBand::TopQuintile | PercentileBand::TopDecile) => Tone::Danger,
                _ => Tone::Plain,
            }
        };

        if compact_cards {
            let sig_tone = if r.flag_count > 0 {
                Tone::Symbol
            } else {
                Tone::Muted
            };
            let sig_label = plural(r.flag_count, "signal", "signals");
            let sym_part = theme.symbol(&r.symbol);
            let sig_part = theme.paint(sig_tone, &sig_label);
            let name_budget = theme
                .max_width()
                .saturating_sub(visible_width(&r.symbol) + visible_width(&sig_label) + 7);
            if name_budget >= 8 && !r.name.is_empty() {
                let name_fitted = truncate_display_width(&r.name, name_budget);
                let _ = writeln!(
                    out,
                    "{sym_part}  {}  ·  {sig_part}",
                    theme.muted(&name_fitted)
                );
            } else {
                let _ = writeln!(out, "{sym_part} · {sig_part}");
            }

            let card_metrics = vec![
                format!(
                    "{} {}",
                    theme.muted("Attn"),
                    theme.paint(attention_tone, &attention_raw)
                ),
                format!(
                    "{} {}",
                    theme.muted("News"),
                    theme.paint(news_tone, &news_raw)
                ),
                format!(
                    "{} {}",
                    theme.muted("Short"),
                    theme.paint(short_tone, &short_raw)
                ),
                format!(
                    "{} {}",
                    theme.muted("Ins"),
                    theme.paint(buys_tone, &buys_raw)
                ),
                format!(
                    "{} {}",
                    theme.muted("Buy"),
                    theme.paint(buy_ratings_tone, &buy_ratings_raw)
                ),
                format!("{} {}", theme.muted("P/E"), theme.paint(pe_tone, &pe_raw)),
            ];
            for line in wrap_styled_items(&card_metrics, "  ", "  ", "  ", theme.max_width()) {
                let _ = writeln!(out, "{line}");
            }
        } else {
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
                (attention_raw.as_str(), attention_tone),
                (news_raw.as_str(), news_tone),
                (short_raw.as_str(), short_tone),
                (buys_raw.as_str(), buys_tone),
                (buy_ratings_raw.as_str(), buy_ratings_tone),
                (pe_raw.as_str(), pe_tone),
            ];
            append_table_row(&mut out, "", SCAN_COLS, &cells, 2, theme);
        }

        if !r.empirical_flags.is_empty() {
            let max_item_w = theme.max_width().saturating_sub(6);
            let all_flags_fit = r
                .empirical_flags
                .iter()
                .all(|f| visible_width(&human_flag(f.as_str())) <= max_item_w);
            let prefix = theme.detail_line(2, "");
            if all_flags_fit {
                let styled_flags: Vec<String> = r
                    .empirical_flags
                    .iter()
                    .map(|f| style_flag(f.as_str(), &human_flag(f.as_str()), theme))
                    .collect();
                for flag_line in
                    wrap_styled_items(&styled_flags, "; ", &prefix, "     ", theme.max_width())
                {
                    let _ = writeln!(out, "{flag_line}");
                }
            } else {
                let avail = theme.max_width().saturating_sub(5).max(1);
                for (flag_idx, f) in r.empirical_flags.iter().enumerate() {
                    let label = human_flag(f.as_str());
                    for (line_idx, part) in wrap_plain_text(&label, avail, avail).iter().enumerate()
                    {
                        let lead = if flag_idx == 0 && line_idx == 0 {
                            prefix.as_str()
                        } else if line_idx == 0 {
                            "  •  "
                        } else {
                            "     "
                        };
                        let _ = writeln!(out, "{lead}{}", style_flag(f.as_str(), part, theme));
                    }
                }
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
                theme.max_width().saturating_sub(15),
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
    out.push('\n');
    append_wrapped_text(
        &mut out,
        "",
        "",
        "Percentiles compare each company with its own 90-day history.",
        theme,
        Tone::Muted,
    );
    append_wrapped_text(
        &mut out,
        "",
        "",
        "FINRA short-volume share is not short interest.",
        theme,
        Tone::Muted,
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
                    crate::stats::EmpiricalFlag::FinraShortTopDecile,
                    crate::stats::EmpiricalFlag::AnalystCrowdedBuy,
                    crate::stats::EmpiricalFlag::ValuationPeBottomQuintile5y,
                    crate::stats::EmpiricalFlag::ValuationPbBottomQuintile5y,
                    crate::stats::EmpiricalFlag::ValuationEvEbitdaBottomQuintile5y,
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
                    crate::stats::EmpiricalFlag::InsiderClusterBuying,
                    crate::stats::EmpiricalFlag::ValuationPbBottomQuintile5y,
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

    #[test]
    fn scan_narrow_viewports_40_and_60_stack_without_overflow_or_slicing() {
        let rows = vec![WatchlistScanRow {
            symbol: "ORCL".into(),
            name: "日本電信電話株式会社 Very Long International Corporation Name".into(),
            flag_count: 2,
            empirical_flags: vec![
                crate::stats::EmpiricalFlag::FinraShortTopDecile,
                crate::stats::EmpiricalFlag::AnalystCrowdedBuy,
            ],
            wiki_status: MetricStatus::Ok,
            wiki_90d_pctl: Some(20.0),
            news_vel_90d_pctl: Some(55.0),
            finra_short_90d_pctl: Some(94.0),
            insider_discretionary_buys_usd_90d: Some(3_480_000.0),
            analyst_buy_pct: Some(85.1),
            pe_ttm: Some(16.0),
            degraded_sources: vec![crate::service::DegradedSource {
                source_name: "seeking_alpha".into(),
                last_good_sync_utc: None,
                failure_kind: crate::service::SourceFailureKind::NetworkError,
            }],
            ..Default::default()
        }];

        for width in [40usize, 60, 116] {
            let rendered = render_scan(&rows, "flag_count", &Theme::plain().with_max_width(width));
            assert!(rendered.contains("ORCL"), "missing symbol at width {width}");
            assert!(
                rendered.contains("$3.48M"),
                "sliced buy number at {width}: {rendered}"
            );
            assert!(
                rendered.contains("85.1%"),
                "sliced pct at {width}: {rendered}"
            );
            assert!(
                rendered.contains("16.0"),
                "sliced P/E at {width}: {rendered}"
            );
            for line in rendered.lines() {
                assert!(
                    visible_width(line) <= width,
                    "scan overflow at width {width} (line width {}): {line}",
                    visible_width(line)
                );
            }
        }
    }
}
