use super::*;

pub(crate) fn render_dossier(d: &TickerDossier, show_urls: bool, theme: &Theme) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{}",
        theme.header(&format!("{} ({})", d.name, d.symbol))
    );
    let _ = writeln!(
        out,
        "{}",
        theme.muted(&format!("As of {}", fmt_timestamp(&d.as_of_utc)))
    );
    // Must mirror the status badges rendered in the section headers below.
    let identity_unresolved = d.attention.wikipedia.status == MetricStatus::Suspect
        && d.market_context.sec_fundamentals.status == MetricStatus::Missing;
    append_data_status(
        &mut out,
        &[
            d.market_context.quote.status,
            d.market_context.valuation.status,
            d.market_context.analyst_ratings.status,
            d.market_context.eps_revisions.status,
            d.market_context.sec_fundamentals.status,
            d.attention.wikipedia.status,
            d.attention.news_velocity.status,
            d.attention.retail_chatter.status,
            d.short_volume.status,
            d.insiders.status,
        ],
        &d.source_errors,
        identity_unresolved,
        theme,
    );
    let _ = writeln!(out, "{}", theme.divider(78));

    let _ = writeln!(
        out,
        "\n{} {}",
        theme.header("KEY SIGNALS"),
        theme.muted("— factual indicators, not a recommendation")
    );
    kv_line(
        &mut out,
        "  ",
        18,
        "Crowd attention",
        &attention_signal(&d.attention.wikipedia, theme),
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        18,
        "Positioning",
        &positioning_signal(&d.short_volume, theme),
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        18,
        "Cash / insiders",
        &insider_signal(d, theme),
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        18,
        "Valuation",
        &valuation_signal(&d.market_context.valuation, theme),
        theme,
    );

    if !d.empirical_flags.is_empty() {
        let _ = writeln!(out, "\n{}", theme.header("SIGNAL DETAILS"));
        for flag in &d.empirical_flags {
            let styled = style_flag(flag, &human_flag(flag), theme);
            let _ = writeln!(out, "  - {styled}");
        }
    }

    if let Some(changes) = &d.changes_since_last_scan {
        out.push_str(&render_snapshot_diff(
            changes,
            theme,
            &market_titles_from_dossier(d),
        ));
    }

    append_market_quote(&mut out, &d.market_context.quote, theme);

    let v = &d.market_context.valuation;
    append_section_header(
        &mut out,
        "VALUATION",
        Some(v.status),
        v.as_of.as_deref(),
        theme,
    );
    if v.status == MetricStatus::Missing {
        // No valuation inputs at all: omit the metric template, keep the reason.
        append_reason(&mut out, v.reason.as_deref(), theme);
    } else {
        // Populated rows render normally; absent fields collapse onto one
        // muted "Missing:" line instead of rows of dashes.
        let pe_row = join_present(&[
            v.pe_ttm.map(|x| fmt_f64(x, 1)),
            v.pe_ttm_5y_median
                .map(|x| format!("5y median {}", fmt_f64(x, 1))),
            v.pe_ttm_5y_pctl
                .map(|p| style_valuation_pctl(Some(p), &fmt_pctl(p), theme)),
        ]);
        let pb_row = join_present(&[
            v.pb.map(|x| fmt_f64(x, 1)),
            v.pb_5y_median
                .map(|x| format!("5y median {}", fmt_f64(x, 1))),
            v.pb_5y_pctl
                .map(|p| style_valuation_pctl(Some(p), &fmt_pctl(p), theme)),
        ]);
        let ev_row = join_present(&[
            v.ev_ebitda.map(|x| fmt_f64(x, 1)),
            v.ev_ebitda_5y_median
                .map(|x| format!("5y median {}", fmt_f64(x, 1))),
            v.ev_ebitda_5y_pctl
                .map(|p| style_valuation_pctl(Some(p), &fmt_pctl(p), theme)),
        ]);
        let rows: Vec<(&str, String)> = vec![
            (
                "Market cap",
                v.market_cap_usd.map_or_default(fmt_compact_usd),
            ),
            (
                "Enterprise value",
                v.enterprise_value_usd.map_or_default(fmt_compact_usd),
            ),
            ("P/E", pe_row),
            (
                "Forward P/E",
                v.forward_pe.map_or_default(|x| fmt_f64(x, 1)),
            ),
            ("Price / book", pb_row),
            ("EV / EBITDA", ev_row),
            (
                "FCF yield",
                v.fcf_yield_pct
                    .map_or_default(|x| style_missing_or_zero(&fmt_pct(x), Some(x), theme)),
            ),
            (
                "Operating margin",
                v.operating_margin_ttm_pct.map_or_default(fmt_pct),
            ),
            (
                "Net cash / cap",
                v.net_cash_pct_mcap.map_or_default(fmt_pct),
            ),
            (
                "Gross buyback",
                v.gross_buyback_yield_pct
                    .map_or_default(|x| style_missing_or_zero(&fmt_pct(x), Some(x), theme)),
            ),
            (
                "Share change YoY",
                v.net_diluted_share_chg_yoy_pct
                    .map_or_default(|x| fmt_opt_signed_pct(Some(x))),
            ),
        ];
        let mut missing: Vec<&str> = Vec::new();
        for (label, value) in rows {
            if value.trim().is_empty() || value.trim() == MISSING {
                missing.push(label);
            } else {
                kv_line(&mut out, "  ", 18, label, &value, theme);
            }
        }
        if !missing.is_empty() {
            kv_line(
                &mut out,
                "  ",
                18,
                "Missing",
                &theme.muted(&missing.join(", ")),
                theme,
            );
        }
        append_reason(&mut out, v.reason.as_deref(), theme);
    }

    let r = &d.market_context.analyst_ratings;
    append_section_header(
        &mut out,
        "ANALYST CONSENSUS",
        Some(r.status),
        r.as_of.as_deref(),
        theme,
    );
    if r.status == MetricStatus::Missing {
        // No analyst data: omit the positional template, keep only the reason.
        append_reason(&mut out, r.reason.as_deref(), theme);
    } else {
        // Labeled inline values replace the split header + positional row.
        let counts = join_present(&[
            r.strong_buy.map(|n| format!("Strong buy {n}")),
            r.buy.map(|n| format!("Buy {n}")),
            r.hold.map(|n| format!("Hold {n}")),
            r.sell.map(|n| format!("Sell {n}")),
            r.strong_sell.map(|n| format!("Strong sell {n}")),
        ]);
        let counts_display = if counts.is_empty() {
            theme.muted(MISSING)
        } else {
            counts
        };
        kv_line(&mut out, "  ", 18, "Counts", &counts_display, theme);
        // One paired buy/sell reading, sample size, and the explicit MoM buy
        // delta: `81.7% / 2.8% (71 analysts) · buy -14.0 pp MoM`.
        let pair = match (&r.buy_pct, &r.sell_pct) {
            (Some(b), Some(s)) => match *b {
                b if r.status == MetricStatus::Ok && b >= crate::stats::ANALYST_CROWDED_BUY_PCT => {
                    format!("{} / {}", theme.warning(&fmt_pct(b)), fmt_pct(*s))
                }
                b if r.status == MetricStatus::Ok
                    && b <= crate::stats::ANALYST_CROWDED_SELL_HOLD_PCT =>
                {
                    format!("{} / {}", theme.positive(&fmt_pct(b)), fmt_pct(*s))
                }
                _ => format!("{} / {}", fmt_pct(*b), fmt_pct(*s)),
            },
            (Some(b), None) => fmt_pct(*b),
            (None, Some(s)) => fmt_pct(*s),
            (None, None) => String::new(),
        };
        let mut buy_sell = pair;
        if let Some(total) = r.total_analysts.filter(|n| *n > 0)
            && !buy_sell.is_empty()
        {
            buy_sell.push_str(&format!(
                " ({})",
                plural(total as usize, "analyst", "analysts")
            ));
        }
        if let Some(d) = r.buy_pct_delta_1m_pp {
            let mom = format!("buy {} MoM", fmt_opt_pp(Some(d)));
            if buy_sell.is_empty() {
                buy_sell = mom;
            } else {
                buy_sell.push_str(&format!(" · {mom}"));
            }
        }
        let buy_sell_display = if buy_sell.is_empty() {
            theme.muted(MISSING)
        } else {
            buy_sell
        };
        kv_line(&mut out, "  ", 18, "Buy / sell", &buy_sell_display, theme);
        append_reason(&mut out, r.reason.as_deref(), theme);
    }

    append_earnings_section(
        &mut out,
        &d.market_context.eps_revisions,
        &d.market_context.earnings,
        theme,
    );

    append_sec_fundamentals_section(&mut out, &d.market_context.sec_fundamentals, theme);

    let w = &d.attention.wikipedia;
    append_section_header(
        &mut out,
        "CROWD ATTENTION · Wikipedia",
        Some(w.status),
        w.as_of.as_deref(),
        theme,
    );
    kv_present(
        &mut out,
        "  ",
        18,
        "Views / day",
        join_present(&[
            w.avg_7d_views_per_day
                .map(|v| format!("{} (7d avg)", fmt_opt_count_f64(Some(v)))),
            w.median_90d_views_per_day
                .map(|v| format!("{} (90d median)", fmt_opt_count_f64(Some(v)))),
        ]),
        theme,
    );
    kv_present(
        &mut out,
        "  ",
        18,
        "Comparison",
        join_present(&[
            w.ratio_7d_to_90d_median
                .map(|r| style_missing_or_plain(&fmt_opt_ratio(Some(r)), false, theme)),
            w.percentile_90d
                .map(|p| style_attention_pctl(Some(p), &fmt_pctl(p), theme)),
        ]),
        theme,
    );
    append_reason(&mut out, w.reason.as_deref(), theme);

    let nv = &d.attention.news_velocity;
    append_section_header(
        &mut out,
        "NEWS ATTENTION",
        Some(nv.status),
        nv.as_of.as_deref(),
        theme,
    );
    kv_present(
        &mut out,
        "  ",
        18,
        "Last 3 days",
        join_present(&[
            nv.unique_clusters_3d
                .map(|n| plural(n, "cluster", "clusters")),
            nv.raw_articles_3d.map(|n| plural(n, "article", "articles")),
            nv.distinct_publishers_3d
                .map(|n| plural(n, "publisher", "publishers")),
        ]),
        theme,
    );
    kv_present(
        &mut out,
        "  ",
        18,
        "Comparison",
        join_present(&[
            nv.ratio_3d_to_90d_median
                .map(|r| style_missing_or_plain(&fmt_opt_ratio(Some(r)), false, theme)),
            nv.percentile_90d
                .map(|p| style_attention_pctl(Some(p), &fmt_pctl(p), theme)),
            nv.catalyst_share_pct
                .map(|c| format!("catalyst share {}", fmt_pct(c))),
        ]),
        theme,
    );
    append_reason(&mut out, nv.reason.as_deref(), theme);

    append_retail_chatter_section(&mut out, &d.attention.retail_chatter, theme);

    let f = &d.short_volume;
    append_section_header(
        &mut out,
        "FINRA SHORT-VOLUME SHARE",
        Some(f.status),
        f.as_of.as_deref(),
        theme,
    );
    let _ = writeln!(
        out,
        "  {}",
        theme.muted("Not short interest; this is off-exchange short volume / total volume.")
    );
    kv_present(
        &mut out,
        "  ",
        18,
        "Share",
        join_present(&[
            f.avg_10d_short_pct
                .map(|v| format!("{} (10d avg)", fmt_pct(v))),
            f.median_90d_short_pct
                .map(|v| format!("{} (90d median)", fmt_pct(v))),
            f.latest_short_pct
                .map(|v| format!("{} (latest)", fmt_pct(v))),
        ]),
        theme,
    );
    kv_present(
        &mut out,
        "  ",
        18,
        "Comparison",
        join_present(&[
            f.latest_vs_10d_avg_pp
                .map(|d| format!("{} vs 10d average", fmt_opt_pp(Some(d)))),
            f.percentile_90d
                .map(|p| style_short_pctl(Some(p), &fmt_pctl(p), theme)),
        ]),
        theme,
    );
    append_reason(&mut out, f.reason.as_deref(), theme);

    append_insider_stats(&mut out, &d.insiders, theme);

    render_prediction_markets(&mut out, &d.prediction_markets, show_urls, theme);
    render_filings_and_headlines(
        &mut out,
        &d.market_context.recent_filings,
        &d.untrusted_text.headlines,
        show_urls,
        theme,
    );
    render_fundamental_context(&mut out, &d.fundamental_context, theme);
    append_source_errors(&mut out, &d.source_errors, theme);
    out
}

