use super::*;

const MARKETS_COLS: &[Col] = &[
    Col::left("#", 3),
    Col::left("Venue", 11),
    Col::right("YES", 12),
    Col::right("Volume", 13),
    Col::left("End date", 22),
];

pub(crate) fn render_markets(
    query: &str,
    markets: &[PredictionMarketCandidate],
    errors: &[SourceErrorRecord],
    show_urls: bool,
    theme: &Theme,
) -> String {
    let mut out = String::new();
    append_wrapped_text(
        &mut out,
        "",
        "",
        &format!("PREDICTION MARKETS — “{query}”"),
        theme,
        Tone::Header,
    );
    let _ = writeln!(
        out,
        "{}\n",
        theme.muted(&plural(markets.len(), "match", "matches"))
    );
    let compact_cards = theme.max_width() < 69;
    if markets.is_empty() {
        if errors.is_empty() {
            append_wrapped_text(
                &mut out,
                "",
                "",
                "No active markets matched this search.",
                theme,
                Tone::Plain,
            );
            let _ = writeln!(out, "\n{}", theme.header("How to fix:"));
            append_wrapped_text(
                &mut out,
                "  ",
                "  ",
                "Try fewer words, a company name, or --venue all.",
                theme,
                Tone::Plain,
            );
        } else {
            append_wrapped_text(
                &mut out,
                "",
                "",
                "No matches were returned; the search was incomplete.",
                theme,
                Tone::Warning,
            );
            let _ = writeln!(out, "\n{}", theme.header("How to fix:"));
            append_wrapped_text(
                &mut out,
                "  ",
                "  ",
                "Review the source warnings below, then retry.",
                theme,
                Tone::Plain,
            );
        }
    } else if compact_cards {
        let _ = writeln!(out, "{}", theme.divider(theme.max_width()));
    } else {
        append_table_header(&mut out, "", MARKETS_COLS, 2, 69, theme);
    }
    for (i, m) in markets.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let idx_str = format!("{}.", i + 1);
        let yes_str = fmt_opt_probability(m.yes_prob);
        let vol_str = fmt_opt_compact_usd(m.volume_usd);
        let end_str = m
            .end_date
            .as_deref()
            .map_or_else(|| MISSING.to_string(), fmt_timestamp);
        let yes_tone = if m.yes_prob.is_none() {
            Tone::Muted
        } else if m.signals.is_extreme_prob {
            Tone::Warning
        } else {
            Tone::Symbol
        };
        let vol_tone = if m.volume_usd.is_none() {
            Tone::Muted
        } else if m.signals.is_high_volume {
            Tone::Positive
        } else if m.volume_usd == Some(0.0) {
            Tone::Muted
        } else {
            Tone::Plain
        };

        if compact_cards {
            let _ = writeln!(
                out,
                "  {} {}",
                theme.muted(&idx_str),
                human_venue(&m.venue)
            );
            let card_metrics = vec![
                format!("{} {}", theme.muted("YES"), theme.paint(yes_tone, &yes_str)),
                format!("{} {}", theme.muted("Vol"), theme.paint(vol_tone, &vol_str)),
                format!("{} {}", theme.muted("End"), theme.muted(&end_str)),
            ];
            for line in wrap_styled_items(&card_metrics, "  ", "     ", "     ", theme.max_width()) {
                let _ = writeln!(out, "{line}");
            }
        } else {
            let cells = [
                (idx_str.as_str(), Tone::Muted),
                (human_venue(&m.venue), Tone::Plain),
                (yes_str.as_str(), yes_tone),
                (vol_str.as_str(), vol_tone),
                (end_str.as_str(), Tone::Muted),
            ];
            append_table_row(&mut out, "", MARKETS_COLS, &cells, 2, theme);
        }
        append_detail_wrapped(&mut out, &m.title, Tone::Symbol, theme);

        let mut signals = Vec::new();
        if let Some(volume) = m.signals.volume_24h {
            signals.push(format!("24h volume: {}", fmt_opt_compact_usd(Some(volume))));
        }
        if let Some(pp) = m.signals.price_change_24h_pp {
            let text = format!("24h move: {pp:+.1} pp");
            if m.signals.is_sharp_move_24h {
                signals.push(theme.paint(
                    tone_from_signal(crate::stats::classify_signed_tone(Some(pp))),
                    &text,
                ));
            } else {
                signals.push(text);
            }
        }
        if m.signals.is_wide_spread
            && let Some(spread_pp) = m.signals.bid_ask_spread_pp
        {
            signals.push(theme.warning(&format!("Wide spread {spread_pp:.1} pp")));
        }
        if let Some(days) = m.signals.days_to_close {
            let close_txt = format!("closes in {days}d");
            signals.push(if m.signals.closing_soon {
                theme.warning(&close_txt)
            } else {
                close_txt
            });
        }
        if m.sibling_count > 0 {
            signals.push(theme.muted(&format!("+{} siblings", m.sibling_count)));
        }
        if !signals.is_empty() {
            for sig_line in wrap_styled_items(&signals, " · ", "     ", "     ", theme.max_width())
            {
                let _ = writeln!(out, "{sig_line}");
            }
        }
        append_wrapped_text(
            &mut out,
            "     ",
            "     ",
            &format!("Contract ID: {}", m.external_id),
            theme,
            Tone::Muted,
        );
        append_url_line(&mut out, "   ", m.url.as_deref(), show_urls, theme);
        if let Some(via) = &m.matched_query {
            append_wrapped_text(
                &mut out,
                "     ",
                "     ",
                &format!("Matched via: {via}"),
                theme,
                Tone::Muted,
            );
        }
    }
    if markets
        .iter()
        .any(|m| m.venue.eq_ignore_ascii_case("kalshi"))
    {
        out.push('\n');
        append_wrapped_text(
            &mut out,
            "",
            "",
            "Note: Kalshi volumes report payout notional ($1/contract), not cash premium traded.",
            theme,
            Tone::Muted,
        );
    }
    append_source_errors(&mut out, errors, theme);
    out
}

