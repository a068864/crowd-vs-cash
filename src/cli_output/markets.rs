use super::*;

pub(crate) fn render_markets(
    query: &str,
    markets: &[PredictionMarketCandidate],
    errors: &[SourceErrorRecord],
    show_urls: bool,
    theme: &Theme,
) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{}",
        theme.header(&format!("PREDICTION MARKETS — “{query}”"))
    );
    let _ = writeln!(
        out,
        "{}\n",
        theme.muted(&plural(markets.len(), "match", "matches"))
    );
    if markets.is_empty() {
        if errors.is_empty() {
            let _ = writeln!(out, "No active markets matched this search.");
            let _ = writeln!(out, "\n{}", theme.header("How to fix:"));
            let _ = writeln!(out, "  Try fewer words, a company name, or --venue all.");
        } else {
            let _ = writeln!(
                out,
                "{}",
                theme.warning("No matches were returned; the search was incomplete.")
            );
            let _ = writeln!(out, "\n{}", theme.header("How to fix:"));
            let _ = writeln!(out, "  Review the source warnings below, then retry.");
        }
    } else {
        let header = format!(
            "{} {}  {}  {}  {}",
            pad_right("#", 4, |s| theme.muted(s)),
            pad_right("Venue", 11, |s| theme.muted(s)),
            pad_left("YES", 12, |s| theme.muted(s)),
            pad_left("Volume", 13, |s| theme.muted(s)),
            pad_right("End date", 22, |s| theme.muted(s)),
        );
        let _ = writeln!(out, "{header}");
        let _ = writeln!(out, "{}", theme.divider(69));
    }
    for (i, m) in markets.iter().enumerate() {
        if i > 0 {
            let _ = writeln!(out);
        }
        let idx_str = format!("{}.", i + 1);
        let yes_str = fmt_opt_probability(m.yes_prob);
        let vol_str = fmt_opt_compact_usd(m.volume_usd);
        let end_str = m
            .end_date
            .as_deref()
            .map_or_else(|| MISSING.to_string(), fmt_timestamp);

        let row1 = format!(
            "{} {}  {}  {}  {}",
            pad_right(&idx_str, 4, |s| theme.muted(s)),
            pad_right(human_venue(&m.venue), 11, |s| theme.plain_text(s)),
            pad_left(&yes_str, 12, |s| match m.yes_prob {
                None => theme.muted(s),
                Some(p) if p >= 0.90 || p <= 0.10 => theme.warning(s),
                _ => theme.symbol(s),
            }),
            pad_left(&vol_str, 13, |s| match m.volume_usd {
                None => theme.muted(s),
                Some(v) if v >= 1_000_000.0 => theme.positive(s),
                Some(0.0) => theme.muted(s),
                _ => theme.plain_text(s),
            }),
            pad_right(&end_str, 22, |s| theme.muted(s)),
        );
        let _ = writeln!(out, "{row1}");

        let title_w = theme.max_width().saturating_sub(5);
        let title_wrapped = wrap_plain_text(&m.title, title_w, title_w);
        for (line_idx, part) in title_wrapped.iter().enumerate() {
            if line_idx == 0 {
                let _ = writeln!(out, "{}", theme.detail_line(2, &theme.symbol(part)));
            } else {
                let _ = writeln!(out, "     {}", theme.symbol(part));
            }
        }

        let mut signals = Vec::new();
        if let Some(volume) = m.signals.volume_24h {
            signals.push(format!("24h volume: {}", fmt_opt_compact_usd(Some(volume))));
        }
        if let Some(change) = m.signals.price_change_24h {
            let pp = change * 100.0;
            let text = format!("24h move: {pp:+.1} pp");
            if pp.abs() >= 5.0 {
                signals.push(if pp > 0.0 {
                    theme.positive(&text)
                } else {
                    theme.danger(&text)
                });
            } else {
                signals.push(text);
            }
        }
        if let Some(spread) = m.signals.bid_ask_spread
            && spread > 0.10
        {
            signals.push(theme.warning(&format!("Wide spread {:.1} pp", spread * 100.0)));
        }
        if let Some(days) = m.signals.days_to_close {
            let close_txt = format!("closes in {days}d");
            signals.push(if days <= 3 {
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
        let _ = writeln!(
            out,
            "     {}",
            theme.muted(&format!("Contract ID: {}", m.external_id))
        );
        append_url_line(&mut out, "   ", m.url.as_deref(), show_urls, theme);
        if let Some(via) = &m.matched_query {
            let _ = writeln!(out, "     {}", theme.muted(&format!("Matched via: {via}")));
        }
    }
    if markets
        .iter()
        .any(|m| m.venue.eq_ignore_ascii_case("kalshi"))
    {
        let _ = writeln!(
            out,
            "\n{}",
            theme.muted(
                "Note: Kalshi volumes report payout notional ($1/contract), not cash premium traded."
            )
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
            append_wrapped_text(out, "  - ", "    ", title, theme, |s| theme.symbol(s));
            let delta = json_f64(tbl.cell(row, "delta_7d_pp"));
            let delta_str = fmt_opt_pp(delta);
            let _ = writeln!(
                out,
                "    {} · {} · YES {} · 7d {}",
                theme.muted(human_venue(json_str(tbl.cell(row, "venue")))),
                human_flag(json_str(tbl.cell(row, "relation"))),
                theme.symbol(&fmt_opt_pct(json_f64(tbl.cell(row, "yes_prob_pct")))),
                style_signed_change(delta, &delta_str, theme)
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
            signals: crate::sources::polymarket::MarketSignals {
                implied_probability: Some(0.5),
                bid_ask_spread: Some(0.20),
                price_change_24h: Some(-0.003),
                volume_24h: Some(24_000.0),
                days_to_close: Some(25),
            },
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