pub(super) fn append_earnings_section(
    out: &mut String,
    rev: &crate::stats::EpsRevisionStats,
    earnings: &EarningsStats,
    theme: &Theme,
) {
    // One EARNINGS section: estimates/revisions, next report, and beat/miss
    // history share a single header so no EPS estimate prints twice and no
    // header renders with an empty body.
    append_section_header(
        out,
        "EARNINGS",
        Some(rev.status),
        earnings.as_of.as_deref(),
        theme,
    );
    if rev.status == MetricStatus::Missing {
        append_reason(out, rev.reason.as_deref(), theme);
    } else {
        let estimates = join_present(&[
            rev.eps_current_usd
                .map(|x| format!("EPS est {}", fmt_opt_usd(Some(x)))),
            rev.rev_30d_pct
                .map(|x| format!("30d {}", fmt_opt_signed_pct(Some(x)))),
            rev.rev_90d_pct
                .map(|x| format!("90d {}", fmt_opt_signed_pct(Some(x)))),
        ]);
        let estimates_display = if estimates.is_empty() {
            theme.muted(MISSING)
        } else {
            estimates
        };
        kv_line(out, "  ", 20, "Estimates", &estimates_display, theme);
        append_reason(out, rev.reason.as_deref(), theme);
    }
    if let Some(u) = &earnings.upcoming {
        // The EPS estimate already appears in the Estimates row when the
        // revisions data carries it; show it here only otherwise.
        let eps_leg = if rev.eps_current_usd.is_none() {
            u.eps_estimate_usd
                .map(|x| format!("EPS est {}", fmt_opt_usd(Some(x))))
        } else {
            None
        };
        let estimates = join_present(&[
            eps_leg,
            u.revenue_estimate_usd
                .map(|x| format!("rev est {}", fmt_opt_compact_usd(Some(x)))),
        ]);
        let next = if estimates.is_empty() {
            fmt_timestamp(&u.date)
        } else {
            format!("{} · {estimates}", fmt_timestamp(&u.date))
        };
        kv_line(out, "  ", 20, "Next report", &next, theme);
    }
    if earnings.beats_count.is_some() || earnings.misses_count.is_some() {
        let history = format!(
            "{} · {}",
            earnings
                .beats_count
                .map_or_else(|| MISSING.to_string(), |b| plural(b, "beat", "beats")),
            earnings
                .misses_count
                .map_or_else(|| MISSING.to_string(), |m| plural(m, "miss", "misses")),
        );
        kv_line(out, "  ", 20, "History", &history, theme);
    }
    // The earnings note belongs to this section; never orphaned under the
    // preceding section.
    append_reason(out, earnings.reason.as_deref(), theme);
}