pub(super) fn human_venue(venue: &str) -> &str {
    let trimmed = venue.trim();
    if trimmed.eq_ignore_ascii_case("polymarket") {
        "Polymarket"
    } else if trimmed.eq_ignore_ascii_case("kalshi") {
        "Kalshi"
    } else {
        venue
    }
}

pub(super) fn render_prediction_markets(
    out: &mut String,
    pm: &PredictionMarketsStats,
    show_urls: bool,
    theme: &Theme,
) {
    append_section_header(out, "PREDICTION MARKETS", Some(pm.status), None, theme);
    if let Some(tbl) = &pm.contracts {
        for row in &tbl.rows {
            let title = json_str(tbl.cell(row, "title"));
            append_wrapped_text(out, "  - ", "    ", title, theme, Tone::Symbol);
            let delta = json_f64(tbl.cell(row, "delta_7d_pp"));
            let delta_str = fmt_opt_pp(delta);
            let thin = tbl
                .cell(row, "thin_or_context_only")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let thin_badge = if thin {
                format!(" · {}", theme.warning("[THIN / CONTEXT ONLY]"))
            } else {
                String::new()
            };
            let _ = writeln!(
                out,
                "    {} · {} · YES {} · 7d {}{thin_badge}",
                theme.muted(human_venue(json_str(tbl.cell(row, "venue")))),
                human_flag(json_str(tbl.cell(row, "relation"))),
                theme.symbol(&fmt_opt_pct(json_f64(tbl.cell(row, "yes_prob_pct")))),
                style_signal(
                    Some(crate::stats::classify_signed_tone(delta)),
                    &delta_str,
                    theme,
                )
            );
            let _ = writeln!(
                out,
                "    {}",
                theme.muted(&format!(
                    "Contract ID: {}",
                    json_str(tbl.cell(row, "external_id"))
                ))
            );
            append_url_line(
                out,
                "    ",
                tbl.cell(row, "url").and_then(Value::as_str),
                show_urls,
                theme,
            );
        }
    } else {
        let _ = writeln!(out, "  {}", theme.muted("No linked contracts."));
        if let Some(reason) = pm.reason.as_deref()
            && !reason.starts_with("no prediction markets linked")
        {
            append_reason(out, Some(reason), theme);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_market_search_distinguishes_no_matches_from_failed_sources() {
        let output = render_markets("missing", &[], &[], false, &Theme::plain());
        assert!(output.contains("No active markets matched"));
        assert!(output.contains("--venue all"));

        let errors = [SourceErrorRecord::new("polymarket", "HTTP 500")];
        let output = render_markets("missing", &[], &errors, false, &Theme::plain());
        assert!(output.contains("the search was incomplete"));
        assert!(output.contains("Polymarket: Refresh failed"));
        assert!(!output.contains("No active markets matched"));
    }

    #[test]
    fn market_search_renders_objective_signals_and_omitted_siblings() {
        let markets = [PredictionMarketCandidate {
            venue: "polymarket".to_string(),
            external_id: "contract-1".to_string(),
            title: "Fed cut".to_string(),
            yes_prob: Some(0.5),
            volume_usd: Some(100_000.0),
            end_date: None,
            url: Some("https://polymarket.com/event/fed-cut".to_string()),
            matched_query: None,
            signals: crate::sources::polymarket::MarketSignals::from_raw(
                Some(0.5),
                Some(0.20),
                Some(-0.003),
                Some(24_000.0),
                Some(25),
                Some(100_000.0),
            ),
            sibling_count: 2,
        }];
        let hidden = render_markets("Fed", &markets, &[], false, &Theme::plain());
        assert!(hidden.contains("Polymarket"));
        assert!(!hidden.contains("1.   polymarket"));
        assert!(!hidden.contains("cvc link "));
        assert!(hidden.contains("24h volume: $24.00K"));
        assert!(hidden.contains("24h move: -0.3 pp"));
        assert!(hidden.contains("Wide spread 20.0 pp"));
        assert!(hidden.contains("closes in 25d"));
        assert!(hidden.contains("+2 siblings"));
        assert!(!hidden.contains("URL:"));

        let shown = render_markets("Fed", &markets, &[], true, &Theme::plain());
        assert!(shown.contains("   URL: https://polymarket.com/event/fed-cut\n"));
    }

    #[test]
    fn market_search_omits_link_hint_and_displays_capitalized_venues() {
        let markets = [
            PredictionMarketCandidate {
                venue: "polymarket".to_string(),
                external_id: "contract-1".to_string(),
                title: "Will BTC reach $100,000?".to_string(),
                yes_prob: Some(0.5),
                volume_usd: Some(1_000.0),
                end_date: None,
                url: None,
                matched_query: None,
                signals: Default::default(),
                sibling_count: 0,
            },
            PredictionMarketCandidate {
                venue: "kalshi".to_string(),
                external_id: "OAIAGI-26".to_string(),
                title: "Will OpenAI announce AGI?".to_string(),
                yes_prob: Some(0.03),
                volume_usd: Some(400_000.0),
                end_date: None,
                url: None,
                matched_query: None,
                signals: Default::default(),
                sibling_count: 0,
            },
        ];
        let output = render_markets("bitcoin", &markets, &[], false, &Theme::plain());
        assert!(output.contains("Polymarket"));
        assert!(output.contains("Kalshi"));
        assert!(!output.contains("cvc link "));
        assert!(!output.contains("Link a market"));
        assert!(output.contains("Contract ID: contract-1"));
        assert!(output.contains("Contract ID: OAIAGI-26"));
        assert!(
            output.contains("payout notional"),
            "Kalshi search output must disclose payout notional volume semantics: {output}"
        );
    }
}
