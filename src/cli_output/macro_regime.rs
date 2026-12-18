use super::*;

pub(crate) fn render_macro_with_options(
    r: &MacroRegimeReport,
    show_urls: bool,
    section: Option<MacroSection>,
    compact: bool,
    theme: &Theme,
) -> String {
    let mut out = String::new();
    // Decorative leading blank line is TTY-only; piped output starts clean.
    if theme.is_tty() {
        let _ = writeln!(out);
    }
    let _ = writeln!(out, "{}", theme.header("US MACRO DASHBOARD"));
    let _ = writeln!(
        out,
        "{}",
        theme.muted(&format!("As of {}", fmt_timestamp(&r.as_of_utc)))
    );
    append_data_status(
        &mut out,
        r.data_completeness.readiness,
        (
            r.data_completeness.missing_count,
            r.data_completeness.thin_count,
            r.data_completeness.suspect_count,
        ),
        &r.source_errors,
        false,
        theme,
    );
    append_confidence_cap(
        &mut out,
        &r.data_completeness.confidence_cap,
        &r.data_completeness.cap_reasons,
        theme,
    );
    let _ = writeln!(out, "{}", theme.divider(theme.max_width().min(108)));

    // Regime & Divergence Synthesis Banner (always shown right below Data status)
    let show_flag_lists = compact || section == Some(MacroSection::Flags);
    let has_flag_lists =
        !r.synthesis.extreme_flags.is_empty() || !r.synthesis.divergence_flags.is_empty();
    if !r.synthesis.banner_lines.is_empty() || (show_flag_lists && has_flag_lists) {
        let _ = writeln!(out, "\n{}", theme.header("REGIME & DIVERGENCE BANNER"));
        append_macro_banner(&mut out, &r.synthesis.banner_lines, theme);
        if show_flag_lists {
            if !r.synthesis.extreme_flags.is_empty() {
                let _ = writeln!(
                    out,
                    "\n{}",
                    theme.warning("EXTREME FLAGS (<=10th / >=90th 52w pctl)")
                );
                for flag in &r.synthesis.extreme_flags {
                    append_wrapped_bullet(&mut out, "  - ", "    ", flag, theme);
                }
            }
            if !r.synthesis.divergence_flags.is_empty() {
                let _ = writeln!(out, "\n{}", theme.warning("CROSS-SOURCE DIVERGENCES"));
                for flag in &r.synthesis.divergence_flags {
                    append_wrapped_bullet(&mut out, "  - ", "    ", flag, theme);
                }
            }
        }
    }

    if let Some(diag) = &r.macro_diagnostics {
        append_macro_diagnostics(&mut out, diag, theme);
    }

    // Historical Diff block when --diff 7d|30d was requested
    if let Some(diff) = &r.historical_diff {
        let _ = writeln!(
            out,
            "\n{} · {}",
            theme.header("HISTORICAL DIFF"),
            theme.muted(&format!(
                "trailing {} (vs. ~{})",
                diff.window, diff.target_date
            ))
        );
        if diff.fred_changes.is_empty() && diff.cot_changes.is_empty() {
            let _ = writeln!(
                out,
                "  {}",
                theme.muted("No prior observations within lookback window to compare.")
            );
        } else {
            let label_w = diff
                .fred_changes
                .iter()
                .map(|fc| visible_width(&fc.label))
                .chain(
                    diff.cot_changes
                        .iter()
                        .map(|cc| visible_width(&cc.market_name)),
                )
                .max()
                .unwrap_or(24)
                .clamp(24, 38);
            for fc in &diff.fred_changes {
                let delta_str = match fc.unit.as_str() {
                    "%" | "pp" => format!("{} pp", fmt_signed_f64_commas(fc.delta, 2)),
                    "persons" if fc.delta.is_finite() => fmt_signed_i64(round_f64_i64(fc.delta)),
                    "persons" => MISSING.to_string(),
                    "USD bn" => format!("{} bn", fmt_signed_f64_commas(fc.delta, 1)),
                    "USD tn" => format!("{} tn", fmt_signed_f64_commas(fc.delta, 2)),
                    "bps" => format!("{} bps", fmt_signed_f64_commas(fc.delta, 1)),
                    _ => fmt_signed_f64_commas(fc.delta, 2),
                };
                let delta_tone =
                    tone_from_signal(crate::stats::classify_signed_tone(Some(fc.delta)));
                let dates = format!("({} -> {})", fc.prior_date, fc.latest_date);
                if visible_width(&fc.label) <= label_w {
                    out.push_str("  ");
                    theme.write_painted(&mut out, Tone::Muted, "[FRED]");
                    out.push(' ');
                    write_padded(&mut out, &fc.label, label_w, false, theme, Tone::Plain);
                    out.push(' ');
                    write_padded(&mut out, &delta_str, 12, true, theme, delta_tone);
                    out.push_str("  ");
                    theme.write_painted(&mut out, Tone::Muted, &dates);
                    out.push('\n');
                } else {
                    let _ = writeln!(out, "  {} {}", theme.muted("[FRED]"), fc.label);
                    let _ = writeln!(
                        out,
                        "{}",
                        theme.detail_line(
                            2,
                            &format!(
                                "{}  {}",
                                theme.paint(delta_tone, &delta_str),
                                theme.muted(&dates)
                            )
                        )
                    );
                }
            }
            for cc in &diff.cot_changes {
                let contracts = fmt_opt_signed_contracts(Some(cc.net_contracts_delta));
                let delta_tone = tone_from_signal(crate::stats::classify_signed_tone(Some(
                    cc.net_contracts_delta,
                )));
                let oi_note = format!(
                    "({:+.1} pp OI; {} -> {})",
                    cc.net_pct_oi_delta_pp, cc.prior_date, cc.latest_date
                );
                if visible_width(&cc.market_name) <= label_w {
                    out.push_str("  ");
                    theme.write_painted(&mut out, Tone::Muted, "[COT] ");
                    out.push(' ');
                    write_padded(
                        &mut out,
                        &cc.market_name,
                        label_w,
                        false,
                        theme,
                        Tone::Plain,
                    );
                    out.push(' ');
                    write_padded(&mut out, &contracts, 21, true, theme, delta_tone);
                    out.push(' ');
                    theme.write_painted(&mut out, Tone::Muted, &oi_note);
                    out.push('\n');
                } else {
                    let _ = writeln!(out, "  {} {}", theme.muted("[COT] "), cc.market_name);
                    out.push_str("  ");
                    theme.write_painted(&mut out, Tone::Muted, "└─ ");
                    write_padded(&mut out, &contracts, 21, true, theme, delta_tone);
                    out.push(' ');
                    theme.write_painted(&mut out, Tone::Muted, &oi_note);
                    out.push('\n');
                }
            }
        }
    }

    if compact {
        append_catalysts_footer(&mut out, &r.upcoming_catalysts, theme);
        append_source_errors(&mut out, &r.source_errors, theme);
        return out;
    }

    let show_odds = section.is_none() || section == Some(MacroSection::Odds);
    let show_cot = section.is_none() || section == Some(MacroSection::Cot);
    let show_fred = section.is_none() || section == Some(MacroSection::Fred);
    let show_news = section.is_none() || section == Some(MacroSection::News);

    if show_odds {
        let _ = writeln!(out, "\n{}", theme.header("PREDICTION MARKETS"));
        let as_of_date = r
            .as_of_utc
            .get(..10)
            .and_then(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok());
        let is_expired_end = |end_date: Option<&str>| -> bool {
            let Some(today) = as_of_date else {
                return false;
            };
            end_date
                .and_then(|raw| raw.trim().get(..10))
                .and_then(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
                .is_some_and(|d| d < today)
        };
        let active_fed_path: Vec<_> = r
            .implied_fed_path
            .iter()
            .filter(|m| {
                !as_of_date
                    .is_some_and(|today| crate::stats::is_fomc_meeting_past(&m.meeting, today))
            })
            .collect();
        if !active_fed_path.is_empty() {
            let _ = writeln!(out, "  {}", theme.symbol("Implied Fed Path (normalized)"));
            for m in active_fed_path {
                let cut_s = fmt_pct(m.cut_prob_pct);
                let hold_s = fmt_pct(m.hold_prob_pct);
                let hike_s = fmt_pct(m.hike_prob_pct);
                let _ = writeln!(
                    out,
                    "    {}   Cut {} · Hold {} · Hike {} ({})",
                    theme.symbol(&m.meeting),
                    theme.paint(
                        tone_from_fed_col(
                            m.dominant_outcome,
                            FedDominantOutcome::Cut,
                            m.cut_prob_pct,
                        ),
                        &cut_s
                    ),
                    theme.paint(
                        tone_from_fed_col(
                            m.dominant_outcome,
                            FedDominantOutcome::Hold,
                            m.hold_prob_pct,
                        ),
                        &hold_s
                    ),
                    theme.paint(
                        tone_from_fed_col(
                            m.dominant_outcome,
                            FedDominantOutcome::Hike,
                            m.hike_prob_pct,
                        ),
                        &hike_s
                    ),
                    theme.muted(&plural(m.contract_count, "contract", "contracts"))
                );
            }
        }
        let active_cross_venue: Vec<_> = r
            .cross_venue_markets
            .iter()
            .filter(|m| !is_expired_end(m.end_date.as_deref()))
            .collect();
        let active_raw_markets: Vec<_> = r
            .polymarket_macro
            .iter()
            .chain(&r.kalshi_macro)
            .filter(|m| !is_expired_end(m.end_date.as_deref()))
            .collect();
        if !active_cross_venue.is_empty() {
            for (category, _) in MACRO_MARKET_CATEGORIES {
                let markets: Vec<_> = active_cross_venue
                    .iter()
                    .copied()
                    .filter(|m| m.category == *category)
                    .collect();
                if markets.is_empty() {
                    continue;
                }
                let _ = writeln!(out, "\n  {}", theme.symbol(category));
                for m in markets {
                    append_wrapped_text(
                        &mut out,
                        "    ",
                        "    ",
                        &sanitize_market_title(&m.title),
                        theme,
                        Tone::Symbol,
                    );
                    let first_prefix = theme.detail_line(4, "");
                    if let Some(spread) = m.spread_pp {
                        let spread_s = format!("{spread:.1} pp");
                        let spread_styled = if m.is_wide_spread {
                            theme.warning(&spread_s)
                        } else {
                            theme.muted(&spread_s)
                        };
                        let vol_str = match (m.polymarket_volume_usd, m.kalshi_notional_volume_usd)
                        {
                            (Some(pm), Some(km)) => format!(
                                "Poly {} / Kalshi {} notional",
                                fmt_opt_compact_usd(Some(pm)),
                                fmt_opt_compact_usd(Some(km))
                            ),
                            (Some(pm), None) => format!("Poly {}", fmt_opt_compact_usd(Some(pm))),
                            (None, Some(km)) => {
                                format!("Kalshi {} notional", fmt_opt_compact_usd(Some(km)))
                            }
                            (None, None) => {
                                format!("volume {}", fmt_opt_compact_usd(m.total_volume_usd))
                            }
                        };
                        let items = [
                            format!(
                                "Consensus YES {}",
                                theme.symbol(&format!("{:.1}%", m.consensus_prob_pct))
                            ),
                            format!("venue spread {spread_styled}"),
                            format!(
                                "Polymarket {:.1}% / Kalshi {:.1}%",
                                m.polymarket_prob_pct.unwrap_or(0.0),
                                m.kalshi_prob_pct.unwrap_or(0.0)
                            ),
                            vol_str,
                        ];
                        for line in wrap_styled_items(
                            &items,
                            " · ",
                            &first_prefix,
                            "       ",
                            theme.max_width(),
                        ) {
                            let _ = writeln!(out, "{line}");
                        }
                    } else {
                        let venues = m
                            .venues
                            .iter()
                            .map(|v| human_venue(v))
                            .collect::<Vec<_>>()
                            .join("/");
                        let vol_str = if let Some(km) = m.kalshi_notional_volume_usd {
                            format!("{} notional", fmt_opt_compact_usd(Some(km)))
                        } else {
                            fmt_opt_compact_usd(m.polymarket_volume_usd.or(m.total_volume_usd))
                        };
                        let items = [
                            theme.muted(&venues),
                            format!(
                                "YES {}",
                                theme.symbol(&format!("{:.1}%", m.consensus_prob_pct))
                            ),
                            format!("volume {vol_str}"),
                        ];
                        for line in wrap_styled_items(
                            &items,
                            " · ",
                            &first_prefix,
                            "       ",
                            theme.max_width(),
                        ) {
                            let _ = writeln!(out, "{line}");
                        }
                    }
                    for url in &m.urls {
                        append_url_line(&mut out, "      ", Some(url.as_str()), show_urls, theme);
                    }
                }
            }
        } else if active_raw_markets.is_empty() {
            let _ = writeln!(
                out,
                "  {}",
                theme.muted("Not available — no macro markets returned.")
            );
        } else {
            for (category, _) in MACRO_MARKET_CATEGORIES {
                let markets: Vec<_> = active_raw_markets
                    .iter()
                    .copied()
                    .filter(|m| m.matched_query.as_deref() == Some(*category))
                    .collect();
                if markets.is_empty() {
                    continue;
                }
                let _ = writeln!(out, "\n  {}", theme.symbol(category));
                for m in markets {
                    append_wrapped_text(
                        &mut out,
                        "    ",
                        "    ",
                        &sanitize_market_title(&m.title),
                        theme,
                        Tone::Symbol,
                    );
                    let detail = format!(
                        "{} · YES {} · volume {}",
                        theme.muted(human_venue(&m.venue)),
                        theme.symbol(&fmt_opt_probability(m.yes_prob)),
                        fmt_opt_compact_usd(m.volume_usd)
                    );
                    let _ = writeln!(out, "{}", theme.detail_line(4, &detail));
                    append_url_line(&mut out, "      ", m.url.as_deref(), show_urls, theme);
                }
            }
        }
    }

    if show_cot {
        if r.cftc_macro_cot.is_empty() {
            out.push('\n');
            append_wrapped_text(
                &mut out,
                "",
                "",
                "FUTURES POSITIONING · CFTC COT (Legacy + TFF / Disaggregated)",
                theme,
                Tone::Header,
            );
            append_wrapped_text(
                &mut out,
                "  ",
                "  ",
                "Not available — no cached CFTC reports.",
                theme,
                Tone::Muted,
            );
        } else {
            // Hoist shared metadata: when every contract shares one report date
            // and OK status with no caveats, say it once in the header instead
            // of repeating `Report date: … · OK` under every row.
            let first = &r.cftc_macro_cot[0];
            let uniform = first.as_of.is_some()
                && r.cftc_macro_cot
                    .iter()
                    .all(|c| c.status == MetricStatus::Ok && c.as_of == first.as_of);
            let header_meta = if uniform {
                format!(
                    " · As of {} [OK]",
                    fmt_timestamp(first.as_of.as_deref().unwrap_or(""))
                )
            } else {
                String::new()
            };
            let title = "FUTURES POSITIONING · CFTC COT (Legacy + TFF / Disaggregated)";
            if visible_width(title) + visible_width(&header_meta) <= theme.max_width() {
                let _ = writeln!(
                    out,
                    "\n{}{}",
                    theme.header(title),
                    theme.muted(&header_meta)
                );
            } else {
                out.push('\n');
                append_wrapped_text(&mut out, "", "", title, theme, Tone::Header);
                if !header_meta.is_empty() {
                    let meta_trimmed = header_meta.trim_start_matches(" · ");
                    append_wrapped_text(&mut out, "  ", "  ", meta_trimmed, theme, Tone::Muted);
                }
            }
            let market_w = r
                .cftc_macro_cot
                .iter()
                .map(|c| visible_width(&fmt_cot_market_name(&c.market_name)))
                .max()
                .unwrap_or(20)
                .clamp(18, 24);
            let cot_cols = [
                Col::left("Market", market_w),
                Col::right("Net contracts", 13),
                Col::right("% OI", 7),
                Col::right("4w change", 12),
                Col::right("52w percentile", 17),
                Col::left("Code", 6),
            ];
            let divider_w = market_w + 2 + 13 + 2 + 7 + 2 + 12 + 2 + 17 + 2 + 6;
            let compact_cot = theme.max_width() < divider_w + 2;
            if compact_cot {
                let _ = writeln!(
                    out,
                    "  {}",
                    theme.divider(theme.max_width().saturating_sub(2))
                );
            } else {
                append_table_header(&mut out, "  ", &cot_cols, 2, divider_w, theme);
            }

            for c in &r.cftc_macro_cot {
                let market = fmt_cot_market_name(&c.market_name);
                let net_str = c
                    .noncomm_net_contracts
                    .map_or_else(|| MISSING.to_string(), |v| fmt_signed_f64_commas(v, 0));
                let oi_str = fmt_opt_signed_pct(c.noncomm_net_pct_oi);
                let chg_str = c
                    .noncomm_net_4w_change_contracts
                    .map_or_else(|| MISSING.to_string(), |v| fmt_signed_f64_commas(v, 0));
                let pctl_str = fmt_pctl_bar(c.percentile_52w);
                let net_tone = if c.noncomm_net_contracts.is_none() {
                    Tone::Muted
                } else {
                    Tone::Plain
                };
                let oi_tone =
                    tone_from_signal(crate::stats::classify_signed_tone(c.noncomm_net_pct_oi));
                let chg_tone = tone_from_signal(crate::stats::classify_signed_tone(
                    c.noncomm_net_4w_change_contracts,
                ));
                let pctl_tone = tone_from_macro_band(c.percentile_band);

                if compact_cot {
                    append_wrapped_text(
                        &mut out,
                        "  ",
                        "  ",
                        &format!("{market} ({})", c.contract_code),
                        theme,
                        Tone::Symbol,
                    );
                    let card_items = vec![
                        format!("{} {}", theme.muted("Net"), theme.paint(net_tone, &net_str)),
                        format!("{} {}", theme.muted("OI"), theme.paint(oi_tone, &oi_str)),
                        format!("{} {}", theme.muted("4w"), theme.paint(chg_tone, &chg_str)),
                        format!(
                            "{} {}",
                            theme.muted("52w"),
                            theme.paint(pctl_tone, &pctl_str)
                        ),
                    ];
                    let first_prefix = theme.detail_line(2, "");
                    for line in wrap_styled_items(
                        &card_items,
                        " · ",
                        &first_prefix,
                        "     ",
                        theme.max_width(),
                    ) {
                        let _ = writeln!(out, "{line}");
                    }
                } else {
                    let market_fit = visible_width(&market) <= market_w;
                    let cells = [
                        (
                            if market_fit { market.as_str() } else { "" },
                            if market_fit {
                                Tone::Symbol
                            } else {
                                Tone::Plain
                            },
                        ),
                        (net_str.as_str(), net_tone),
                        (oi_str.as_str(), oi_tone),
                        (chg_str.as_str(), chg_tone),
                        (pctl_str.as_str(), pctl_tone),
                        (c.contract_code.as_str(), Tone::Muted),
                    ];
                    append_table_row(&mut out, "  ", &cot_cols, &cells, 2, theme);
                    if !market_fit {
                        let _ = writeln!(out, "{}", theme.detail_line(2, &theme.symbol(&market)));
                    }
                }

                if let (Some(fast_lbl), Some(slow_lbl), Some(fast_pct), Some(slow_pct)) = (
                    c.fast_money_label.as_deref(),
                    c.slow_money_label.as_deref(),
                    c.fast_money_net_pct_oi,
                    c.slow_money_net_pct_oi,
                ) {
                    let div_note = c.fast_vs_slow_divergence_pp.map_or_default(|d| {
                        let note = format!("{d:+.1} pp");
                        if c.fast_slow_divergence_elevated {
                            format!(" · {}", theme.warning(&note))
                        } else {
                            format!(" · {note}")
                        }
                    });
                    let split_text = format!(
                        "Split: {fast_lbl} {fast_pct:+.1}% OI vs. {slow_lbl} {slow_pct:+.1}% OI{div_note}"
                    );
                    if visible_width(&split_text) + 5 <= theme.max_width() {
                        let _ = writeln!(out, "{}", theme.detail_line(2, &split_text));
                    } else {
                        let plain_split = format!(
                            "Split: {fast_lbl} {fast_pct:+.1}% OI vs. {slow_lbl} {slow_pct:+.1}% OI{}",
                            c.fast_vs_slow_divergence_pp
                                .map_or_default(|d| format!(" · {d:+.1} pp"))
                        );
                        append_detail_wrapped(&mut out, &plain_split, Tone::Plain, theme);
                    }
                }
                if (!uniform || c.as_of != first.as_of || c.status != MetricStatus::Ok)
                    && let Some(date) = &c.as_of
                {
                    let _ = writeln!(
                        out,
                        "     {}",
                        theme.muted(&format!(
                            "Report date: {} · {}",
                            fmt_timestamp(date),
                            metric_status(c.status)
                        ))
                    );
                }
                append_reason(&mut out, c.reason.as_deref(), theme);
            }
        }
    }

    if show_fred {
        let _ = writeln!(
            out,
            "\n{}",
            theme.header("MACRO INDICATORS (FRED + DERIVED)")
        );
        if r.fred_macro.is_empty() && r.treasury_daily.is_empty() {
            let _ = writeln!(
                out,
                "  {}",
                theme.muted("Not available — no FRED observations.")
            );
        } else {
            // Daily Fiscal Data series share the MACRO INDICATORS table so
            // weekly TGA and daily TGA compare in one grid instead of a
            // second 5-column header for 2 rows.
            let ind_w = append_fred_table_header(
                &mut out,
                r.fred_macro.iter().chain(r.treasury_daily.iter()),
                theme,
            );
            let mut category = "";
            for series in &r.fred_macro {
                if series.category != category {
                    category = &series.category;
                    let _ = writeln!(out, "\n  {}", theme.symbol(category));
                }
                append_fred_series_row(&mut out, series, ind_w, theme);
                if series.show_13w_change
                    && let Some(c13) = series.change_13w
                {
                    let c13_str = format!("{} USD bn", fmt_signed_f64_commas(c13, 1));
                    let _ = writeln!(
                        out,
                        "{}",
                        theme.detail_line(
                            4,
                            &format!(
                                "{} {}",
                                theme.muted("13w Net Liquidity change:"),
                                style_signal(series.change_13w_tone, &c13_str, theme)
                            )
                        )
                    );
                }
            }
            if !r.treasury_daily.is_empty() {
                let _ = writeln!(
                    out,
                    "\n  {}",
                    theme.symbol("Liquidity — daily (Fiscal Data)")
                );
                for series in &r.treasury_daily {
                    append_fred_series_row(&mut out, series, ind_w, theme);
                }
            }
        }
    }

    if show_news {
        let _ = writeln!(out, "\n{}", theme.header("MACRO HEADLINES"));
        let mut wrote_velocity_context = false;
        if let Some(nv) = &r.macro_news_velocity {
            if !nv.theme_surges.is_empty() {
                let tags = nv
                    .theme_surges
                    .iter()
                    .take(4)
                    .map(|s| match s.ratio_to_30d_avg {
                        Some(ratio) => format!("{} {:.1}x 30d avg", s.theme, ratio),
                        None => format!("{} {}", s.theme, s.clusters_3d),
                    })
                    .collect::<Vec<_>>()
                    .join(" · ");
                kv(&mut out, "  ", "Narrative surges (3d)", &tags, theme);
                wrote_velocity_context = true;
            }
            if let Some(reason) = &nv.reason {
                let _ = writeln!(
                    out,
                    "  {}",
                    theme.muted(&format!("Velocity note: {}", capitalize_first(reason)))
                );
                wrote_velocity_context = true;
            }
        }
        let inputs: Vec<HeadlineInput<'_>> = r
            .macro_headlines
            .iter()
            .map(|h| HeadlineInput {
                date: Some(h.date.as_str()),
                source: Some(h.source.as_str()),
                title: h.text.as_str(),
                url: None,
            })
            .collect();
        if append_formatted_headlines(&mut out, &inputs, None, false, theme) == 0
            && !wrote_velocity_context
        {
            let _ = writeln!(out, "  {}", theme.muted(MISSING));
        }
    }

    if section != Some(MacroSection::Flags) {
        append_catalysts_footer(&mut out, &r.upcoming_catalysts, theme);
    }
    append_source_errors(&mut out, &r.source_errors, theme);
    if !r.optional_enhancers_inactive.is_empty() {
        let _ = writeln!(
            out,
            "\n{}",
            theme.warning("OPTIONAL SOURCES NOT CONFIGURED")
        );
        for source in &r.optional_enhancers_inactive {
            append_wrapped_text(
                &mut out,
                "  - ",
                "    ",
                &capitalize_first(source),
                theme,
                Tone::Plain,
            );
        }
    }
    out
}

fn fred_cols(ind_w: usize) -> [Col; 5] {
    [
        Col::left("Indicator", ind_w),
        Col::right("Latest", 11),
        Col::right("As of", 11),
        Col::right("4w change", 14),
        Col::right("52w percentile", 17),
    ]
}

pub(super) fn append_fred_table_header<'a>(
    out: &mut String,
    series: impl Iterator<Item = &'a FredSeriesSummary>,
    theme: &Theme,
) -> usize {
    const FRED_FIXED_COLS: usize = 2 + 2 + 11 + 2 + 11 + 2 + 14 + 2 + 17;
    if theme.max_width() < 76 {
        let _ = writeln!(
            out,
            "  {}",
            theme.divider(theme.max_width().saturating_sub(2))
        );
        return 0;
    }
    let max_ind_w = theme.max_width().saturating_sub(FRED_FIXED_COLS);
    let ind_w = series
        .map(|s| visible_width(&format!("{} ({})", s.label, s.unit)))
        .filter(|&w| w <= max_ind_w)
        .max()
        .unwrap_or(42)
        .clamp(max_ind_w.min(42), max_ind_w);
    let divider_w = FRED_FIXED_COLS + ind_w - 2;
    append_table_header(out, "  ", &fred_cols(ind_w), 2, divider_w, theme);
    ind_w
}