pub(super) fn append_sec_fundamentals_section(
    out: &mut String,
    f: &SecFundamentalsStats,
    theme: &Theme,
) {
    append_section_header(
        out,
        "SEC FUNDAMENTALS",
        Some(f.status),
        f.as_of.as_deref(),
        theme,
    );
    if f.status == MetricStatus::Missing {
        append_reason(out, f.reason.as_deref(), theme);
        return;
    }
    // Reporting basis for the Revenue / EPS row below (e.g. Q3 single
    // quarter, or the latest annual FY filing).
    if let Some(tbl) = &f.recent_periods
        && let Some(row) = tbl.rows.first()
    {
        let basis = match json_str(tbl.cell(row, "fiscal_period")) {
            "FY" => "FY (annual)".to_string(),
            "" => String::new(),
            fp => format!("{fp} (single quarter)"),
        };
        kv_present(out, "  ", 20, "Basis", basis, theme);
    }
    let rev = f.latest_quarterly_revenue_usd.map(fmt_compact_usd);
    let eps = f
        .latest_quarterly_eps_diluted_usd
        .map(|x| fmt_opt_usd(Some(x)));
    let rev_eps = match (&rev, &eps) {
        (Some(a), Some(b)) => format!("{a} / {b}"),
        (Some(a), None) => a.clone(),
        (None, Some(b)) => b.clone(),
        (None, None) => theme.muted(MISSING),
    };
    kv_line(out, "  ", 20, "Revenue / EPS", &rev_eps, theme);
    kv_line(
        out,
        "  ",
        20,
        "Revenue growth YoY",
        &style_signed_change(
            f.yoy_revenue_growth_pct,
            &fmt_opt_signed_pct(f.yoy_revenue_growth_pct),
            theme,
        ),
        theme,
    );
    append_reason(out, f.reason.as_deref(), theme);
}

pub(super) fn append_retail_chatter_section(
    out: &mut String,
    rc: &RetailChatterStats,
    theme: &Theme,
) {
    append_section_header(
        out,
        "RETAIL CHATTER",
        Some(rc.status),
        rc.as_of.as_deref(),
        theme,
    );
    kv_present(
        out,
        "  ",
        20,
        "Rank",
        join_present(&[
            rc.rank
                .map(|n| style_missing_or_plain(&fmt_opt_i64(Some(n)), false, theme)),
            rc.rank_24h_ago
                .map(|n| format!("previous {}", fmt_opt_i64(Some(n)))),
        ]),
        theme,
    );
    kv_present(
        out,
        "  ",
        20,
        "Mentions",
        join_present(&[
            rc.mentions_24h
                .map(|n| style_missing_or_plain(&fmt_opt_i64(Some(n)), false, theme)),
            rc.mentions_24h_ago.map(|n| match (rc.mentions_24h, n > 0) {
                (Some(cur), true) => format!(
                    "previous {} ({})",
                    fmt_opt_i64(Some(n)),
                    fmt_ratio(cur as f64 / n as f64)
                ),
                _ => format!("previous {}", fmt_opt_i64(Some(n))),
            }),
            rc.percentile_90d
                .map(|p| style_attention_pctl(Some(p), &fmt_pctl(p), theme)),
        ]),
        theme,
    );
    append_reason(out, rc.reason.as_deref(), theme);
}

