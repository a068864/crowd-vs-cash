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
    append_data_status(
        &mut out,
        d.data_completeness.readiness,
        (
            d.data_completeness.missing_count,
            d.data_completeness.thin_count,
            d.data_completeness.suspect_count,
        ),
        &d.source_errors,
        d.data_completeness.identity_unresolved,
        theme,
    );
    append_confidence_cap(
        &mut out,
        &d.data_completeness.confidence_cap,
        &d.data_completeness.cap_reasons,
        theme,
    );
    let _ = writeln!(out, "{}", theme.divider(78));

    let _ = writeln!(
        out,
        "\n{} {}",
        theme.header("KEY SIGNALS"),
        theme.muted("— factual indicators, not a recommendation")
    );
    kv(
        &mut out,
        "  ",
        "Crowd attention",
        &attention_signal(&d.attention.wikipedia, theme),
        theme,
    );
    kv(
        &mut out,
        "  ",
        "Positioning",
        &positioning_signal(&d.short_volume, theme),
        theme,
    );
    kv(
        &mut out,
        "  ",
        "Cash / insiders",
        &insider_signal(d, theme),
        theme,
    );
    kv(
        &mut out,
        "  ",
        "Valuation",
        &valuation_signal(&d.market_context.valuation, theme),
        theme,
    );
    if let Some(assessment) = &d.divergence_context.contrarian_regime
        && let Some(regime) = assessment.regime
    {
        let (label, tone) = match regime {
            crate::stats::ContrarianRegime::ContrarianNeglect => {
                let tier = match assessment.conviction_tier {
                    Some(crate::stats::ContrarianConvictionTier::Elevated) => {
                        " (elevated — discretionary insider buying)"
                    }
                    _ => " (standard)",
                };
                (format!("Contrarian neglect{tier}"), Tone::Positive)
            }
            crate::stats::ContrarianRegime::CrowdedValueTrap => {
                let reasons: Vec<&str> = assessment
                    .reasons
                    .iter()
                    .map(|r| human_trap_reason(r))
                    .collect();
                (
                    format!("Crowded value trap ({})", reasons.join(", ")),
                    Tone::Danger,
                )
            }
        };
        kv_tone(&mut out, "  ", "Regime", &label, tone, theme);
    }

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
        let mult_row = |cur: Option<f64>,
                        med: Option<f64>,
                        band: Option<PercentileBand>,
                        pctl: Option<f64>| {
            join_present(&[
                cur.map(|x| fmt_f64(x, 1)),
                med.map(|x| format!("5y median {}", fmt_f64(x, 1))),
                pctl.map(|p| style_valuation_band(band, &fmt_pctl(p), theme)),
            ])
        };
        let rows: Vec<(&str, String)> = vec![
            (
                "Market cap",
                v.market_cap_usd.map_or_default(fmt_compact_usd),
            ),
            (
                "Enterprise value",
                v.enterprise_value_usd.map_or_default(fmt_compact_usd),
            ),
            (
                "P/E",
                mult_row(v.pe_ttm, v.pe_ttm_5y_median, v.pe_5y_band, v.pe_ttm_5y_pctl),
            ),
            (
                "Forward P/E",
                v.forward_pe.map_or_default(|x| fmt_f64(x, 1)),
            ),
            (
                "Price / book",
                mult_row(v.pb, v.pb_5y_median, v.pb_5y_band, v.pb_5y_pctl),
            ),
            (
                "EV / EBITDA",
                mult_row(
                    v.ev_ebitda,
                    v.ev_ebitda_5y_median,
                    v.ev_ebitda_5y_band,
                    v.ev_ebitda_5y_pctl,
                ),
            ),
            (
                "FCF yield",
                v.fcf_yield_pct
                    .map_or_default(|x| style_signal(v.fcf_yield_tone, &fmt_pct(x), theme)),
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
                    .map_or_default(|x| style_signal(v.buyback_yield_tone, &fmt_pct(x), theme)),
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
                kv(&mut out, "  ", label, &value, theme);
            }
        }
        if !missing.is_empty() {
            kv_tone(
                &mut out,
                "  ",
                "Missing",
                &missing.join(", "),
                Tone::Muted,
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
        kv(&mut out, "  ", "Counts", &counts_display, theme);
        // One paired buy/sell reading, sample size, and the explicit MoM buy
        // delta: `81.7% / 2.8% (71 analysts) · buy -14.0 pp MoM`.
        let pair = match (&r.buy_pct, &r.sell_pct) {
            (Some(b), Some(s)) => match r.crowding {
                AnalystCrowding::CrowdedBuy => {
                    format!("{} / {}", theme.warning(&fmt_pct(*b)), fmt_pct(*s))
                }
                AnalystCrowding::CrowdedSellHold => {
                    format!("{} / {}", theme.positive(&fmt_pct(*b)), fmt_pct(*s))
                }
                AnalystCrowding::Neutral | AnalystCrowding::Unrated => {
                    format!("{} / {}", fmt_pct(*b), fmt_pct(*s))
                }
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
        kv(&mut out, "  ", "Buy / sell", &buy_sell_display, theme);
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
        "Comparison",
        join_present(&[
            w.ratio_7d_to_90d_median.map(|r| fmt_opt_ratio(Some(r))),
            w.percentile_90d
                .map(|p| style_attention_band(w.percentile_band, &fmt_pctl(p), theme)),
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
        "Comparison",
        join_present(&[
            nv.ratio_3d_to_90d_median.map(|r| fmt_opt_ratio(Some(r))),
            nv.percentile_90d
                .map(|p| style_attention_band(nv.percentile_band, &fmt_pctl(p), theme)),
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
        "Comparison",
        join_present(&[
            f.latest_vs_10d_avg_pp
                .map(|d| format!("{} vs 10d average", fmt_opt_pp(Some(d)))),
            f.percentile_90d
                .map(|p| style_short_band(f.percentile_band, &fmt_pctl(p), theme)),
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
    if !d.degraded_sources.is_empty() {
        let _ = writeln!(out, "\n{}", theme.warning("DEGRADED SOURCES"));
        for ds in &d.degraded_sources {
            let last_good = ds.last_good_sync_utc.as_deref().unwrap_or("never");
            let _ = writeln!(
                out,
                "  - {} ({}, last clean sync: {})",
                ds.source_name,
                ds.failure_kind.as_str(),
                last_good
            );
        }
    }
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
        if estimates.is_empty() {
            kv_tone(out, "  ", "Estimates", MISSING, Tone::Muted, theme);
        } else {
            kv(out, "  ", "Estimates", &estimates, theme);
        }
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
        kv(out, "  ", "Next report", &next, theme);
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
        kv(out, "  ", "History", &history, theme);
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
    if let Some(basis) = f.latest_period_basis_label.as_deref() {
        kv_present(out, "  ", "Basis", basis.to_string(), theme);
    }
    let rev = f.latest_quarterly_revenue_usd.map(fmt_compact_usd);
    let eps = f
        .latest_quarterly_eps_diluted_usd
        .map(|x| fmt_opt_usd(Some(x)));
    match (&rev, &eps) {
        (Some(a), Some(b)) => kv(out, "  ", "Revenue / EPS", &format!("{a} / {b}"), theme),
        (Some(a), None) => kv(out, "  ", "Revenue / EPS", a, theme),
        (None, Some(b)) => kv(out, "  ", "Revenue / EPS", b, theme),
        (None, None) => kv_tone(out, "  ", "Revenue / EPS", MISSING, Tone::Muted, theme),
    }
    kv_tone(
        out,
        "  ",
        "Revenue growth YoY",
        &fmt_opt_signed_pct(f.yoy_revenue_growth_pct),
        tone_from_signal(crate::stats::classify_signed_tone(f.yoy_revenue_growth_pct)),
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
        "Rank",
        join_present(&[
            rc.rank.map(|n| fmt_opt_i64(Some(n))),
            rc.rank_24h_ago
                .map(|n| format!("previous {}", fmt_opt_i64(Some(n)))),
        ]),
        theme,
    );
    kv_present(
        out,
        "  ",
        "Mentions",
        join_present(&[
            rc.mentions_24h.map(|n| fmt_opt_i64(Some(n))),
            rc.mentions_24h_ago.map(|n| match rc.mentions_24h_ratio {
                Some(ratio) => format!("previous {} ({})", fmt_opt_i64(Some(n)), fmt_ratio(ratio)),
                None => format!("previous {}", fmt_opt_i64(Some(n))),
            }),
            rc.percentile_90d
                .map(|p| style_attention_band(rc.percentile_band, &fmt_pctl(p), theme)),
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
    kv_tone(out, "  ", "Issuer class", issuer_label, Tone::Muted, theme);
    if fc.forensic_summary.value_trap_gate_active {
        let val = if fc.forensic_summary.value_trap_signals.is_empty() {
            "ACTIVE".to_string()
        } else {
            format!(
                "ACTIVE ({})",
                fc.forensic_summary.value_trap_signals.join(", ")
            )
        };
        kv_tone(out, "  ", "Value-trap gate", &val, Tone::Danger, theme);
    } else if !fc.forensic_summary.archetype_tags.is_empty() {
        kv_tone(
            out,
            "  ",
            "Value-trap gate",
            "Inactive",
            Tone::Positive,
            theme,
        );
    }
    let f = &fc.forensics;
    if let MetricValue::Computed { value: v, .. } = &f.sbc_fcf {
        let fcf = if v.fcf_negative {
            theme.danger(&fmt_compact_usd(v.fcf_ttm_usd))
        } else {
            fmt_compact_usd(v.fcf_ttm_usd)
        };
        kv(
            out,
            "  ",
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
        let (text, tone) = match v.headline_cagr_pct {
            Some(c) => (
                format!(
                    "{c:.1}%{}",
                    if v.split_adjusted { " (split-adj)" } else { "" }
                ),
                match v.dilution_band {
                    DilutionBand::Shrinking => Tone::Positive,
                    DilutionBand::ChronicDilution => Tone::Danger,
                    DilutionBand::Neutral => Tone::Plain,
                },
            ),
            None => (MISSING.to_string(), Tone::Plain),
        };
        kv_tone(out, "  ", "Share CAGR", &text, tone, theme);
    }
    if let MetricValue::Computed { value: v, .. } = &f.sloan_accruals {
        let text = format!("{:.1}%", v.ratio_pct);
        let tone = match v.band {
            AccrualBand::High => Tone::Danger,
            AccrualBand::Elevated => Tone::Warning,
            AccrualBand::Normal => Tone::Plain,
        };
        kv_tone(out, "  ", "Sloan accruals", &text, tone, theme);
    }
    if let MetricValue::Computed { value: v, .. } = &f.piotroski {
        let text = if v.available_components == 9 {
            v.score.to_string()
        } else {
            format!("{}/{}", v.score, v.available_components)
        };
        let tone = if v.is_weak {
            Tone::Warning
        } else {
            Tone::Plain
        };
        kv_tone(out, "  ", "Piotroski F", &text, tone, theme);
    }
    if let MetricValue::Computed { value: v, .. } = &f.beneish {
        let styled = match (v.m_score, v.zone) {
            (Some(m), BeneishZone::ManipulationWindow) => theme.danger(&format!("{m:.2}")),
            (Some(m), BeneishZone::GreyZone) => theme.warning(&format!("{m:.2}")),
            (Some(m), _) => format!("{m:.2}"),
            (None, _) => MISSING.to_string(),
        };
        let label = if v.restated_inputs {
            format!("{styled} {}", theme.muted("[amended inputs]"))
        } else {
            styled
        };
        kv(out, "  ", "Beneish M", &label, theme);
    }
    if let MetricValue::Computed { value: v, .. } = &f.working_capital_divergence {
        let legs = join_present(&[
            Some(format!("AR {:+.1} pp", v.ar_growth_minus_revenue_pp)),
            v.inventory_growth_minus_revenue_pp
                .map(|g| format!("inv {g:+.1} pp")),
        ]);
        let tone = if v.is_divergent {
            Tone::Warning
        } else {
            Tone::Plain
        };
        kv_tone(out, "  ", "AR / inv vs rev", &legs, tone, theme);
    }
    if let MetricValue::Computed { value: v, .. } = &f.roic {
        let text = fmt_opt_pct(v.roic_5y_median_pct);
        let tone = if v.is_compounding_moat {
            Tone::Positive
        } else {
            Tone::Plain
        };
        kv_tone(out, "  ", "ROIC med 5y", &text, tone, theme);
    }
    if let MetricValue::Computed { value: v, .. } = &fc.expectations {
        let (text, tone) = match (&v.expectations_gap, v.expectations_gap_pp) {
            (MetricValue::Computed { .. }, Some(gap_pp)) => (
                format!("{gap_pp:+.1}pp"),
                match v.stance {
                    ExpectationsStance::AccelerationPriced => Tone::Warning,
                    ExpectationsStance::DecelerationPriced | ExpectationsStance::Neutral => {
                        Tone::Positive
                    }
                },
            ),
            (MetricValue::NotApplicable { .. }, _) => ("n/a".to_string(), Tone::Plain),
            _ => (MISSING.to_string(), Tone::Muted),
        };
        kv_tone(out, "  ", "Implied-realized", &text, tone, theme);
    }
    if let MetricValue::Computed { value: v, .. } = &fc.capital.refinancing {
        let tier = capitalize_first(v.tier.as_str());
        let tone = match v.tier {
            crate::stats::RefinancingTier::Comfortable => Tone::Positive,
            crate::stats::RefinancingTier::Elevated => Tone::Warning,
            crate::stats::RefinancingTier::Stressed => Tone::Danger,
        };
        kv_tone(out, "  ", "Refinancing", &tier, tone, theme);
    }
    for shock in &fc.forensics.acute_sec_shocks_90d {
        kv_tone(
            out,
            "  ",
            "Acute SEC shock",
            &format!("{} ({}) · {}", shock.form, shock.filing_date, shock.label),
            Tone::Danger,
            theme,
        );
    }
    for diff in fc.filing_text_diffs.iter().take(3) {
        let label = format!("{} {}", diff.form, diff_item_short_label(&diff.item_code));
        let mut summary = format!(
            "+{}/-{} paragraphs",
            diff.added_paragraphs, diff.removed_paragraphs
        );
        if diff.modal_hardening_count > 0 {
            summary.push_str(&format!(
                " · modal hardening ×{}",
                diff.modal_hardening_count
            ));
        }
        if let Some(kw) = diff.risk_keywords.as_deref() {
            summary.push_str(&format!(" [{}]", capitalize_first(kw)));
        }
        let tone = if diff.modal_hardening_count > 0 || diff.has_risk_keywords || diff.is_high_churn
        {
            Tone::Warning
        } else {
            Tone::Plain
        };
        kv_tone(out, "  ", &label, &summary, tone, theme);
        if let Some(drift) = diff.thesis_drift_excerpt.as_deref() {
            let _ = writeln!(out, "    {}", theme.muted(drift));
        }
    }
    if let MetricValue::NotApplicable { reason, .. } = &fc.forensics.sbc_fcf {
        append_reason(out, Some(reason.as_str()), theme);
    }
}

pub(super) fn human_trap_reason(code: &str) -> &str {
    match code {
        "deteriorating_accruals_or_cash_conversion" => "deteriorating accruals/cash",
        "negative_eps_revisions" => "falling EPS revisions",
        "discretionary_insider_selling_or_144_supply" => "discretionary insider selling",
        "acute_sec_debt_or_accounting_shock" => "acute SEC debt/accounting shock",
        other => other,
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
        "debt_covenants" => "Debt/covenants",
        "critical_accounting" => "Critical acctg",
        "executive_comp" => "Exec comp",
        "say_on_pay" => "Say on pay",
        "golden_parachutes" => "Parachute",
        "clawback" => "Clawback",
        "related_party" => "Related",
        "2.03" => "New debt oblig",
        "2.04" => "Debt accel",
        "4.01" => "Auditor change",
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
    kv_tone(
        out,
        "  ",
        "Price",
        &fmt_opt_usd(q.price_usd),
        if q.price_usd.is_none() {
            Tone::Muted
        } else {
            Tone::Plain
        },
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
    kv_tone(
        out,
        "  ",
        "Change",
        &change_plain,
        tone_from_signal(crate::stats::classify_signed_tone(q.change_usd)),
        theme,
    );
    kv_tone(
        out,
        "  ",
        "Previous close",
        &fmt_opt_usd(q.prev_close_usd),
        if q.prev_close_usd.is_none() {
            Tone::Muted
        } else {
            Tone::Plain
        },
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
        kv_tone(out, "  ", "Activity", MISSING, Tone::Muted, theme);
        append_reason(out, ins.reason.as_deref(), theme);
        return;
    }
    let fmt_leg = |tx_count: usize, total_usd: f64, insiders: usize, clusters: Option<usize>| {
        let mut s = format!(
            "{tx_count} · {} · {}",
            fmt_compact_usd(total_usd),
            plural(insiders, "insider", "insiders")
        );
        if let Some(c) = clusters {
            let _ = write!(s, " · {}", plural(c, "cluster", "clusters"));
        }
        s
    };
    let buys_plain = fmt_leg(
        ins.discretionary_buys.tx_count,
        ins.discretionary_buys.total_usd,
        ins.discretionary_buys.distinct_insiders,
        Some(ins.discretionary_buys.cluster_count_14d),
    );
    kv_tone(
        out,
        "  ",
        "Discretionary buys",
        &buys_plain,
        if ins.discretionary_buys.tx_count > 0 {
            Tone::Positive
        } else {
            Tone::Muted
        },
        theme,
    );

    let plan_plain = fmt_leg(
        ins.plan_10b5_1_sells.tx_count,
        ins.plan_10b5_1_sells.total_usd,
        ins.plan_10b5_1_sells.distinct_insiders,
        None,
    );
    kv_tone(out, "  ", "10b5-1 sells", &plan_plain, Tone::Muted, theme);

    let other_plain = fmt_leg(
        ins.other_sells.tx_count,
        ins.other_sells.total_usd,
        ins.other_sells.distinct_insiders,
        Some(ins.other_sells.cluster_count_14d),
    );
    let other_tone = tone_from_signal(ins.other_sells_tone.unwrap_or(SignalTone::Muted));
    kv_tone(out, "  ", "Other sells", &other_plain, other_tone, theme);

    if let Some(t) = &ins.ten_pct_owner_summary {
        let owners_plain = format!(
            "buys {} · sells {} · {} owners",
            fmt_compact_usd(t.buys_usd),
            fmt_compact_usd(t.sells_usd),
            t.distinct_owners
        );
        kv(out, "  ", "10% owners", &owners_plain, theme);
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
        let summary = if w.is_possible_redirect {
            format!(
                "near-zero pageviews (median {}/day, 7d avg {}/day)",
                crate::stats::round2(w.median_90d_views_per_day.unwrap_or(0.0)),
                crate::stats::round2(w.avg_7d_views_per_day.unwrap_or(0.0)),
            )
        } else {
            w.reason.as_deref().unwrap_or("not available").to_string()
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
            style_attention_band(w.percentile_band, &text, theme)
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
            style_short_band(f.percentile_band, &text, theme)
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
        match i.signal_regime {
            InsiderRegime::NetBuying => theme.positive(&text),
            InsiderRegime::ClusteredSelling => theme.danger(&text),
            InsiderRegime::Quiet => theme.muted(&text),
            InsiderRegime::Mixed => text,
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
            style_valuation_band(v.pe_5y_band, &text, theme)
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
            percentile_band: crate::stats::classify_percentile_band(pctl),
            is_possible_redirect: false,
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
            percentile_band: Some(PercentileBand::TopDecile),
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
            pe_5y_band: Some(PercentileBand::BottomDecile),
            pb_5y_band: None,
            ev_ebitda_5y_band: None,
            fcf_yield_tone: None,
            buyback_yield_tone: None,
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
            latest_period_basis_label: Some("Q3 (single quarter)".to_string()),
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
            percentile_band: None,
            mentions_24h_ratio: Some(1244.0 / 320.0),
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
                        is_divergent: true,
                    },
                    None,
                ),
                roic: MetricValue::unavailable(&["operating_income"]),
                refinancing_cliff: MetricValue::unavailable(&["short_term_debt"]),
                acute_sec_shocks_90d: Vec::new(),
                acute_sec_events_90d: Vec::new(),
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
                shareholder_yield: MetricValue::unavailable(&["ocf"]),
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
            DataReadiness::Partial,
            (2, 1, 1),
            &[],
            false,
            &Theme::plain(),
        );
        assert!(out.contains("Data status: PARTIAL — 2 unavailable, 1 limited, 1 check source"));

        out.clear();
        append_data_status(
            &mut out,
            DataReadiness::Ready,
            (0, 0, 0),
            &[],
            false,
            &Theme::plain(),
        );
        assert!(out.contains("Data status: READY — no source warnings"));

        out.clear();
        append_data_status(
            &mut out,
            DataReadiness::Partial,
            (0, 0, 0),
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
            DataReadiness::Partial,
            (2, 0, 1),
            &[],
            true,
            &Theme::plain(),
        );
        assert!(out.contains("Data status: PARTIAL — 2 unavailable, 1 check source"));
        assert!(out.contains("No source confirmed this symbol; verify the ticker and wiki slug."));
    }

    #[test]
    fn confidence_cap_and_value_trap_gate_render_within_width() {
        let mut out = String::new();
        let theme = Theme::plain();
        append_confidence_cap(
            &mut out,
            "low",
            &[
                "valuation is missing".into(),
                "3 persisted degraded sources (apewisdom:timeout, finnhub:timeout, google_news:timeout)".into(),
            ],
            &theme,
        );
        assert!(out.contains("Confidence cap: LOW"));
        assert!(out.contains("valuation is missing"));
        for line in out.lines() {
            assert!(visible_width(line) <= theme.max_width(), "overflow: {line}");
        }

        use crate::stats::{CapitalStats, ForensicsStats};
        let fc = FundamentalContext {
            issuer_class: IssuerClass::GeneralCorporate,
            forensics: ForensicsStats {
                issuer_class: IssuerClass::GeneralCorporate,
                sbc_fcf: MetricValue::unavailable(&["ocf"]),
                dilution: MetricValue::unavailable(&["diluted_shares"]),
                sloan_accruals: MetricValue::unavailable(&["current_assets"]),
                piotroski: MetricValue::unavailable(&["net_income"]),
                beneish: MetricValue::unavailable(&["revenue"]),
                working_capital_divergence: MetricValue::unavailable(&["ar"]),
                roic: MetricValue::unavailable(&["operating_income"]),
                refinancing_cliff: MetricValue::unavailable(&["short_term_debt"]),
                acute_sec_shocks_90d: Vec::new(),
                acute_sec_events_90d: Vec::new(),
            },
            expectations: MetricValue::unavailable(&["market_cap"]),
            capital: CapitalStats {
                issuer_class: IssuerClass::GeneralCorporate,
                waterfall_ttm: MetricValue::unavailable(&["ocf"]),
                waterfall_period_basis: None,
                buyback_efficiency: MetricValue::unavailable(&["buybacks"]),
                shareholder_yield: MetricValue::unavailable(&["ocf"]),
                refinancing: MetricValue::unavailable(&["total_debt"]),
            },
            filing_text_diffs: vec![],
            forensic_summary: crate::service::ForensicSummary {
                archetype_tags: vec!["general_corporate".into()],
                value_trap_gate_active: true,
                value_trap_signals: vec!["sloan_accruals_high".into(), "high_sbc_burn".into()],
                ..Default::default()
            },
        };
        let mut f_out = String::new();
        render_fundamental_context(&mut f_out, &fc, &theme);
        assert!(f_out.contains("Value-trap gate"));
        assert!(f_out.contains("ACTIVE (sloan_accruals_high, high_sbc_burn)"));
        for line in f_out.lines() {
            assert!(visible_width(line) <= theme.max_width(), "overflow: {line}");
        }
    }
}