fn tone_from_level_band(band: &str) -> Tone {
    match band {
        "recession_trigger_active"
        | "stressed"
        | "distress"
        | "very_restrictive"
        | "restrictive"
        | "inverted"
        | "unanchored_upside"
        | "funding_pressure"
        | "panic"
        | "elevated"
        | "backwardation" => Tone::Danger,
        "watch_cooling" | "tighter_than_avg" | "flat" => Tone::Warning,
        "benign" | "tight" | "loose" | "accommodative" | "abundant" | "complacent"
        | "steep_contango" => Tone::Positive,
        _ => Tone::Muted,
    }
}

pub(super) fn append_fred_series_row(
    out: &mut String,
    series: &FredSeriesSummary,
    ind_w: usize,
    theme: &Theme,
) {
    let label = format!("{} ({})", series.label, series.unit);
    let latest = format_fred_latest(series);
    let change = format_fred_change(series);
    let pctl = fmt_pctl_bar(series.percentile_52w);

    if ind_w > 0 && visible_width(&label) <= ind_w {
        let cells = [
            (label.as_str(), Tone::Plain),
            (latest.as_str(), Tone::Plain),
            (series.observation_date.as_str(), Tone::Muted),
            (
                change.as_str(),
                series.change_4w_tone.map_or(Tone::Muted, tone_from_signal),
            ),
            (pctl.as_str(), tone_from_macro_band(series.percentile_band)),
        ];
        append_table_row(out, "  ", &fred_cols(ind_w), &cells, 2, theme);
        if let Some(band) = series.level_band.as_deref() {
            let line = format!(
                "{} {}",
                theme.muted("Level band:"),
                theme.paint(tone_from_level_band(band), band)
            );
            let _ = writeln!(out, "{}", theme.detail_line(4, &line));
        }
    } else if ind_w == 0 {
        append_wrapped_text(out, "  ", "  ", &label, theme, Tone::Symbol);
        let card_items = vec![
            format!("{} {latest}", theme.muted("Latest")),
            theme.muted(&series.observation_date),
            format!(
                "{} {}",
                theme.muted("4w"),
                style_signal(series.change_4w_tone, &change, theme)
            ),
            theme.paint(tone_from_macro_band(series.percentile_band), &pctl),
        ];
        let first_prefix = theme.detail_line(2, "");
        for line in wrap_styled_items(
            &card_items,
            " · ",
            &first_prefix,
            "     ",
            theme.max_width(),
        ) {
            let _ = writeln!(out, "{line}");
        }
        if let Some(band) = series.level_band.as_deref() {
            append_detail_wrapped(
                out,
                &format!("Level band: {band}"),
                tone_from_level_band(band),
                theme,
            );
        }
    } else {
        append_wrapped_text(out, "  ", "  ", &label, theme, Tone::Symbol);
        let line = format!(
            "Latest {} · {} · 4w {} · {}",
            latest,
            theme.muted(&series.observation_date),
            style_signal(series.change_4w_tone, &change, theme),
            theme.paint(tone_from_macro_band(series.percentile_band), &pctl)
        );
        let _ = writeln!(out, "{}", theme.detail_line(2, &line));
        if let Some(band) = series.level_band.as_deref() {
            let band_line = format!(
                "{} {}",
                theme.muted("Level band:"),
                theme.paint(tone_from_level_band(band), band)
            );
            let _ = writeln!(out, "{}", theme.detail_line(2, &band_line));
        }
    }
}