pub(super) fn render_fundamental_context(out: &mut String, fc: &FundamentalContext, theme: &Theme) {
    append_section_header(out, "FUNDAMENTAL FORENSICS", None, None, theme);
    let issuer_label = match fc.issuer_class {
        IssuerClass::GeneralCorporate => "General corporate",
        IssuerClass::BankOrInsurer => "Bank / insurer",
        IssuerClass::Reit => "REIT",
    };
    kv_line(
        out,
        "  ",
        20,
        "Issuer class",
        &theme.muted(issuer_label),
        theme,
    );
    let f = &fc.forensics;
    if let MetricValue::Computed { value: v, .. } = &f.sbc_fcf {
        let fcf = if v.fcf_ttm_usd.is_finite() && v.fcf_ttm_usd < 0.0 {
            theme.danger(&fmt_compact_usd(v.fcf_ttm_usd))
        } else {
            fmt_compact_usd(v.fcf_ttm_usd)
        };
        kv_line(
            out,
            "  ",
            20,
            "FCF / adj FCF",
            &format!(
                "{} {}",
                fcf,
                theme.muted(&format!(
                    "→ {} ({}{})",
                    fmt_compact_usd(v.sbc_adjusted_fcf_ttm_usd),
                    match v.sbc_pct_ocf {
                        Some(pct) => format!("SBC {pct:.0}% of OCF"),
                        None => "SBC % of OCF: n/a (negative OCF)".to_string(),
                    },
                    match v.period_basis {
                        PeriodBasis::LatestFy => " [FY basis]",
                        PeriodBasis::Ttm4Q => "",
                    }
                ))
            ),
            theme,
        );
    }
    if let MetricValue::Computed { value: v, .. } = &f.dilution {
        let cagr = v.diluted_share_cagr_5y_pct.or(v.diluted_share_cagr_3y_pct);
        let styled = match cagr {
            Some(c) => {
                let text = format!(
                    "{:.1}%{}",
                    c,
                    if v.split_adjusted { " (split-adj)" } else { "" }
                );
                if c <= -1.0 {
                    theme.positive(&text)
                } else if c >= 5.0 {
                    theme.danger(&text)
                } else {
                    text
                }
            }
            None => MISSING.to_string(),
        };
        kv_line(out, "  ", 20, "Share CAGR", &styled, theme);
    }
    if let MetricValue::Computed { value: v, .. } = &f.sloan_accruals {
        let text = format!("{:.1}%", v.ratio * 100.0);
        let styled = if v.ratio >= 0.10 {
            theme.danger(&text)
        } else if v.ratio >= 0.05 {
            theme.warning(&text)
        } else {
            text
        };
        kv_line(out, "  ", 20, "Sloan accruals", &styled, theme);
    }
    if let MetricValue::Computed { value: v, .. } = &f.piotroski {
        let text = if v.available_components == 9 {
            v.score.to_string()
        } else {
            format!("{}/{}", v.score, v.available_components)
        };
        let styled = if crate::stats::is_piotroski_weak(v) {
            theme.warning(&text)
        } else {
            text
        };
        kv_line(out, "  ", 20, "Piotroski F", &styled, theme);
    }
    if let MetricValue::Computed { value: v, .. } = &f.beneish {
        let styled = match v.m_score {
            Some(m) if m > -1.49 => theme.danger(&format!("{m:.2}")),
            Some(m) if m > -1.78 => theme.warning(&format!("{m:.2}")),
            Some(m) => format!("{m:.2}"),
            None => MISSING.to_string(),
        };
        let label = if v.restated_inputs {
            format!("{styled} {}", theme.muted("[amended inputs]"))
        } else {
            styled
        };
        kv_line(out, "  ", 20, "Beneish M", &label, theme);
    }
    if let MetricValue::Computed { value: v, .. } = &f.working_capital_divergence {
        // Backs the Receivables/Inventory outpacing-revenue flags with the
        // growth-vs-revenue deltas behind them.
        let legs = join_present(&[
            Some(format!("AR {:+.1} pp", v.ar_growth_minus_revenue_pp)),
            v.inventory_growth_minus_revenue_pp
                .map(|g| format!("inv {g:+.1} pp")),
        ]);
        let styled = if v.ar_growth_minus_revenue_pp >= 10.0
            || v.inventory_growth_minus_revenue_pp
                .is_some_and(|g| g >= 10.0)
        {
            theme.warning(&legs)
        } else {
            legs
        };
        kv_line(out, "  ", 20, "AR / inv vs rev", &styled, theme);
    }
    if let MetricValue::Computed { value: v, .. } = &f.roic {
        let text = fmt_opt_pct(v.roic_5y_median_pct);
        let styled = if v.roic_5y_median_pct.is_some_and(|r| r >= 15.0) {
            theme.positive(&text)
        } else {
            text
        };
        kv_line(out, "  ", 20, "ROIC med 5y", &styled, theme);
    }
    if let MetricValue::Computed { value: v, .. } = &fc.expectations {
        let styled = match &v.expectations_gap {
            MetricValue::Computed { value, .. } => {
                let text = format!("{:+.1}pp", value * 100.0);
                if *value > 0.0 {
                    theme.warning(&text)
                } else {
                    theme.positive(&text)
                }
            }
            MetricValue::NotApplicable { .. } => "n/a".to_string(),
            MetricValue::Unavailable { .. } => theme.muted(MISSING),
        };
        kv_line(out, "  ", 20, "Implied-realized", &styled, theme);
    }
    if let MetricValue::Computed { value: v, .. } = &fc.capital.refinancing {
        let tier = capitalize_first(&v.tier);
        let styled = match v.tier.as_str() {
            "comfortable" => theme.positive(&tier),
            "elevated" => theme.warning(&tier),
            "stressed" => theme.danger(&tier),
            _ => tier.clone(),
        };
        kv_line(out, "  ", 20, "Refinancing", &styled, theme);
    }
    for diff in fc.filing_text_diffs.iter().take(3) {
        let label = if diff.form == "8-K" {
            format!("8-K {}", diff_item_short_label(&diff.item_code))
        } else {
            format!("{} {}", diff.form, diff_item_short_label(&diff.item_code))
        };
        // Explicit paragraph counter — bare +/- is ambiguous (items? words?).
        let mut summary = format!(
            "+{}/-{} paragraphs",
            diff.added_paragraphs, diff.removed_paragraphs
        );
        if let Some(kw) = diff.risk_keywords.as_deref() {
            summary.push_str(&format!(" [{}]", capitalize_first(kw)));
        }
        let styled = if diff.risk_keywords.is_some() {
            theme.warning(&summary)
        } else {
            summary
        };
        kv_line(out, "  ", 20, &label, &styled, theme);
    }
    if let MetricValue::NotApplicable { reason, .. } = &fc.forensics.sbc_fcf {
        append_reason(out, Some(reason.as_str()), theme);
    }
}

/// Short (<=16 char) filing-diff item label so form + item stays within the
/// 20-char `kv_line` label column and never loses its separator.
pub(super) fn diff_item_short_label(item_code: &str) -> &str {
    match item_code {
        "risk_factors" => "Risk factors",
        "legal_proceedings" => "Legal",
        "mda" => "MD&A",
        "liquidity" => "Liquidity",
        "critical_accounting" => "Critical acctg",
        "executive_comp" => "Exec comp",
        "say_on_pay" => "Say on pay",
        "golden_parachutes" => "Parachute",
        "clawback" => "Clawback",
        "related_party" => "Related",
        "4.02" => "Non-reliance",
        "1.03" => "Bankruptcy",
        "1.05" => "Cyber incident",
        "5.02" => "Officer change",
        "2.02" => "Earnings release",
        "1.01" => "Material agrmt",
        "1.02" => "Agrm terminated",
        "2.01" => "Acquisition",
        "2.05" => "Exit costs",
        "2.06" => "Impairment",
        "8.01" => "Other events",
        other => other,
    }
}

pub(super) fn append_market_quote(out: &mut String, q: &MarketQuoteStats, theme: &Theme) {
    append_section_header(out, "MARKET", Some(q.status), q.as_of.as_deref(), theme);
    if q.status == MetricStatus::Missing {
        // No data at all: omit the metric template, keep only the reason.
        append_reason(out, q.reason.as_deref(), theme);
        return;
    }
    kv_line(
        out,
        "  ",
        18,
        "Price",
        &style_missing_or_plain(&fmt_opt_usd(q.price_usd), q.price_usd.is_none(), theme),
        theme,
    );
    // `-$7.94 (-5.7%)`: the percent leg is parenthetical, so it joins with a
    // space instead of the `·` separator.
    let usd_leg = q.change_usd.map_or_default(|v| fmt_opt_signed_usd(Some(v)));
    let pct_leg = q
        .change_pct
        .map_or_default(|v| format!("({})", fmt_opt_signed_pct(Some(v))));
    let change_plain = match (usd_leg.is_empty(), pct_leg.is_empty()) {
        (false, false) => format!("{usd_leg} {pct_leg}"),
        (false, true) => usd_leg,
        (true, false) => pct_leg,
        (true, true) => MISSING.to_string(),
    };
    let change_styled = match q.change_usd {
        Some(v) if v > 0.0 => theme.positive(&change_plain),
        Some(v) if v < 0.0 => theme.danger(&change_plain),
        _ => theme.muted(&change_plain),
    };
    kv_line(out, "  ", 18, "Change", &change_styled, theme);
    kv_line(
        out,
        "  ",
        18,
        "Previous close",
        &style_missing_or_plain(
            &fmt_opt_usd(q.prev_close_usd),
            q.prev_close_usd.is_none(),
            theme,
        ),
        theme,
    );
    append_reason(out, q.reason.as_deref(), theme);
}

pub(super) fn append_insider_stats(out: &mut String, ins: &InsiderStats, theme: &Theme) {
    append_section_header(
        out,
        "INSIDERS · SEC Form 4, 90 days",
        Some(ins.status),
        None,
        theme,
    );
    if ins.status == MetricStatus::Missing {
        kv_line(out, "  ", 19, "Activity", &theme.muted(MISSING), theme);
        append_reason(out, ins.reason.as_deref(), theme);
        return;
    }
    let buys_plain = format!(
        "{} · {} · {} · {}",
        ins.discretionary_buys.tx_count,
        fmt_compact_usd(ins.discretionary_buys.total_usd),
        plural(
            ins.discretionary_buys.distinct_insiders,
            "insider",
            "insiders"
        ),
        plural(
            ins.discretionary_buys.cluster_count_14d,
            "cluster",
            "clusters"
        )
    );
    let buys_styled = if ins.discretionary_buys.tx_count > 0 {
        theme.positive(&buys_plain)
    } else {
        theme.muted(&buys_plain)
    };
    kv_line(out, "  ", 19, "Discretionary buys", &buys_styled, theme);

    let plan_plain = format!(
        "{} · {} · {}",
        ins.plan_10b5_1_sells.tx_count,
        fmt_compact_usd(ins.plan_10b5_1_sells.total_usd),
        plural(
            ins.plan_10b5_1_sells.distinct_insiders,
            "insider",
            "insiders"
        )
    );
    kv_line(
        out,
        "  ",
        19,
        "10b5-1 sells",
        &theme.muted(&plan_plain),
        theme,
    );

    let other_plain = format!(
        "{} · {} · {} · {}",
        ins.other_sells.tx_count,
        fmt_compact_usd(ins.other_sells.total_usd),
        plural(ins.other_sells.distinct_insiders, "insider", "insiders"),
        plural(ins.other_sells.cluster_count_14d, "cluster", "clusters")
    );
    let other_styled = if ins.other_sells.tx_count == 0 {
        theme.muted(&other_plain)
    } else if ins.other_sells.total_usd >= 1_000_000.0 || ins.other_sells.cluster_count_14d > 0 {
        theme.danger(&other_plain)
    } else {
        theme.warning(&other_plain)
    };
    kv_line(out, "  ", 19, "Other sells", &other_styled, theme);

    if let Some(t) = &ins.ten_pct_owner_summary {
        let owners_plain = format!(
            "buys {} · sells {} · {} owners",
            fmt_compact_usd(t.buys_usd),
            fmt_compact_usd(t.sells_usd),
            t.distinct_owners
        );
        kv_line(out, "  ", 19, "10% owners", &owners_plain, theme);
    }
    append_reason(out, ins.reason.as_deref(), theme);
}