pub(super) fn append_catalysts_footer(
    out: &mut String,
    catalysts: &[crate::stats::MacroCatalystDate],
    theme: &Theme,
) {
    if catalysts.is_empty() {
        return;
    }
    let _ = writeln!(out, "\n{}", theme.header("UPCOMING MACRO CATALYSTS"));
    // Aligned 3-column list: event, ISO date, days-away (estimated sources
    // keep their suffix). Days within a week stay warning-styled.
    let event_w = catalysts
        .iter()
        .map(|c| visible_width(&c.event))
        .max()
        .unwrap_or(4)
        .max(4)
        + 3;
    for c in catalysts {
        let est = if c.is_estimated { " (estimated)" } else { "" };
        let day = if c.days_away == 1 { "day" } else { "days" };
        let tone = if c.is_imminent {
            Tone::Warning
        } else {
            Tone::Plain
        };
        let row = format!(
            "  {:<event_w$}{} {:>4} {day}{est}",
            c.event,
            fmt_timestamp(&c.date),
            c.days_away,
        );
        theme.write_painted(out, tone, &row);
        out.push('\n');
    }
}

fn human_transmission_state(state: &str) -> (String, Tone) {
    match state {
        "inverted_and_restrictive" => ("Inverted & restrictive".to_string(), Tone::Danger),
        "inverted" => ("Inverted".to_string(), Tone::Danger),
        "restrictive" => ("Restrictive".to_string(), Tone::Warning),
        "stressed" => ("Stressed".to_string(), Tone::Danger),
        "tightening" => ("Tightening".to_string(), Tone::Warning),
        "cooling" => ("Cooling".to_string(), Tone::Warning),
        "divergent" => ("Divergent".to_string(), Tone::Danger),
        "benign" => ("Benign".to_string(), Tone::Positive),
        "aligned" => ("Aligned".to_string(), Tone::Positive),
        "neutral" => ("Neutral".to_string(), Tone::Plain),
        "unavailable" => ("Unavailable".to_string(), Tone::Muted),
        other => (capitalize_first(&other.replace('_', " ")), Tone::Muted),
    }
}