pub(super) fn render_filings_and_headlines(
    out: &mut String,
    recent_filings: &RecentFilingsStats,
    headlines: &CompactTable,
    show_urls: bool,
    theme: &Theme,
) {
    if let Some(tbl) = &recent_filings.items {
        let _ = writeln!(out, "\n{}", theme.header("RECENT SEC FILINGS"));
        for row in tbl.rows.iter().take(5) {
            let date = fmt_timestamp(json_str(tbl.cell(row, "date")));
            let summary = human_filing_summary(json_str(tbl.cell(row, "summary")));
            let date_w = date.chars().count();
            let wrapped = wrap_plain_text(
                &summary,
                theme.max_width().saturating_sub(4 + date_w + 1),
                theme.max_width().saturating_sub(4),
            );
            if let Some((first, rest)) = wrapped.split_first() {
                let _ = writeln!(out, "  - {} {first}", theme.muted(&date));
                for cont in rest {
                    let _ = writeln!(out, "    {cont}");
                }
            }
            append_url_line(
                out,
                "    ",
                tbl.cell(row, "url").and_then(Value::as_str),
                show_urls,
                theme,
            );
        }
    }
    if !headlines.rows.is_empty() {
        let inputs: Vec<HeadlineInput<'_>> = headlines
            .rows
            .iter()
            .map(|row| HeadlineInput {
                date: headlines.cell(row, "date").and_then(Value::as_str),
                source: headlines.cell(row, "source").and_then(Value::as_str),
                title: headlines
                    .cell(row, "text")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
                url: headlines.cell(row, "url").and_then(Value::as_str),
            })
            .collect();
        let mut section = String::new();
        if append_formatted_headlines(&mut section, &inputs, Some(6), show_urls, theme) > 0 {
            let _ = writeln!(out, "\n{}", theme.header("HEADLINES"));
            out.push_str(&section);
        }
    }
}

pub(super) fn human_filing_summary(summary: &str) -> String {
    let Some(open) = summary.find(" [") else {
        return summary.to_string();
    };
    let metadata_start = open + 2;
    let Some(relative_end) = summary[metadata_start..].find("]: ") else {
        return summary.to_string();
    };
    let metadata_end = metadata_start + relative_end;
    let metadata = &summary[metadata_start..metadata_end];
    let items = metadata
        .split_once('|')
        .map_or(metadata, |(items, _)| items);
    let items = items
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    if items.is_empty() {
        return summary.to_string();
    }
    let item_word = if items.contains(',') { "Items" } else { "Item" };
    format!(
        "{} ({} {}): {}",
        &summary[..open],
        item_word,
        items,
        &summary[metadata_end + 3..]
    )
}

pub(super) fn attention_signal(w: &WikiStats, theme: &Theme) -> String {
    if w.status == MetricStatus::Suspect {
        // Near-zero-views case: the pageview evidence alone in KEY SIGNALS;
        // the slug hypothesis and override advice stay in the section note.
        let summary = match w.reason.as_deref() {
            Some(r) if r.starts_with("possible redirect") => format!(
                "near-zero pageviews (median {}/day, 7d avg {}/day)",
                crate::stats::round2(w.median_90d_views_per_day.unwrap_or(0.0)),
                crate::stats::round2(w.avg_7d_views_per_day.unwrap_or(0.0)),
            ),
            other => other.unwrap_or("not available").to_string(),
        };
        return theme.warning(&format!("Suspect — {}", human_reason(&summary)));
    }
    match (w.ratio_7d_to_90d_median, w.percentile_90d) {
        (None, None) => theme.muted(&unavailable(w.reason.as_deref())),
        (ratio, pctl) => {
            let text = format!(
                "Wikipedia views {}",
                join_present(&[
                    ratio.map(fmt_ratio),
                    pctl.map(|p| format!("{} (90d)", fmt_pctl(p))),
                ])
            );
            style_attention_pctl(w.percentile_90d, &text, theme)
        }
    }
}

pub(super) fn positioning_signal(f: &FinraShortStats, theme: &Theme) -> String {
    if f.status == MetricStatus::Suspect {
        return theme.warning(&format!("Suspect — {}", unavailable(f.reason.as_deref())));
    }
    match (f.avg_10d_short_pct, f.percentile_90d) {
        (None, None) => theme.muted(&unavailable(f.reason.as_deref())),
        (avg, pctl) => {
            let text = format!(
                "FINRA short-volume share {}",
                join_present(&[
                    avg.map(|v| format!("{} (10d avg)", fmt_pct(v))),
                    pctl.map(|p| format!("{} (90d)", fmt_pctl(p))),
                ])
            );
            style_short_pctl(f.percentile_90d, &text, theme)
        }
    }
}

pub(super) fn insider_signal(d: &TickerDossier, theme: &Theme) -> String {
    let i = &d.insiders;
    if i.status == MetricStatus::Suspect {
        theme.warning(&format!("Suspect — {}", unavailable(i.reason.as_deref())))
    } else if i.status == MetricStatus::Missing {
        theme.muted(&unavailable(i.reason.as_deref()))
    } else {
        let text = format!(
            "{} · {}",
            plural(
                i.discretionary_buys.distinct_insiders,
                "discretionary buyer",
                "discretionary buyers"
            ),
            plural(
                i.other_sells.distinct_insiders,
                "other seller",
                "other sellers"
            )
        );
        if i.discretionary_buys.distinct_insiders > 0 && i.other_sells.distinct_insiders == 0 {
            theme.positive(&text)
        } else if i.discretionary_buys.distinct_insiders == 0
            && i.other_sells.distinct_insiders >= 2
        {
            theme.danger(&text)
        } else if i.discretionary_buys.distinct_insiders == 0
            && i.other_sells.distinct_insiders == 0
        {
            theme.muted(&text)
        } else {
            text
        }
    }
}