fn human_labor_status(status: &str) -> (String, Tone) {
    match status {
        "benign_expansion" => ("Benign expansion".to_string(), Tone::Positive),
        "cooling_watch" => ("Cooling watch".to_string(), Tone::Warning),
        "low_hire_low_fire_freeze" => ("Low-hire, low-fire freeze".to_string(), Tone::Warning),
        "sahm_active_unconfirmed_by_layoffs" => (
            "Sahm active (unconfirmed by layoffs)".to_string(),
            Tone::Warning,
        ),
        "sahm_active_layoff_confirmed" => {
            ("Sahm active (layoff-confirmed)".to_string(), Tone::Danger)
        }
        "unavailable" => ("Unavailable".to_string(), Tone::Muted),
        other => (capitalize_first(&other.replace('_', " ")), Tone::Muted),
    }
}

fn render_diagnostic_row(
    out: &mut String,
    label: &str,
    status_label: &str,
    tone: Tone,
    metrics: &str,
    theme: &Theme,
) {
    if matches!(tone, Tone::Muted) {
        let full = if metrics.is_empty() {
            status_label.to_string()
        } else {
            format!("{status_label} — {metrics}")
        };
        kv_tone(out, "  ", label, &full, Tone::Muted, theme);
        return;
    }

    let styled_status = if theme.is_colored() {
        status_label
            .split_whitespace()
            .map(|w| theme.paint(tone, w))
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        status_label.to_string()
    };
    let value = if metrics.is_empty() {
        styled_status
    } else {
        format!("{styled_status} — {metrics}")
    };
    kv(out, "  ", label, &value, theme);
}

fn append_macro_diagnostics(
    out: &mut String,
    diag: &crate::stats::MacroDiagnostics,
    theme: &Theme,
) {
    let diag_sub = "— factual transmission checks, not a forecast";
    if visible_width("MACRO DIAGNOSTICS") + 1 + visible_width(diag_sub) <= theme.max_width() {
        let _ = writeln!(
            out,
            "\n{} {}",
            theme.header("MACRO DIAGNOSTICS"),
            theme.muted(diag_sub)
        );
    } else {
        let _ = writeln!(out, "\n{}", theme.header("MACRO DIAGNOSTICS"));
        append_wrapped_text(out, "  ", "  ", diag_sub, theme, Tone::Muted);
    }

    // 1. Policy & rates
    let rates_link = &diag.transmission_chain.policy_and_rates;
    let (rates_label, rates_tone) = human_transmission_state(&rates_link.state);
    let rates_metrics = if rates_link.state == "unavailable" {
        ""
    } else {
        rates_link.summary.as_str()
    };
    render_diagnostic_row(
        out,
        "Policy & rates",
        &rates_label,
        rates_tone,
        rates_metrics,
        theme,
    );

    // 2. Credit & plumbing
    let credit_link = &diag.transmission_chain.credit_and_plumbing;
    let (credit_label, credit_tone) = human_transmission_state(&credit_link.state);
    let credit_metrics = if credit_link.state == "unavailable" {
        ""
    } else {
        credit_link.summary.as_str()
    };
    render_diagnostic_row(
        out,
        "Credit & plumbing",
        &credit_label,
        credit_tone,
        credit_metrics,
        theme,
    );

    // 3. Labor demand (unifies Gate 1 Sahm decomposition + Gate 2 labor leg)
    let labor = &diag.labor_decomposition;
    let (labor_label, labor_tone) = human_labor_status(&labor.status);
    let labor_metrics = if labor.status == "unavailable" {
        ""
    } else {
        diag.transmission_chain.labor_demand.summary.as_str()
    };
    render_diagnostic_row(
        out,
        "Labor demand",
        &labor_label,
        labor_tone,
        labor_metrics,
        theme,
    );
    if let Some(confounder) = &labor.mechanical_rule_confounder {
        append_detail_wrapped(out, confounder, Tone::Warning, theme);
    }

    // 4. Market pricing
    let pricing_link = &diag.transmission_chain.market_pricing_vs_data;
    let (pricing_label, pricing_tone) = human_transmission_state(&pricing_link.state);
    let primary_metrics = (pricing_link.summary
        != crate::stats::MARKET_PRICING_UNAVAILABLE_SUMMARY
        && !pricing_link.summary.is_empty())
    .then(|| pricing_link.summary.clone());
    let labor_state = diag.transmission_chain.labor_demand.state.as_str();
    let qualifier = (matches!(pricing_link.state.as_str(), "aligned" | "divergent")
        && labor_state != "unavailable")
        .then(|| format!("vs. {labor_state} labor"));
    let pricing_metrics = join_present(&[primary_metrics, qualifier]);
    render_diagnostic_row(
        out,
        "Market pricing",
        &pricing_label,
        pricing_tone,
        &pricing_metrics,
        theme,
    );

    for caveat in &diag.cot_structural_caveats {
        kv_tone(out, "  ", "COT caveat", caveat, Tone::Warning, theme);
    }
    for stale in &diag.expired_or_stale_contracts {
        kv_tone(
            out,
            "  ",
            "Stale contract",
            &capitalize_first(stale),
            Tone::Warning,
            theme,
        );
    }
}

/// Renders `Key: value` banner strings as an aligned KV block.
pub(super) fn append_macro_banner(out: &mut String, lines: &[String], theme: &Theme) {
    let key_w = lines
        .iter()
        .map(|l| l.split_once(": ").map_or(0, |(k, _)| visible_width(k)))
        .max()
        .unwrap_or(10)
        .clamp(8, 22)
        + 2;
    for line in lines {
        let (key, value) = line.split_once(": ").unwrap_or(("", line.as_str()));
        kv_col(out, "  ", key_w, key, value, Tone::Plain, theme);
    }
}

pub(super) fn format_fred_latest(series: &FredSeriesSummary) -> String {
    if !series.latest_value.is_finite() {
        return MISSING.to_string();
    }
    match series.unit.as_str() {
        "persons" => fmt_i64(round_f64_i64(series.latest_value)),
        "USD bn" => fmt_f64_commas(series.latest_value, 1),
        "USD tn" => fmt_f64_commas(series.latest_value, 2),
        "bps" => format!("{:.1}", series.latest_value),
        _ => format!("{:.2}", series.latest_value),
    }
}

pub(super) fn format_fred_change(series: &FredSeriesSummary) -> String {
    let Some(value) = series.change_4w.filter(|value| value.is_finite()) else {
        return MISSING.to_string();
    };
    match series.unit.as_str() {
        "%" | "pp" => format!("{} pp", fmt_signed_f64_commas(value, 2)),
        "persons" => fmt_signed_i64(round_f64_i64(value)),
        "USD bn" => fmt_signed_f64_commas(value, 1),
        "USD tn" => fmt_signed_f64_commas(value, 2),
        "bps" => format!("{} bps", fmt_signed_f64_commas(value, 1)),
        _ => fmt_signed_f64_commas(value, 2),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_macro(r: &MacroRegimeReport, show_urls: bool) -> String {
        render_macro_with_options(r, show_urls, None, false, &Theme::plain())
    }

    #[test]
    fn macro_dashboard_toggles_prediction_market_urls() {
        let report = MacroRegimeReport {
            as_of_utc: "2026-12-06T12:00:00Z".into(),
            data_completeness: Default::default(),
            macro_diagnostics: None,
            synthesis: Default::default(),
            implied_fed_path: vec![],
            cross_venue_markets: vec![],
            polymarket_macro: vec![PredictionMarketCandidate {
                venue: "polymarket".into(),
                external_id: "fed-1".into(),
                title: "Fed cuts rates?".into(),
                yes_prob: Some(0.6),
                volume_usd: Some(250_000.0),
                end_date: None,
                url: Some("https://polymarket.com/event/fed-cuts".into()),
                matched_query: Some(MACRO_MARKET_CATEGORIES[0].0.into()),
                signals: Default::default(),
                sibling_count: 0,
            }],
            kalshi_macro: vec![],
            cftc_macro_cot: vec![],
            fred_macro: vec![],
            treasury_daily: vec![],
            yield_curve_states: vec![],
            copper_gold: None,
            macro_news_velocity: None,
            historical_diff: None,
            upcoming_catalysts: vec![],
            trust_boundary: String::new(),
            macro_headlines: vec![],
            source_errors: vec![],
            optional_enhancers_inactive: vec![],
        };

        let hidden = render_macro(&report, false);
        assert!(hidden.contains("Fed cuts rates?"));
        assert!(!hidden.contains("URL:"));

        let shown = render_macro(&report, true);
        assert!(shown.contains("      URL: https://polymarket.com/event/fed-cuts\n"));
    }

    #[test]
    fn macro_dashboard_formats_bars_signed_deltas_compact_and_diff() {
        use crate::stats::{
            CftcCotStats, CopperGoldMetric, CrossVenueMacroMarket, ImpliedFedMeetingPath,
            MacroCatalystDate, MacroHistoricalDiff, MacroRegimeSynthesis, MacroSeriesDiff,
        };

        let report = MacroRegimeReport {
            as_of_utc: "2026-12-06T12:00:00Z".into(),
            data_completeness: Default::default(),
            macro_diagnostics: None,
            synthesis: MacroRegimeSynthesis {
                extreme_flags: vec!["COT E-MINI S&P 500: crowded long (96th 52w pctl)".into()],
                divergence_flags: vec![
                    "Narrative vs. labor: recession fear vs benign claims".into(),
                ],
                banner_lines: vec![
                    "Extremes: COT E-MINI S&P 500 crowded long (96th pctl)".into(),
                    "Divergence: Narrative vs. labor".into(),
                    "Growth vs. Fear: Copper +11.1% OI vs. Gold +44.4% OI (spread -33.3 pp; fear favored)".into(),
                ],
            },
            implied_fed_path: vec![
                ImpliedFedMeetingPath {
                    meeting: "Jun 2026".into(),
                    cut_prob_pct: 99.0,
                    hold_prob_pct: 1.0,
                    hike_prob_pct: 0.0,
                    contract_count: 2,
                    venues: vec!["polymarket".into()],
                    dominant_outcome: FedDominantOutcome::Cut,
                },
                ImpliedFedMeetingPath {
                    meeting: "Jun 2027".into(),
                    cut_prob_pct: 65.0,
                    hold_prob_pct: 30.0,
                    hike_prob_pct: 5.0,
                    contract_count: 3,
                    venues: vec!["polymarket".into()],
                    dominant_outcome: FedDominantOutcome::Cut,
                },
            ],
            cross_venue_markets: vec![CrossVenueMacroMarket {
                category: "Recession".into(),
                title: "US Recession in 2026?".into(),
                consensus_prob_pct: 32.0,
                spread_pp: Some(4.5),
                polymarket_prob_pct: Some(34.0),
                kalshi_prob_pct: Some(29.5),
                polymarket_volume_usd: Some(300_000.0),
                kalshi_notional_volume_usd: Some(200_000.0),
                total_volume_usd: None,
                end_date: None,
                venues: vec!["polymarket".into(), "kalshi".into()],
                urls: vec![],
                is_wide_spread: false,
            }],
            polymarket_macro: vec![],
            kalshi_macro: vec![],
            cftc_macro_cot: vec![CftcCotStats {
                status: MetricStatus::Ok,
                reason: None,
                as_of: Some("2026-12-01".into()),
                contract_code: "13874A".into(),
                market_name: "E-MINI S&P 500".into(),
                open_interest_contracts: Some(2_000_000.0),
                noncomm_long_contracts: Some(300_000.0),
                noncomm_short_contracts: Some(200_000.0),
                noncomm_net_contracts: Some(100_000.0),
                noncomm_net_pct_oi: Some(5.0),
                noncomm_net_4w_change_contracts: Some(61_257.0),
                percentile_52w: Some(96.0),
                sample_weeks: 52,
                report_type: Some("tff".into()),
                fast_money_label: Some("Leveraged Money".into()),
                slow_money_label: Some("Asset Managers".into()),
                fast_money_net_contracts: Some(200_000.0),
                fast_money_net_pct_oi: Some(10.0),
                fast_money_percentile_52w: Some(90.0),
                slow_money_net_contracts: Some(-100_000.0),
                slow_money_net_pct_oi: Some(-5.0),
                slow_money_percentile_52w: Some(15.0),
                fast_vs_slow_divergence_pp: Some(15.0),
                percentile_band: Some(PercentileBand::TopDecile),
                fast_slow_divergence_elevated: false,
            }],
            fred_macro: vec![FredSeriesSummary {
                series_id: "ICSA".into(),
                label: "Initial Jobless Claims".into(),
                category: "Labor".into(),
                unit: "persons".into(),
                observation_date: "2026-11-28".into(),
                latest_value: 210_000.0,
                change_4w: Some(-10_000.0),
                change_13w: None,
                percentile_52w: Some(12.0),
                level_band: None,
                change_4w_tone: Some(SignalTone::Danger),
                ..Default::default()
            }],
            treasury_daily: vec![],
            yield_curve_states: vec![],
            copper_gold: Some(CopperGoldMetric {
                copper_net_pct_oi: Some(11.1),
                gold_net_pct_oi: Some(44.4),
                positioning_spread_pp: Some(-33.3),
                copper_percentile_52w: Some(61.0),
                gold_percentile_52w: Some(88.0),
                price_ratio: Some(0.24),
                stance: "fear_favored".into(),
                summary: "Copper net positioning is near its 52-week midpoint at 61.0 while Gold is stretched into its top decile at 88.0; the 33.3-point spread favors defensive positioning and signals persistent fear across the CFTC speculative book.".into(),
            }),
            macro_news_velocity: None,
            historical_diff: Some(MacroHistoricalDiff {
                window: "7d".into(),
                target_date: "2026-11-29".into(),
                fred_changes: vec![MacroSeriesDiff {
                    series_id: "ICSA".into(),
                    label: "Initial Jobless Claims".into(),
                    unit: "persons".into(),
                    latest_date: "2026-11-28".into(),
                    latest_value: 210_000.0,
                    prior_date: "2026-11-21".into(),
                    prior_value: 220_000.0,
                    delta: -10_000.0,
                }],
                cot_changes: vec![],
            }),
            upcoming_catalysts: vec![MacroCatalystDate {
                event: "FOMC".into(),
                description: "FOMC Rate Decision".into(),
                date: "2026-12-09".into(),
                days_away: 3,
                source: "estimated_schedule".into(),
                is_imminent: true,
                is_estimated: true,
            }],
            trust_boundary: String::new(),
            macro_headlines: vec![],
            source_errors: vec![],
            optional_enhancers_inactive: vec!["finnhub (set FINNHUB_API_KEY for analyst ratings, earnings forecasts/surprises, quotes, valuation ratios/5y multiples, and company news)"],
        };

        let theme = Theme::plain();
        let full = render_macro_with_options(&report, false, None, false, &theme);
        // Copper/Gold lives only in the aligned banner now; no table footer.
        assert!(!full.contains("Copper/Gold (Growth vs. Fear):"));
        assert!(
            full.contains("Growth vs. Fear  Copper +11.1% OI vs. Gold +44.4% OI"),
            "banner carries the copper/gold signal as aligned KV: {full}"
        );
        for line in full.lines() {
            assert!(
                visible_width(line) <= theme.max_width(),
                "macro line overflow: {line}"
            );
        }
        let colored = render_macro_with_options(&report, false, None, false, &Theme::colored());
        assert!(
            colored.contains("\x1b[0m  Copper +11.1% OI"),
            "copper/gold summary should remain unstyled plain text after the muted key"
        );
        assert!(full.contains("REGIME & DIVERGENCE BANNER"));
        assert!(full.contains("HISTORICAL DIFF · trailing 7d"));
        assert!(full.contains("Jun 2027   Cut 65.0% · Hold 30.0% · Hike 5.0% (3 contracts)"));
        assert!(!full.contains("Jun 2026"));
        assert!(full.contains("venue spread 4.5 pp"));
        assert!(full.contains("+61,257"));
        assert!(full.contains("-10,000"));
        assert!(full.contains("[██████████]  96%"));
        assert!(full.contains("UPCOMING MACRO CATALYSTS"));
        assert!(full.contains("FOMC   2026-12-09    3 days (estimated)"));

        let compact = render_macro_with_options(&report, false, None, true, &Theme::plain());
        assert!(compact.contains("REGIME & DIVERGENCE BANNER"));
        assert!(compact.contains("EXTREME FLAGS"));
        assert!(!compact.contains("FUTURES POSITIONING"));
    }

    #[test]
    fn macro_cot_hoists_metadata_and_signs_nets_while_folding_treasury_daily() {
        use crate::stats::{CftcCotStats, MacroRegimeSynthesis};

        let mk_row = |code: &str, name: &str, net: f64, date: &str| CftcCotStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some(date.into()),
            contract_code: code.into(),
            market_name: name.into(),
            open_interest_contracts: Some(2_000_000.0),
            noncomm_long_contracts: Some(300_000.0),
            noncomm_short_contracts: Some(200_000.0),
            noncomm_net_contracts: Some(net),
            noncomm_net_pct_oi: Some(5.0),
            noncomm_net_4w_change_contracts: Some(61_257.0),
            percentile_52w: Some(50.0),
            sample_weeks: 52,
            report_type: None,
            fast_money_label: None,
            slow_money_label: None,
            fast_money_net_contracts: None,
            fast_money_net_pct_oi: None,
            fast_money_percentile_52w: None,
            slow_money_net_contracts: None,
            slow_money_net_pct_oi: None,
            slow_money_percentile_52w: None,
            fast_vs_slow_divergence_pp: None,
            percentile_band: None,
            fast_slow_divergence_elevated: false,
        };

        // Uniform report date + OK status: metadata is hoisted to the header.
        let mut report = MacroRegimeReport {
            as_of_utc: "2026-12-08T07:22:00Z".into(),
            data_completeness: Default::default(),
            macro_diagnostics: None,
            synthesis: MacroRegimeSynthesis::default(),
            implied_fed_path: vec![],
            cross_venue_markets: vec![],
            polymarket_macro: vec![],
            kalshi_macro: vec![],
            cftc_macro_cot: vec![
                mk_row("13874A", "E-MINI S&P 500", 100_000.0, "2026-12-01"),
                mk_row("085692", "COPPER- #1", -32_650.0, "2026-12-01"),
            ],
            fred_macro: vec![],
            treasury_daily: vec![FredSeriesSummary {
                series_id: "TGA".into(),
                label: "Daily TGA Balance".into(),
                category: "Liquidity".into(),
                unit: "USD bn".into(),
                observation_date: "2026-12-08".into(),
                latest_value: 800.0,
                change_4w: Some(50.0),
                change_13w: None,
                percentile_52w: Some(70.0),
                level_band: None,
                ..Default::default()
            }],
            yield_curve_states: vec![],
            copper_gold: None,
            macro_news_velocity: None,
            historical_diff: None,
            upcoming_catalysts: vec![],
            trust_boundary: String::new(),
            macro_headlines: vec![],
            source_errors: vec![],
            optional_enhancers_inactive: vec![],
        };
        let theme = Theme::plain();

        let cot = render_macro_with_options(&report, false, Some(MacroSection::Cot), false, &theme);
        assert!(
            cot.contains("As of 2026-12-01 [OK]"),
            "hoisted metadata in header: {cot}"
        );
        assert!(!cot.contains("Report date:"), "no per-row repetition");
        assert!(cot.contains("Net contracts"), "unit lives in the header");
        assert!(cot.contains("+100,000"), "positive nets carry +: {cot}");
        assert!(cot.contains("-32,650"));
        assert!(cot.contains("E-Mini S&P 500"), "clean market name");
        assert!(cot.contains("Copper"));
        assert!(!cot.contains("E-MINI S&P 500"));

        // Differing report dates fall back to per-row notes.
        report.cftc_macro_cot[1].as_of = Some("2026-11-24".into());
        let cot_mixed =
            render_macro_with_options(&report, false, Some(MacroSection::Cot), false, &theme);
        assert!(
            !cot_mixed.contains("As of 2026-12-01 [OK]"),
            "no hoist when dates differ"
        );
        assert!(cot_mixed.contains("Report date: 2026-12-01"));
        assert!(cot_mixed.contains("Report date: 2026-11-24"));

        // Daily Fiscal Data series fold into the MACRO INDICATORS table.
        let fred =
            render_macro_with_options(&report, false, Some(MacroSection::Fred), false, &theme);
        assert!(
            fred.contains("Liquidity — daily (Fiscal Data)"),
            "folded: {fred}"
        );
        assert!(!fred.contains("DAILY TREASURY LIQUIDITY"));
        assert!(
            !fred.contains("Yield Curve State"),
            "curve state lives in the banner (with the 4w change)"
        );
    }

    #[test]
    fn macro_cot_aligns_million_contract_rows_and_wraps_long_banner() {
        use crate::stats::{CftcCotStats, MacroRegimeSynthesis};

        let report = MacroRegimeReport {
            as_of_utc: "2026-12-07T01:21:00Z".into(),
            data_completeness: Default::default(),
            macro_diagnostics: None,
            synthesis: MacroRegimeSynthesis {
                extreme_flags: vec![],
                divergence_flags: vec![],
                banner_lines: vec![
                    "Extremes: US High Yield OAS: 96th 52w pctl (latest 3.48%); US IG Corporate OAS: 94th 52w pctl (latest 0.93 %); 10Y-2Y Treasury Spread: 2nd 52w pctl (latest 0.22 %) (+7 more)".into(),
                ],
            },
            implied_fed_path: vec![],
            cross_venue_markets: vec![],
            polymarket_macro: vec![],
            kalshi_macro: vec![],
            cftc_macro_cot: vec![
                CftcCotStats {
                    status: MetricStatus::Ok,
                    reason: None,
                    as_of: Some("2026-12-01".into()),
                    contract_code: "13874A".into(),
                    market_name: "E-MINI S&P 500".into(),
                    open_interest_contracts: Some(2_000_000.0),
                    noncomm_long_contracts: None,
                    noncomm_short_contracts: None,
                    noncomm_net_contracts: Some(-32_650.0),
                    noncomm_net_pct_oi: Some(-1.1),
                    noncomm_net_4w_change_contracts: Some(61_257.0),
                    percentile_52w: Some(89.0),
                    sample_weeks: 52,
                    report_type: None,
                    fast_money_label: None,
                    slow_money_label: None,
                    fast_money_net_contracts: None,
                    fast_money_net_pct_oi: None,
                    fast_money_percentile_52w: None,
                    slow_money_net_contracts: None,
                    slow_money_net_pct_oi: None,
                    slow_money_percentile_52w: None,
                    fast_vs_slow_divergence_pp: None,
                    percentile_band: Some(PercentileBand::TopQuintile),
                    fast_slow_divergence_elevated: false,
                },
                CftcCotStats {
                    status: MetricStatus::Ok,
                    reason: None,
                    as_of: Some("2026-12-01".into()),
                    contract_code: "042601".into(),
                    market_name: "UST 2Y NOTE".into(),
                    open_interest_contracts: Some(4_000_000.0),
                    noncomm_long_contracts: None,
                    noncomm_short_contracts: None,
                    noncomm_net_contracts: Some(-1_042_658.0),
                    noncomm_net_pct_oi: Some(-25.2),
                    noncomm_net_4w_change_contracts: Some(-52_217.0),
                    percentile_52w: Some(61.0),
                    sample_weeks: 52,
                    report_type: None,
                    fast_money_label: None,
                    slow_money_label: None,
                    fast_money_net_contracts: None,
                    fast_money_net_pct_oi: None,
                    fast_money_percentile_52w: None,
                    slow_money_net_contracts: None,
                    slow_money_net_pct_oi: None,
                    slow_money_percentile_52w: None,
                    fast_vs_slow_divergence_pp: None,
                    percentile_band: Some(PercentileBand::Neutral),
                    fast_slow_divergence_elevated: false,
                },
            ],
            fred_macro: vec![],
            treasury_daily: vec![],
            yield_curve_states: vec![],
            copper_gold: None,
            macro_news_velocity: None,
            historical_diff: None,
            upcoming_catalysts: vec![],
            trust_boundary: String::new(),
            macro_headlines: vec![],
            source_errors: vec![],
            optional_enhancers_inactive: vec![],
        };

        let colored = render_macro_with_options(
            &report,
            false,
            Some(MacroSection::Cot),
            false,
            &Theme::colored(),
        );
        for line in colored.lines() {
            assert!(
                visible_width(line) <= 120,
                "macro line overflow ({}): {line}",
                visible_width(line)
            );
        }
        let debug_lines: Vec<String> = colored
            .lines()
            .map(std::string::ToString::to_string)
            .collect();
        let cot_widths: Vec<usize> = colored
            .lines()
            .filter(|l| l.contains("Code") || l.contains("13874A") || l.contains("042601"))
            .map(visible_width)
            .collect();
        assert_eq!(cot_widths.len(), 3);
        assert!(
            cot_widths.windows(2).all(|w| w[0] == w[1]),
            "COT rows misaligned: {cot_widths:?} debug: {debug_lines:#?}"
        );
    }

    #[test]
    fn colored_wrapping_preserves_ansi_on_long_warnings_and_caps_fred_table_width() {
        let theme = Theme::colored();

        let mut warned = String::new();
        let long_msg = "Finnhub: Refresh failed because the upstream endpoint timed out repeatedly while fetching historical daily valuation multiples and analyst recommendation snapshots";
        append_wrapped_text(&mut warned, "  - ", "    ", long_msg, &theme, Tone::Warning);
        let lines: Vec<&str> = warned.lines().collect();
        assert!(lines.len() >= 2, "expected warning to wrap: {warned}");
        for line in &lines {
            assert!(visible_width(line) <= 120, "warning line overflow: {line}");
            assert!(
                line.contains("\x1b[33m"),
                "warning lost yellow color: {line:?}"
            );
            assert!(line.ends_with("\x1b[0m"), "warning missing reset: {line:?}");
        }

        let long_slug_rec = vec![TickerRecord {
            symbol: "LONG".into(),
            name: "Long Slug Corp".into(),
            cik: Some("0000000001".into()),
            wiki_slug: Some("A_Very_Long_Wikipedia_Article_Slug_That_Still_Fits_On_Line_One_Without_Premature_Wrap_At_98_Chars".into()),
            added_at: 1_796_604_240,
            watched_at: Some("2026-12-01T00:00:00Z".into()),
        }];
        let wl = render_watchlist(&long_slug_rec, &theme);
        let wiki_lines: Vec<&str> = wl.lines().filter(|l| l.contains("Wikipedia:")).collect();
        assert_eq!(wiki_lines.len(), 1);
        assert!(
            wiki_lines[0].contains("A_Very_Long_Wikipedia_Article_Slug"),
            "slug wrapped prematurely due to ANSI bytes: {wl:?}"
        );

        let fred_series = vec![
            FredSeriesSummary {
                series_id: "NORMAL".into(),
                label: "Spot VIX".into(),
                category: "Volatility".into(),
                unit: "index".into(),
                observation_date: "2026-12-04".into(),
                latest_value: 21.67,
                change_4w: Some(-3.97),
                change_13w: None,
                percentile_52w: Some(85.0),
                level_band: None,
                ..Default::default()
            },
            FredSeriesSummary {
                series_id: "OVERSIZED".into(),
                label: "Extremely Long Federal Reserve Regional Manufacturing Composite Indicator"
                    .into(),
                category: "Activity".into(),
                unit: "index".into(),
                observation_date: "2026-12-04".into(),
                latest_value: 10.5,
                change_4w: Some(1.2),
                change_13w: None,
                percentile_52w: Some(50.0),
                level_band: None,
                ..Default::default()
            },
        ];
        let mut fred_out = String::new();
        let ind_w = append_fred_table_header(&mut fred_out, fred_series.iter(), &theme);
        for s in &fred_series {
            append_fred_series_row(&mut fred_out, s, ind_w, &theme);
        }
        for line in fred_out.lines() {
            assert!(
                visible_width(line) <= theme.max_width(),
                "FRED line overflow: {line}"
            );
        }
        // Normal row stays single-line while oversized row falls back to detail_line.
        assert!(
            fred_out
                .lines()
                .any(|l| l.contains("Spot VIX") && l.contains("21.67"))
        );
        assert!(fred_out.contains("└─"));

        // An 80-column terminal leaves only 17 indicator columns; the old clamp(42, 17)
        // panicked before rendering the header, and oversized labels must wrap within 80 cols.
        let narrow_theme = Theme::colored().with_max_width(80);
        let mut narrow_fred_out = String::new();
        let narrow_ind_w =
            append_fred_table_header(&mut narrow_fred_out, fred_series.iter(), &narrow_theme);
        assert_eq!(narrow_ind_w, 17);
        for s in &fred_series {
            append_fred_series_row(&mut narrow_fred_out, s, narrow_ind_w, &narrow_theme);
        }
        for line in narrow_fred_out.lines() {
            assert!(visible_width(line) <= 80, "narrow FRED overflow: {line}");
        }
    }

    #[test]
    fn macro_headlines_drops_dangling_dash_after_velocity_note() {
        let report = MacroRegimeReport {
            as_of_utc: "2026-12-06T12:00:00Z".into(),
            data_completeness: Default::default(),
            macro_diagnostics: None,
            synthesis: Default::default(),
            implied_fed_path: vec![],
            cross_venue_markets: vec![],
            polymarket_macro: vec![],
            kalshi_macro: vec![],
            cftc_macro_cot: vec![],
            fred_macro: vec![],
            treasury_daily: vec![],
            yield_curve_states: vec![],
            copper_gold: None,
            macro_news_velocity: Some(crate::stats::MacroNewsVelocityStats {
                status: MetricStatus::Missing,
                reason: Some("no macro headlines cached for velocity baseline".into()),
                sample_days: 0,
                total_clusters_3d: 0,
                theme_surges: vec![],
            }),
            historical_diff: None,
            upcoming_catalysts: vec![],
            trust_boundary: String::new(),
            macro_headlines: vec![],
            source_errors: vec![],
            optional_enhancers_inactive: vec![],
        };
        let rendered = render_macro_with_options(
            &report,
            false,
            Some(MacroSection::News),
            false,
            &Theme::plain(),
        );
        assert!(rendered.contains("Velocity note:"));
        let headlines_section = rendered
            .split("MACRO HEADLINES")
            .nth(1)
            .unwrap_or_default()
            .lines()
            .take(6)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !headlines_section.lines().any(|l| l.trim() == "—"),
            "dangling dash after velocity note: {headlines_section}"
        );
    }

    #[test]
    fn macro_renders_confidence_cap_diagnostics_and_level_band_within_width() {
        use crate::service::MacroDataCompleteness;
        use crate::stats::{
            MacroDiagnostics, MacroTransmissionChain, SahmLaborDecomposition, TransmissionLink,
        };

        let report = MacroRegimeReport {
            as_of_utc: "2026-12-10T12:00:00Z".into(),
            data_completeness: MacroDataCompleteness {
                confidence_cap: "moderate".into(),
                cap_reasons: vec!["treasury_daily_missing".into()],
                ..Default::default()
            },
            macro_diagnostics: Some(MacroDiagnostics {
                labor_decomposition: SahmLaborDecomposition {
                    status: "sahm_active_unconfirmed_by_layoffs".into(),
                    sahm_realtime_pp: Some(0.56),
                    icsa_latest: Some(212_000.0),
                    icsa_pctl_52w: Some(47.0),
                    ccsa_latest: Some(1_810_000.0),
                    ccsa_pctl_52w: Some(60.0),
                    mechanical_rule_confounder: Some(
                        "Sahm Rule active without layoff confirmation".into(),
                    ),
                    ..Default::default()
                },
                transmission_chain: MacroTransmissionChain {
                    policy_and_rates: TransmissionLink {
                        state: "inverted_and_restrictive".into(),
                        summary: "10Y real 2.15%".into(),
                        series_used: vec![],
                    },
                    credit_and_plumbing: TransmissionLink {
                        state: "benign".into(),
                        summary: "NFCI -0.35".into(),
                        series_used: vec![],
                    },
                    labor_demand: TransmissionLink {
                        state: "cooling".into(),
                        summary:
                            "Sahm 0.56 pp · ICSA 212,000 (47th pctl) · CCSA 1,810,000 (60th pctl)"
                                .into(),
                        series_used: vec![],
                    },
                    market_pricing_vs_data: TransmissionLink {
                        state: "aligned".into(),
                        ..Default::default()
                    },
                },
                cot_structural_caveats: vec![],
                expired_or_stale_contracts: vec![],
            }),
            synthesis: Default::default(),
            implied_fed_path: vec![],
            cross_venue_markets: vec![],
            polymarket_macro: vec![],
            kalshi_macro: vec![],
            cftc_macro_cot: vec![],
            fred_macro: vec![
                FredSeriesSummary {
                    series_id: "DFII10".into(),
                    label: "10Y TIPS Real Yield".into(),
                    category: "Rates & Credit".into(),
                    unit: "%".into(),
                    observation_date: "2026-12-09".into(),
                    latest_value: 2.15,
                    change_4w: Some(0.05),
                    percentile_52w: Some(88.0),
                    level_band: Some("restrictive".into()),
                    ..Default::default()
                },
                FredSeriesSummary {
                    series_id: "NFCI".into(),
                    label: "Chicago Fed NFCI".into(),
                    category: "Financial Conditions".into(),
                    unit: "index".into(),
                    observation_date: "2026-12-06".into(),
                    latest_value: -0.35,
                    change_4w: Some(-0.04),
                    change_13w: None,
                    percentile_52w: Some(40.0),
                    level_band: Some("loose".into()),
                    ..Default::default()
                },
            ],
            treasury_daily: vec![],
            yield_curve_states: vec![],
            copper_gold: None,
            macro_news_velocity: None,
            historical_diff: None,
            upcoming_catalysts: vec![],
            trust_boundary: String::new(),
            macro_headlines: vec![],
            source_errors: vec![],
            optional_enhancers_inactive: vec![],
        };
        let strip_ansi = |s: &str| -> String {
            let mut out = String::with_capacity(s.len());
            let mut chars = s.chars().peekable();
            while let Some(c) = chars.next() {
                if c == '\x1b' && chars.peek() == Some(&'[') {
                    chars.next();
                    for ch in chars.by_ref() {
                        if ('@'..='~').contains(&ch) {
                            break;
                        }
                    }
                    continue;
                }
                out.push(c);
            }
            out
        };
        for theme in [
            Theme::plain(),
            Theme::plain().with_max_width(80),
            Theme::colored(),
        ] {
            let rendered = render_macro_with_options(&report, false, None, false, &theme);
            let stripped = strip_ansi(&rendered);
            let flat = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(flat.contains("Confidence cap: MODERATE — treasury_daily_missing"));
            assert!(stripped.contains("MACRO DIAGNOSTICS"));
            assert!(stripped.contains("Policy & rates"));
            assert!(flat.contains("Inverted & restrictive"));
            assert!(stripped.contains("Credit & plumbing"));
            assert!(stripped.contains("Benign"));
            assert!(stripped.contains("Labor demand"));
            assert!(flat.contains("Sahm active (unconfirmed by layoffs)"));
            assert!(stripped.contains("Market pricing"));
            assert!(stripped.contains("Aligned"));
            assert!(flat.contains("10Y real 2.15%"));
            assert!(flat.contains("NFCI -0.35"));
            assert!(flat.contains("Sahm 0.56 pp"));
            assert!(flat.contains("ICSA 212,000"));
            assert!(!stripped.contains("sahm_active_unconfirmed_by_layoffs"));
            assert!(!stripped.contains("rates="));
            assert!(!stripped.contains("pricing="));
            assert!(flat.contains("Level band:"));
            for line in rendered.lines() {
                assert!(
                    visible_width(line) <= theme.max_width(),
                    "macro overflow (width={}, max={}): {line}",
                    visible_width(line),
                    theme.max_width()
                );
            }
        }
        for theme in [
            Theme::plain().with_max_width(40),
            Theme::colored().with_max_width(40),
        ] {
            let compact = render_macro_with_options(&report, false, None, true, &theme);
            let stripped = strip_ansi(&compact);
            let flat = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(flat.contains("MACRO DIAGNOSTICS"));
            assert!(flat.contains("Inverted & restrictive"));
            assert!(flat.contains("Sahm active (unconfirmed by layoffs)"));
            for line in compact.lines() {
                assert!(
                    visible_width(line) <= theme.max_width(),
                    "compact macro overflow (width={}, max={}): {line}",
                    visible_width(line),
                    theme.max_width()
                );
            }
        }
        assert_eq!(tone_from_level_band("normal_contango"), Tone::Muted);
        assert_eq!(tone_from_level_band("backwardation"), Tone::Danger);
    }

    #[test]
    fn macro_diagnostics_renders_supporting_metrics_caveats_and_unavailable_states() {
        use crate::stats::{
            CrossVenueMacroMarket, ImpliedFedMeetingPath, MacroDiagnostics, MacroTransmissionChain,
            SahmLaborDecomposition, TransmissionLink, compute_macro_diagnostics,
        };

        let fred = vec![
            FredSeriesSummary {
                series_id: "DFII10".into(),
                label: "10Y TIPS Real Yield".into(),
                category: "Rates & Credit".into(),
                unit: "%".into(),
                observation_date: "2026-12-09".into(),
                latest_value: 2.81,
                ..Default::default()
            },
            FredSeriesSummary {
                series_id: "T10Y2Y".into(),
                label: "10Y-2Y Treasury Spread".into(),
                category: "Rates & Credit".into(),
                unit: "%".into(),
                observation_date: "2026-12-10".into(),
                latest_value: 0.15,
                ..Default::default()
            },
            FredSeriesSummary {
                series_id: "T10Y3M".into(),
                label: "10Y-3M Treasury Spread".into(),
                category: "Rates & Credit".into(),
                unit: "%".into(),
                observation_date: "2026-12-10".into(),
                latest_value: 0.57,
                ..Default::default()
            },
            FredSeriesSummary {
                series_id: "T5YIFR".into(),
                label: "5Y5Y Inflation Expectations".into(),
                category: "Inflation".into(),
                unit: "%".into(),
                observation_date: "2026-12-10".into(),
                latest_value: 2.12,
                ..Default::default()
            },
            FredSeriesSummary {
                series_id: "BAMLH0A0HYM2".into(),
                label: "US High Yield OAS".into(),
                category: "Rates & Credit".into(),
                unit: "%".into(),
                observation_date: "2026-12-09".into(),
                latest_value: 3.65,
                ..Default::default()
            },
            FredSeriesSummary {
                series_id: "NFCI".into(),
                label: "Chicago Fed NFCI".into(),
                category: "Financial Conditions".into(),
                unit: "index".into(),
                observation_date: "2026-12-04".into(),
                latest_value: -0.42,
                ..Default::default()
            },
            FredSeriesSummary {
                series_id: "DERIVED_SOFR_IORB_BPS".into(),
                label: "SOFR-IORB Spread".into(),
                category: "Rates & Credit".into(),
                unit: "bps".into(),
                observation_date: "2026-12-09".into(),
                latest_value: 1.0,
                ..Default::default()
            },
            FredSeriesSummary {
                series_id: "DERIVED_NET_LIQUIDITY".into(),
                label: "US Net Liquidity".into(),
                category: "Liquidity".into(),
                unit: "USD bn".into(),
                observation_date: "2026-12-09".into(),
                latest_value: 5875.31,
                change_4w: Some(30.96),
                ..Default::default()
            },
            FredSeriesSummary {
                series_id: "SAHMREALTIME".into(),
                label: "Sahm Rule".into(),
                category: "Recession".into(),
                unit: "pp".into(),
                observation_date: "2026-11-01".into(),
                latest_value: -0.03,
                ..Default::default()
            },
            FredSeriesSummary {
                series_id: "ICSA".into(),
                label: "Initial Jobless Claims".into(),
                category: "Labor".into(),
                unit: "persons".into(),
                observation_date: "2026-12-05".into(),
                latest_value: 193_000.0,
                percentile_52w: Some(10.38),
                ..Default::default()
            },
            FredSeriesSummary {
                series_id: "CCSA".into(),
                label: "Continued Jobless Claims".into(),
                category: "Labor".into(),
                unit: "persons".into(),
                observation_date: "2026-11-28".into(),
                latest_value: 1_661_000.0,
                percentile_52w: Some(0.94),
                ..Default::default()
            },
        ];
        let fed_path = vec![ImpliedFedMeetingPath {
            meeting: "Jan 2027".into(),
            cut_prob_pct: 10.0,
            hold_prob_pct: 23.5,
            hike_prob_pct: 66.5,
            contract_count: 1,
            venues: vec!["polymarket".into()],
            dominant_outcome: FedDominantOutcome::Hike,
        }];
        let markets = vec![
            CrossVenueMacroMarket {
                category: "Recession".into(),
                title: "US recession by end of 2026?".into(),
                consensus_prob_pct: 1.69,
                spread_pp: Some(0.55),
                polymarket_prob_pct: Some(2.1),
                kalshi_prob_pct: Some(1.5),
                polymarket_volume_usd: Some(3_000_000.0),
                kalshi_notional_volume_usd: Some(2_000_000.0),
                total_volume_usd: None,
                end_date: Some("2027-01-31".into()),
                venues: vec!["polymarket".into(), "kalshi".into()],
                urls: vec![],
                is_wide_spread: false,
            },
            CrossVenueMacroMarket {
                category: "Recession".into(),
                title: "Will there be a recession in 2027? (Yes)".into(),
                consensus_prob_pct: 30.5,
                spread_pp: None,
                polymarket_prob_pct: None,
                kalshi_prob_pct: Some(30.5),
                polymarket_volume_usd: None,
                kalshi_notional_volume_usd: Some(200_000.0),
                total_volume_usd: Some(200_000.0),
                end_date: Some("2028-01-31".into()),
                venues: vec!["kalshi".into()],
                urls: vec![],
                is_wide_spread: false,
            },
            CrossVenueMacroMarket {
                category: "Recession".into(),
                title: "Stale 2025 recession?".into(),
                consensus_prob_pct: 90.0,
                spread_pp: None,
                polymarket_prob_pct: Some(90.0),
                kalshi_prob_pct: None,
                polymarket_volume_usd: Some(1_000_000.0),
                kalshi_notional_volume_usd: None,
                total_volume_usd: Some(1_000_000.0),
                end_date: Some("2026-06-30".into()),
                venues: vec!["polymarket".into()],
                urls: vec![],
                is_wide_spread: false,
            },
        ];
        let mut diag = compute_macro_diagnostics(
            &fred,
            &[],
            &fed_path,
            &markets,
            &[],
            chrono::NaiveDate::from_ymd_opt(2026, 12, 11),
        );
        diag.cot_structural_caveats.push(
            "UST 10Y NOTE (043602) fast/slow split (-79.2 pp) is structurally confounded by Treasury cash-futures basis trades".into(),
        );
        let mut report = MacroRegimeReport {
            as_of_utc: "2026-12-11T07:02:06Z".into(),
            data_completeness: Default::default(),
            macro_diagnostics: Some(diag),
            synthesis: Default::default(),
            implied_fed_path: fed_path,
            cross_venue_markets: markets,
            polymarket_macro: vec![],
            kalshi_macro: vec![],
            cftc_macro_cot: vec![],
            fred_macro: fred,
            treasury_daily: vec![],
            yield_curve_states: vec![],
            copper_gold: None,
            macro_news_velocity: None,
            historical_diff: None,
            upcoming_catalysts: vec![],
            trust_boundary: String::new(),
            macro_headlines: vec![],
            source_errors: vec![],
            optional_enhancers_inactive: vec![],
        };
        let theme = Theme::plain();
        for filtered in [false, true] {
            if filtered {
                report.apply_view_filter(None, true);
            }
            let rendered = render_macro_with_options(&report, false, None, true, &theme);
            let flat = rendered.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(
                rendered
                    .contains("MACRO DIAGNOSTICS — factual transmission checks, not a forecast")
            );
            assert!(rendered.contains(
                "Restrictive — 10Y real 2.81% · 2s10s +0.15% · 3m10s +0.57% · 5y5y infl 2.12%"
            ));
            assert!(rendered.contains(
                "Tightening — HY OAS 3.65% · NFCI -0.42 · SOFR-IORB +1.0 bps · Net liq 5,875.3 bn (4w +31.0)"
            ));
            assert!(rendered.contains(
                "Benign expansion — Sahm -0.03 pp · ICSA 193,000 (10th pctl) · CCSA 1,661,000 (1st pctl)"
            ));
            assert!(rendered.contains(
                "Aligned — Recession odds 30.5% (\"Will there be a recession in 2027?\")"
            ));
            assert!(!rendered.contains("1.69%"));
            assert!(!rendered.contains("BAMLH0A0HYM2="));
            assert!(!rendered.contains("T10Y2Y="));
            assert!(!rendered.contains("DERIVED_"));
            assert!(flat.contains("Next FOMC Jan 2027: Cut 10% / Hold 24% / Hike 66%"));
            assert!(flat.contains("vs. benign labor"));
            assert!(rendered.contains("COT caveat"));
            assert!(rendered.contains("Stale contract"));
        }

        // Unavailable-data rendering: clean muted Unavailable with no dangling separator.
        let unavail_report = MacroRegimeReport {
            as_of_utc: "2026-12-11T07:02:06Z".into(),
            data_completeness: Default::default(),
            macro_diagnostics: Some(MacroDiagnostics {
                labor_decomposition: SahmLaborDecomposition {
                    status: "unavailable".into(),
                    ..Default::default()
                },
                transmission_chain: MacroTransmissionChain {
                    policy_and_rates: TransmissionLink {
                        state: "unavailable".into(),
                        summary: "FRED rate/curve series unavailable".into(),
                        series_used: vec![],
                    },
                    credit_and_plumbing: TransmissionLink {
                        state: "unavailable".into(),
                        summary: "FRED credit/plumbing series unavailable".into(),
                        series_used: vec![],
                    },
                    labor_demand: TransmissionLink {
                        state: "unavailable".into(),
                        summary: "FRED labor series unavailable".into(),
                        series_used: vec![],
                    },
                    market_pricing_vs_data: TransmissionLink {
                        state: "unavailable".into(),
                        summary: "Prediction-market macro pricing unavailable".into(),
                        series_used: vec![],
                    },
                },
                cot_structural_caveats: vec![],
                expired_or_stale_contracts: vec![],
            }),
            synthesis: Default::default(),
            implied_fed_path: vec![],
            cross_venue_markets: vec![],
            polymarket_macro: vec![],
            kalshi_macro: vec![],
            cftc_macro_cot: vec![],
            fred_macro: vec![],
            treasury_daily: vec![],
            yield_curve_states: vec![],
            copper_gold: None,
            macro_news_velocity: None,
            historical_diff: None,
            upcoming_catalysts: vec![],
            trust_boundary: String::new(),
            macro_headlines: vec![],
            source_errors: vec![],
            optional_enhancers_inactive: vec![],
        };
        let unavail_rendered =
            render_macro_with_options(&unavail_report, false, None, true, &theme);
        assert!(unavail_rendered.contains("Policy & rates      Unavailable\n"));
        assert!(unavail_rendered.contains("Credit & plumbing   Unavailable\n"));
        assert!(unavail_rendered.contains("Labor demand        Unavailable\n"));
        assert!(unavail_rendered.contains("Market pricing      Unavailable\n"));
        assert!(!unavail_rendered.contains("Unavailable —"));
        assert!(!unavail_rendered.contains("Aligned"));
    }

    #[test]
    fn macro_diagnostics_partial_unavailable_pricing_matches_in_full_and_compact() {
        use crate::stats::{ImpliedFedMeetingPath, compute_macro_diagnostics};

        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 11);
        let fed_path = vec![ImpliedFedMeetingPath {
            meeting: "Jan 2027".into(),
            cut_prob_pct: 10.0,
            hold_prob_pct: 80.0,
            hike_prob_pct: 10.0,
            contract_count: 1,
            venues: vec!["polymarket".into()],
            dominant_outcome: FedDominantOutcome::Hold,
        }];
        let theme = Theme::plain();

        // Case 1: No FRED (default zero-key) + FOMC odds, no active recession contract.
        let diag_no_fred = compute_macro_diagnostics(&[], &[], &fed_path, &[], &[], today);
        let mut no_fred_report = MacroRegimeReport {
            as_of_utc: "2026-12-11T07:02:06Z".into(),
            data_completeness: Default::default(),
            macro_diagnostics: Some(diag_no_fred),
            synthesis: Default::default(),
            implied_fed_path: fed_path.clone(),
            cross_venue_markets: vec![],
            polymarket_macro: vec![],
            kalshi_macro: vec![],
            cftc_macro_cot: vec![],
            fred_macro: vec![],
            treasury_daily: vec![],
            yield_curve_states: vec![],
            copper_gold: None,
            macro_news_velocity: None,
            historical_diff: None,
            upcoming_catalysts: vec![],
            trust_boundary: String::new(),
            macro_headlines: vec![],
            source_errors: vec![],
            optional_enhancers_inactive: vec![],
        };
        let full_no_fred = render_macro_with_options(&no_fred_report, false, None, false, &theme);
        no_fred_report.apply_view_filter(None, true);
        let compact_no_fred = render_macro_with_options(&no_fred_report, false, None, true, &theme);
        for rendered in [&full_no_fred, &compact_no_fred] {
            let flat = rendered.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(
                flat.contains("Unavailable — Next FOMC Jan 2027: Cut 10% / Hold 80% / Hike 10% · hard labor data unavailable"),
                "expected hard labor data unavailable in rendered output: {rendered}"
            );
            assert!(
                !flat.contains("no active recession contract"),
                "unexpected 'no active recession contract' when labor data is unavailable: {rendered}"
            );
        }

        // Case 2: FRED labor present + FOMC odds, no active recession contract.
        let fred_labor = vec![FredSeriesSummary {
            series_id: "ICSA".into(),
            label: "Initial Jobless Claims".into(),
            category: "Labor".into(),
            unit: "persons".into(),
            observation_date: "2026-12-10".into(),
            latest_value: 193_000.0,
            ..Default::default()
        }];
        let diag_no_rec = compute_macro_diagnostics(&fred_labor, &[], &fed_path, &[], &[], today);
        let mut no_rec_report = MacroRegimeReport {
            as_of_utc: "2026-12-11T07:02:06Z".into(),
            data_completeness: Default::default(),
            macro_diagnostics: Some(diag_no_rec),
            synthesis: Default::default(),
            implied_fed_path: fed_path,
            cross_venue_markets: vec![],
            polymarket_macro: vec![],
            kalshi_macro: vec![],
            cftc_macro_cot: vec![],
            fred_macro: fred_labor,
            treasury_daily: vec![],
            yield_curve_states: vec![],
            copper_gold: None,
            macro_news_velocity: None,
            historical_diff: None,
            upcoming_catalysts: vec![],
            trust_boundary: String::new(),
            macro_headlines: vec![],
            source_errors: vec![],
            optional_enhancers_inactive: vec![],
        };
        let full_no_rec = render_macro_with_options(&no_rec_report, false, None, false, &theme);
        no_rec_report.apply_view_filter(None, true);
        let compact_no_rec = render_macro_with_options(&no_rec_report, false, None, true, &theme);
        for rendered in [&full_no_rec, &compact_no_rec] {
            let flat = rendered.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(
                flat.contains("Unavailable — Next FOMC Jan 2027: Cut 10% / Hold 80% / Hike 10% · no active recession contract"),
                "expected 'no active recession contract' in rendered output: {rendered}"
            );
        }
    }
}