pub(super) fn valuation_signal(v: &ValuationStats, theme: &Theme) -> String {
    if v.status == MetricStatus::Suspect {
        return theme.warning(&format!("Suspect — {}", unavailable(v.reason.as_deref())));
    }
    match (v.pe_ttm, v.pe_ttm_5y_pctl) {
        (None, None) => match v.status {
            MetricStatus::Thin => theme.warning("Limited — P/E missing"),
            _ => theme.muted(&unavailable(v.reason.as_deref())),
        },
        (pe, pctl) => {
            let text = join_present(&[
                pe.map(|x| format!("P/E {}", fmt_f64(x, 1))),
                pctl.map(|p| format!("{} (5y)", fmt_pctl(p))),
            ]);
            style_valuation_pctl(v.pe_ttm_5y_pctl, &text, theme)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_keeps_its_timestamp_and_missing_insiders_are_not_zero() {
        let quote = MarketQuoteStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-02-13T20:00:00Z".to_string()),
            source: Some("finnhub".to_string()),
            price_usd: Some(100.0),
            change_usd: Some(1.0),
            change_pct: Some(1.0),
            high_usd: None,
            low_usd: None,
            open_usd: None,
            prev_close_usd: Some(99.0),
        };
        let mut output = String::new();
        append_market_quote(&mut output, &quote, &Theme::plain());
        assert!(output.contains("MARKET [OK] · 2026-02-13 20:00 UTC"));
        // Percent leg is parenthetical: no `·` before the parentheses.
        assert!(output.contains("Change              +$1.00 (+1.0%)"));
        assert!(!output.contains("· (+1.0%)"));

        output.clear();
        append_insider_stats(
            &mut output,
            &crate::stats::compute_insider_stats(&[], false, 0),
            &Theme::plain(),
        );
        assert!(output.contains("Activity            —"));
        assert!(output.contains("SEC CIK unresolved"));
        assert!(!output.contains("Discretionary buys 0"));
        assert!(!output.contains("10b5-1 sells       0"));
    }

    fn wiki_fixture(ratio: Option<f64>, pctl: Option<f64>) -> WikiStats {
        WikiStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: None,
            slug: None,
            slug_verified: false,
            spike_context: None,
            avg_7d_views_per_day: None,
            median_90d_views_per_day: None,
            ratio_7d_to_90d_median: ratio,
            percentile_90d: pctl,
            log_mad_z: None,
            sample_days: 90,
        }
    }

    #[test]
    fn key_signals_carry_headline_figures_alongside_percentiles() {
        let attention = attention_signal(&wiki_fixture(Some(3.94), Some(74.0)), &Theme::plain());
        assert!(
            attention.contains("Wikipedia views 3.94x · 74th percentile (90d)"),
            "self-contained signal: {attention}"
        );
        // Ratio-only and pctl-only still read as one line.
        assert!(
            attention_signal(&wiki_fixture(Some(3.94), None), &Theme::plain())
                .contains("Wikipedia views 3.94x")
        );
        assert!(
            attention_signal(&wiki_fixture(None, None), &Theme::plain()).contains("Not available")
        );

        let finra = FinraShortStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: None,
            avg_10d_short_pct: Some(43.2),
            median_90d_short_pct: None,
            latest_short_pct: None,
            latest_vs_10d_avg_pp: None,
            latest_short_vol_shares: None,
            latest_total_vol_shares: None,
            percentile_90d: Some(92.0),
            sample_days: 90,
        };
        assert!(
            positioning_signal(&finra, &Theme::plain())
                .contains("FINRA short-volume share 43.2% (10d avg) · 92nd percentile (90d)")
        );

        let valuation = ValuationStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: None,
            sources: vec![],
            confidence_flag: None,
            market_cap_usd: None,
            enterprise_value_usd: None,
            pe_ttm: Some(14.8),
            pe_ttm_5y_median: None,
            pe_ttm_5y_pctl: Some(0.0),
            forward_pe: None,
            pb: None,
            pb_5y_median: None,
            pb_5y_pctl: None,
            ev_ebitda: None,
            ev_ebitda_5y_median: None,
            ev_ebitda_5y_pctl: None,
            fcf_yield_pct: None,
            operating_margin_ttm_pct: None,
            net_cash_pct_mcap: None,
            gross_buyback_yield_pct: None,
            net_diluted_share_chg_yoy_pct: None,
            week_52_high_usd: None,
            week_52_low_usd: None,
            ev_components: None,
            fcf_yield_basis: None,
            suppressed_multiples: vec![],
        };
        assert!(
            valuation_signal(&valuation, &Theme::plain())
                .contains("P/E 14.8 · 0th percentile (5y)"),
            "self-contained valuation signal"
        );
    }

    #[test]
    fn earnings_section_merges_estimates_next_report_and_history() {
        let rev = crate::stats::EpsRevisionStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: None,
            target_period: None,
            eps_current_usd: Some(2.94),
            rev_30d_pct: Some(-1.2),
            rev_90d_pct: Some(0.4),
            confidence_flag: None,
            snapshot_days: 23,
        };
        let earnings = EarningsStats {
            status: MetricStatus::Ok,
            reason: Some("Local EPS revision history accumulating (3/23 days)".to_string()),
            as_of: Some("2026-12-03".to_string()),
            upcoming: Some(crate::stats::UpcomingEarningsSummary {
                date: "2027-02-23".to_string(),
                hour: None,
                quarter: None,
                year: None,
                eps_estimate_usd: Some(2.94),
                revenue_estimate_usd: Some(133.38e9),
            }),
            beats_count: Some(4),
            misses_count: Some(0),
            recent_surprises: None,
        };
        let mut out = String::new();
        append_earnings_section(&mut out, &rev, &earnings, &Theme::plain());
        assert!(out.contains("EARNINGS [OK] · 2026-12-03"));
        assert!(
            out.contains("Estimates           EPS est $2.94 · 30d -1.2% · 90d +0.4%"),
            "estimates row: {out}"
        );
        assert!(
            out.contains("Next report         2027-02-23 · rev est $133.38B"),
            "EPS estimate must not duplicate the Estimates row: {out}"
        );
        assert!(out.contains("History             4 beats · 0 misses"));
        assert!(out.contains("Note: Local EPS revision history accumulating"));
        assert_eq!(out.matches("EPS est $2.94").count(), 1, "no duplicate");
    }

    #[test]
    fn sec_fundamentals_show_basis_period_end_and_yoy_label() {
        let f = SecFundamentalsStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-10-25".to_string()),
            latest_quarterly_revenue_usd: Some(1.0e9),
            latest_quarterly_eps_diluted_usd: Some(0.45),
            yoy_revenue_growth_pct: Some(8.0),
            recent_periods: Some(CompactTable::new(
                &["fiscal_period"],
                vec![vec![serde_json::json!("Q3")]],
            )),
        };
        let mut out = String::new();
        append_sec_fundamentals_section(&mut out, &f, &Theme::plain());
        assert!(out.contains("SEC FUNDAMENTALS [OK] · 2026-10-25"));
        assert!(out.contains("Basis               Q3 (single quarter)"));
        assert!(out.contains("Revenue / EPS       $1.00B / $0.45"));
        assert!(out.contains("Revenue growth YoY  +8.0%"));
    }

    #[test]
    fn retail_chatter_mentions_show_relative_jump() {
        let rc = RetailChatterStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: None,
            source: None,
            sample_days: 30,
            rank: Some(5),
            rank_24h_ago: Some(8),
            mentions_24h: Some(1244),
            mentions_24h_ago: Some(320),
            upvotes_24h: None,
            percentile_90d: None,
            mentions_log_mad_z: None,
        };
        let mut out = String::new();
        append_retail_chatter_section(&mut out, &rc, &Theme::plain());
        assert!(
            out.contains("Mentions            1,244 · previous 320 (3.89x)"),
            "relative jump inline: {out}"
        );
    }

    #[test]
    fn forensics_backs_working_capital_flags_with_figures() {
        use crate::stats::{CapitalStats, ForensicsStats, WorkingCapitalDivergenceProfile};
        let fc = FundamentalContext {
            issuer_class: IssuerClass::GeneralCorporate,
            forensics: ForensicsStats {
                issuer_class: IssuerClass::GeneralCorporate,
                sbc_fcf: MetricValue::unavailable(&["ocf"]),
                dilution: MetricValue::unavailable(&["diluted_shares"]),
                sloan_accruals: MetricValue::unavailable(&["current_assets"]),
                piotroski: MetricValue::unavailable(&["net_income"]),
                beneish: MetricValue::unavailable(&["revenue"]),
                working_capital_divergence: MetricValue::computed(
                    WorkingCapitalDivergenceProfile {
                        ar_growth_minus_revenue_pp: 12.4,
                        inventory_growth_minus_revenue_pp: Some(15.2),
                        inventory_growth_minus_cogs_pp: None,
                    },
                    None,
                ),
                roic: MetricValue::unavailable(&["operating_income"]),
            },
            expectations: MetricValue::not_applicable(
                IssuerClass::GeneralCorporate,
                "expectations",
            ),
            capital: CapitalStats {
                issuer_class: IssuerClass::GeneralCorporate,
                waterfall_ttm: MetricValue::unavailable(&["ocf"]),
                waterfall_period_basis: None,
                buyback_efficiency: MetricValue::unavailable(&["buybacks"]),
                refinancing: MetricValue::unavailable(&["total_debt"]),
            },
            filing_text_diffs: vec![],
            forensic_summary: Default::default(),
        };
        let mut out = String::new();
        render_fundamental_context(&mut out, &fc, &Theme::plain());
        assert!(
            out.contains("AR / inv vs rev     AR +12.4 pp · inv +15.2 pp"),
            "flags are never orphaned: {out}"
        );
    }

    #[test]
    fn filing_and_headline_sections_toggle_optional_source_urls() {
        let filings = RecentFilingsStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: None,
            latest_10q_accession: None,
            latest_10k_accession: None,
            items: Some(CompactTable::new(
                &["date", "summary", "url"],
                vec![vec![
                    serde_json::json!("2026-12-04"),
                    serde_json::json!(
                        "8-K [5.02,9.01 | primary_html]: Officer change and exhibits"
                    ),
                    serde_json::json!("https://www.sec.gov/Archives/edgar/data/1/filing.htm"),
                ]],
            )),
        };
        let headlines = CompactTable::new(
            &["id", "date", "source", "text", "url"],
            vec![
                vec![
                    serde_json::json!("H1"),
                    serde_json::json!("2026-12-04"),
                    serde_json::json!("finnhub"),
                    serde_json::json!("Example article"),
                    serde_json::json!("https://example.com/article"),
                ],
                vec![
                    serde_json::json!("H2"),
                    serde_json::json!("2026-12-03"),
                    serde_json::json!("yahoo"),
                    serde_json::json!("Legacy article without a URL"),
                    serde_json::Value::Null,
                ],
            ],
        );

        let mut hidden = String::new();
        render_filings_and_headlines(&mut hidden, &filings, &headlines, false, &Theme::plain());
        assert!(hidden.contains("8-K (Items 5.02, 9.01): Officer change and exhibits"));
        assert_eq!(
            human_filing_summary("8-K [2.02]: Beat estimates"),
            "8-K (Item 2.02): Beat estimates"
        );
        assert!(!hidden.contains("primary_html"));
        assert!(!hidden.contains("URL:"));
        assert!(hidden.contains("Legacy article without a URL"));

        let mut shown = String::new();
        render_filings_and_headlines(&mut shown, &filings, &headlines, true, &Theme::plain());
        assert!(shown.contains("    URL: https://www.sec.gov/Archives/edgar/data/1/filing.htm\n"));
        assert!(shown.contains("    URL: https://example.com/article\n"));
        assert_eq!(shown.matches("    URL: https://").count(), 2);
        assert!(shown.contains("Legacy article without a URL"));
    }

    #[test]
    fn cjk_headline_prefix_uses_display_width() {
        let title = "A developing story with enough detail to require wrapping".repeat(3);
        let items = [HeadlineInput {
            date: Some("2026-01-02"),
            source: Some("路透社"),
            title: &title,
            url: None,
        }];
        let theme = Theme::plain();
        let mut output = String::new();
        append_formatted_headlines(&mut output, &items, None, false, &theme);
        assert!(output.contains("路透社"));
        assert!(output.lines().count() > 1);
        assert!(
            output
                .lines()
                .all(|line| visible_width(line) <= theme.max_width())
        );
    }

    #[test]
    fn data_status_derives_counts_from_section_statuses() {
        let mut out = String::new();
        append_data_status(
            &mut out,
            &[
                MetricStatus::Ok,
                MetricStatus::Missing,
                MetricStatus::Missing,
                MetricStatus::Thin,
                MetricStatus::Suspect,
            ],
            &[],
            false,
            &Theme::plain(),
        );
        assert!(out.contains("Data status: PARTIAL — 2 unavailable, 1 limited, 1 check source"));

        out.clear();
        append_data_status(&mut out, &[MetricStatus::Ok], &[], false, &Theme::plain());
        assert!(out.contains("Data status: READY — no source warnings"));

        out.clear();
        append_data_status(
            &mut out,
            &[],
            &[SourceErrorRecord {
                source: "wikipedia".into(),
                message: "boom".into(),
            }],
            false,
            &Theme::plain(),
        );
        assert!(out.contains(
            "Data status: PARTIAL — 1 source warning(s); available cached values retained"
        ));
    }

    #[test]
    fn data_status_flags_unresolved_identity() {
        let mut out = String::new();
        append_data_status(
            &mut out,
            &[
                MetricStatus::Missing,
                MetricStatus::Missing,
                MetricStatus::Suspect,
            ],
            &[],
            true,
            &Theme::plain(),
        );
        assert!(out.contains("Data status: PARTIAL — 2 unavailable, 1 check source"));
        assert!(out.contains("No source confirmed this symbol; verify the ticker and wiki slug."));
    }
}
