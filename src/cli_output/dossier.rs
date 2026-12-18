use super::*;

#[cfg(test)]
pub(crate) fn render_dossier(d: &TickerDossier, show_urls: bool, theme: &Theme) -> String {
    render_dossier_with_freshness(d, show_urls, None, theme)
}

pub(crate) fn render_dossier_with_freshness(
    d: &TickerDossier,
    show_urls: bool,
    freshness: Option<&crate::service::TickerCacheFreshness>,
    theme: &Theme,
) -> String {
    let mut out = String::new();
    let sym_suffix = format!(" ({})", d.symbol);
    let max_name_w = theme
        .max_width()
        .saturating_sub(visible_width(&sym_suffix))
        .max(1);
    let fitted_name = truncate_display_width(&d.name, max_name_w);
    let _ = writeln!(
        out,
        "{}",
        theme.header(&format!("{fitted_name}{sym_suffix}"))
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
    if let Some(f) = freshness.filter(|f| f.exists && f.is_stale) {
        let msg = match f.cache_age_hours.filter(|a| a.is_finite()) {
            Some(age) => format!(
                "Cache status: STALE (cached data {age:.1}h old exceeds TTL) — run cvc analyze {} --refresh.",
                d.symbol
            ),
            None => format!(
                "Cache status: STALE (cached data missing timestamps) — run cvc analyze {} --refresh.",
                d.symbol
            ),
        };
        append_wrapped_text(&mut out, "", "  ", &msg, theme, Tone::Warning);
    }
    let _ = writeln!(out, "{}", theme.divider(theme.max_width().min(78)));

    let key_signals_sub = "— factual indicators, not a recommendation";
    if visible_width("KEY SIGNALS") + 1 + visible_width(key_signals_sub) <= theme.max_width() {
        let _ = writeln!(
            out,
            "\n{} {}",
            theme.header("KEY SIGNALS"),
            theme.muted(key_signals_sub)
        );
    } else {
        let _ = writeln!(out, "\n{}", theme.header("KEY SIGNALS"));
        append_wrapped_text(&mut out, "  ", "  ", key_signals_sub, theme, Tone::Muted);
    }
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
        && let Some(headline) = assessment.display_headline()
    {
        let label = match regime {
            crate::stats::ContrarianRegime::ContrarianNeglect => headline,
            crate::stats::ContrarianRegime::CrowdedContestedCompounder
            | crate::stats::ContrarianRegime::ContestedCompounder
            | crate::stats::ContrarianRegime::CrowdedValueTrap
            | crate::stats::ContrarianRegime::ValueTrap
            | crate::stats::ContrarianRegime::CrowdedRichDivergence
            | crate::stats::ContrarianRegime::RichMultipleDivergence
            | crate::stats::ContrarianRegime::FundamentalDeterioration => {
                let reasons = assessment.dynamic_reason_labels();
                if reasons.is_empty() {
                    headline
                } else {
                    format!("{headline} ({})", reasons.join(", "))
                }
            }
        };
        let tone = match regime {
            crate::stats::ContrarianRegime::ContrarianNeglect => Tone::Positive,
            crate::stats::ContrarianRegime::CrowdedContestedCompounder
            | crate::stats::ContrarianRegime::ContestedCompounder => Tone::Warning,
            crate::stats::ContrarianRegime::CrowdedValueTrap
            | crate::stats::ContrarianRegime::ValueTrap
            | crate::stats::ContrarianRegime::CrowdedRichDivergence
            | crate::stats::ContrarianRegime::FundamentalDeterioration => Tone::Danger,
            crate::stats::ContrarianRegime::RichMultipleDivergence => {
                if assessment
                    .forensic_triggers
                    .iter()
                    .any(|t| t.is_hard_gate())
                {
                    Tone::Warning
                } else {
                    Tone::Muted
                }
            }
        };
        kv_tone(&mut out, "  ", "Regime", &label, tone, theme);
    }

    if !d.empirical_flags.is_empty() {
        let _ = writeln!(out, "\n{}", theme.header("SIGNAL DETAILS"));
        let avail = theme.max_width().saturating_sub(4).max(1);
        for flag in &d.empirical_flags {
            let label = if flag == "fundamental_deterioration"
                && d.divergence_context
                    .contrarian_regime
                    .as_ref()
                    .is_some_and(|r| {
                        r.crowd_state == crate::stats::CrowdState::Elevated
                            && !r.confidence_capped
                            && r.regime
                                == Some(crate::stats::ContrarianRegime::FundamentalDeterioration)
                    }) {
                human_flag("crowded_fundamental_deterioration")
            } else {
                human_flag(flag)
            };
            for (idx, part) in wrap_plain_text(&label, avail, avail).iter().enumerate() {
                let prefix = if idx == 0 { "  - " } else { "    " };
                let _ = writeln!(out, "{prefix}{}", style_flag(flag, part, theme));
            }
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
        let mult_row_display = |cur: Option<String>,
                                med: Option<f64>,
                                band: Option<PercentileBand>,
                                pctl: Option<f64>| {
            join_present(&[
                cur,
                med.map(|x| format!("5y median {}", fmt_f64(x, 1))),
                pctl.map(|p| style_valuation_band(band, &fmt_pctl(p), theme)),
            ])
        };
        let mult_row = |cur: Option<f64>,
                        med: Option<f64>,
                        band: Option<PercentileBand>,
                        pctl: Option<f64>| {
            mult_row_display(cur.map(|x| fmt_f64(x, 1)), med, band, pctl)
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
                if let Some(pe) = v.pe_ttm {
                    if pe > 200.0 {
                        mult_row_display(
                            Some(theme.muted(&fmt_pe_cli(pe, v.earnings_yield_ttm_pct))),
                            v.pe_ttm_5y_median,
                            v.pe_5y_band,
                            v.pe_ttm_5y_pctl,
                        )
                    } else {
                        mult_row(Some(pe), v.pe_ttm_5y_median, v.pe_5y_band, v.pe_ttm_5y_pctl)
                    }
                } else if let Some(sup) = v.pe_suppression_reason {
                    match sup {
                        crate::stats::PeSuppressionReason::OutlierGt200 => mult_row_display(
                            Some(theme.muted(&fmt_pe_outlier_cap(v.earnings_yield_ttm_pct))),
                            v.pe_ttm_5y_median,
                            v.pe_5y_band,
                            v.pe_ttm_5y_pctl,
                        ),
                        crate::stats::PeSuppressionReason::NonPositiveEarnings => {
                            theme.muted("n/m (negative earnings)")
                        }
                    }
                } else {
                    String::new()
                },
            ),
            (
                "Forward P/E",
                if let Some(fpe) = v.forward_pe {
                    if fpe > 200.0 {
                        theme.muted(&fmt_pe_cli(fpe, v.forward_earnings_yield_pct))
                    } else {
                        fmt_f64(fpe, 1)
                    }
                } else if v.forward_pe_display.as_deref() == Some(">200x") {
                    theme.muted(&fmt_pe_outlier_cap(v.forward_earnings_yield_pct))
                } else if v
                    .suppressed_multiples
                    .iter()
                    .any(|s| s.metric == "forward_pe" && s.is_data_quality_quarantine())
                {
                    theme.warning("quarantined (vendor mismatch)")
                } else {
                    String::new()
                },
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

    render_sec_fundamentals_and_forensics(
        &mut out,
        &d.market_context.sec_fundamentals,
        &d.fundamental_context,
        theme,
    );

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
        if let Some(total) = r
            .total_analysts
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n > 0)
            && !buy_sell.is_empty()
        {
            buy_sell.push_str(&format!(" ({})", plural(total, "analyst", "analysts")));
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
            w.ratio_7d_to_90d_median
                .map(|r| format!("7d avg {}", fmt_opt_ratio(Some(r)))),
            w.percentile_90d.map(|p| {
                style_attention_band(
                    w.percentile_band,
                    &format!("{} (90d of 7d avgs)", fmt_pctl(p)),
                    theme,
                )
            }),
            w.log_z_score.map(|z| format!("log z {z:+.2}")),
            w.log_mad_z.map(|z| format!("robust log-MAD z {z:+.2}")),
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
    append_wrapped_text(
        &mut out,
        "  ",
        "  ",
        "Not short interest; this is off-exchange short volume / total volume.",
        theme,
        Tone::Muted,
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
    render_filing_text_diffs_section(&mut out, &d.fundamental_context.filing_text_diffs, theme);
    render_filings_and_headlines(
        &mut out,
        &d.market_context.recent_filings,
        &d.untrusted_text.headlines,
        show_urls,
        theme,
    );
    if !d.degraded_sources.is_empty() {
        let _ = writeln!(out, "\n{}", theme.warning("DEGRADED SOURCES"));
        for ds in &d.degraded_sources {
            let last_good = ds.last_good_sync_utc.as_deref().unwrap_or("never");
            let line = format!(
                "{} ({}, last clean sync: {})",
                ds.source_name,
                ds.failure_kind.as_str(),
                last_good
            );
            append_wrapped_text(&mut out, "  - ", "    ", &line, theme, Tone::Plain);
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
    // preceding section (avoid duplicating identical quarantine notes from Estimates).
    if earnings.reason.as_deref() != rev.reason.as_deref() {
        append_reason(out, earnings.reason.as_deref(), theme);
    }
}

pub(super) fn render_sec_fundamentals_and_forensics(
    out: &mut String,
    sec: &SecFundamentalsStats,
    fc: &FundamentalContext,
    theme: &Theme,
) {
    let header_meta = match (
        sec.as_of.as_deref(),
        sec.latest_form_type.as_deref(),
        sec.latest_filed_date.as_deref(),
    ) {
        (Some(pe), Some(form), Some(filed)) => Some(format!("{pe} ({form}, filed {filed})")),
        (Some(pe), Some(form), None) => Some(format!("{pe} ({form})")),
        (Some(pe), None, _) => Some(pe.to_string()),
        (None, _, _) => None,
    };
    let header_status =
        (sec.status != MetricStatus::Missing || sec.reason.is_some()).then_some(sec.status);
    append_section_header(
        out,
        "SEC FUNDAMENTALS & FORENSICS",
        header_status,
        header_meta.as_deref(),
        theme,
    );

    let issuer_label = match fc.issuer_class {
        IssuerClass::GeneralCorporate => "General corporate",
        IssuerClass::BankOrInsurer => "Bank / insurer",
        IssuerClass::Reit => "REIT",
    };
    if fc.forensic_summary.forensic_gate_active {
        let gate_text = if fc.forensic_summary.forensic_triggers.is_empty() {
            format!("{issuer_label} · Forensic gate ACTIVE")
        } else {
            let sigs: Vec<&str> = fc
                .forensic_summary
                .forensic_triggers
                .iter()
                .map(|s| s.as_str())
                .collect();
            format!(
                "{issuer_label} · Forensic gate ACTIVE ({})",
                sigs.join(", ")
            )
        };
        kv_tone(out, "  ", "Issuer / gate", &gate_text, Tone::Danger, theme);
    } else if !fc.forensic_summary.archetype_tags.is_empty() {
        kv_tone(
            out,
            "  ",
            "Issuer / gate",
            &format!("{issuer_label} · Forensic gate INACTIVE"),
            Tone::Positive,
            theme,
        );
    } else {
        kv_tone(out, "  ", "Issuer / gate", issuer_label, Tone::Muted, theme);
    }

    if sec.status == MetricStatus::Missing {
        append_reason(out, sec.reason.as_deref(), theme);
    } else {
        let period_label = match sec.latest_fiscal_period.as_deref() {
            Some("FY") => "Annual (FY)".to_string(),
            Some(q) => format!("Quarter ({q})"),
            None => "Latest quarter".to_string(),
        };
        let rev_leg = sec.latest_quarterly_revenue_usd.map(|r| {
            let rev_str = fmt_compact_usd(r);
            match sec.yoy_revenue_growth_pct.filter(|v| v.is_finite()) {
                Some(g) => format!("Revenue {rev_str} ({} YoY)", fmt_opt_signed_pct(Some(g))),
                None => format!("Revenue {rev_str}"),
            }
        });
        let eps_leg = sec
            .latest_quarterly_eps_diluted_usd
            .filter(|v| v.is_finite())
            .map(|e| format!("GAAP EPS {}", fmt_opt_usd(Some(e))));
        let q_val = join_present(&[rev_leg, eps_leg]);
        if !q_val.is_empty() {
            kv(out, "  ", &period_label, &q_val, theme);
        }
        append_reason(out, sec.reason.as_deref(), theme);
    }

    let f = &fc.forensics;
    match &f.sbc_fcf {
        MetricValue::Computed { value: v, .. } => {
            let cf_label = match v.period_basis {
                PeriodBasis::Ttm4Q => "Cash flow (TTM)",
                PeriodBasis::LatestFy => "Cash flow (FY)",
            };
            let sbc_leg = match v.sbc_pct_ocf {
                Some(pct) => format!("SBC {pct:.0}% of OCF"),
                None => "SBC % of OCF: n/a (negative OCF)".to_string(),
            };
            let cf_val = format!(
                "FCF {} → Adj FCF {} · {sbc_leg}",
                fmt_compact_usd(v.fcf_ttm_usd),
                fmt_compact_usd(v.sbc_adjusted_fcf_ttm_usd),
            );
            let tone = if v.fcf_negative {
                Tone::Danger
            } else {
                Tone::Plain
            };
            kv_tone(out, "  ", cf_label, &cf_val, tone, theme);
        }
        MetricValue::Unavailable { .. } => {
            if let Some(reason) = f.sbc_fcf.null_reason(fc.issuer_class) {
                kv_tone(
                    out,
                    "  ",
                    "Cash flow (TTM)",
                    &reason.short_label(),
                    Tone::Muted,
                    theme,
                );
            }
        }
        MetricValue::NotApplicable { .. } => {}
    }

    let dilution_leg = match &f.dilution {
        MetricValue::Computed { value: v, .. } => {
            let h = v.headline_horizon_years.unwrap_or(5);
            match v.headline_cagr_pct {
                Some(c) => Some(format!(
                    "Share CAGR ({h}y) {c:+.1}%{}",
                    if v.split_adjusted { ", split-adj" } else { "" }
                )),
                None => Some(format!("Share CAGR ({h}y) missing XBRL")),
            }
        }
        other => other
            .null_reason(fc.issuer_class)
            .map(|r| format!("Share CAGR {}", r.short_label())),
    };
    let roic_leg = match &f.roic {
        MetricValue::Computed { value: v, .. } => match v.roic_5y_median_pct {
            Some(r) => Some(format!("ROIC median (5y) {r:.1}%")),
            None => Some("ROIC median (5y) missing XBRL".to_string()),
        },
        other => other
            .null_reason(fc.issuer_class)
            .map(|r| format!("ROIC {}", r.short_label())),
    };
    let dil_roic = join_present(&[dilution_leg, roic_leg]);
    if !dil_roic.is_empty() {
        let dil_tone = match (&f.dilution, &f.roic) {
            (MetricValue::Computed { value: d, .. }, _)
                if d.dilution_band == DilutionBand::ChronicDilution =>
            {
                Tone::Danger
            }
            (_, MetricValue::Computed { value: r, .. }) if r.is_compounding_moat => Tone::Positive,
            _ => Tone::Plain,
        };
        kv_tone(out, "  ", "Dilution / returns", &dil_roic, dil_tone, theme);
    }

    let issuer_suppressed_quality = matches!(
        (&f.piotroski, &f.sloan_accruals, &f.beneish),
        (
            MetricValue::NotApplicable { .. },
            MetricValue::NotApplicable { .. },
            MetricValue::NotApplicable { .. }
        )
    );
    if issuer_suppressed_quality {
        let label = crate::stats::MetricNullReason::NotApplicableIssuerClass {
            issuer_class: fc.issuer_class,
        }
        .short_label();
        kv_tone(out, "  ", "Accounting quality", &label, Tone::Muted, theme);
    } else {
        let pio_leg = match &f.piotroski {
            MetricValue::Computed { value: v, .. } => {
                if v.available_components == 9 {
                    Some(format!("Piotroski F {}/9 (FY YoY)", v.score))
                } else {
                    Some(format!(
                        "Piotroski F {}/{} (FY YoY)",
                        v.score, v.available_components
                    ))
                }
            }
            other => other
                .null_reason(fc.issuer_class)
                .map(|r| format!("Piotroski F {}", r.short_label())),
        };
        let sloan_suppressed = fc
            .forensic_summary
            .suppressed_metrics
            .iter()
            .any(|s| s.metric == "forensics.sloan_accruals");
        let sloan_leg = match &f.sloan_accruals {
            MetricValue::Computed { value: v, .. } => {
                let p = v.period_label.as_deref().unwrap_or("FY");
                let note = if sloan_suppressed { "; suppressed" } else { "" };
                Some(format!("Sloan accruals {:.1}% ({p}{note})", v.ratio_pct))
            }
            other => other
                .null_reason(fc.issuer_class)
                .map(|r| format!("Sloan accruals {}", r.short_label())),
        };
        let beneish_sgi_suppressed = fc
            .forensic_summary
            .suppressed_metrics
            .iter()
            .any(|s| s.metric == "forensics.beneish");
        let beneish_manip_downgraded = fc
            .forensic_summary
            .suppressed_metrics
            .iter()
            .any(|s| s.metric == "forensics.beneish_manipulation_window");
        let beneish_leg = match &f.beneish {
            MetricValue::Computed { value: v, .. } => match v.m_score {
                Some(m) => {
                    let amended = if v.restated_inputs { " [amended]" } else { "" };
                    let sgi_note = match (
                        beneish_sgi_suppressed,
                        beneish_manip_downgraded,
                        v.m_score_ex_hypergrowth,
                    ) {
                        (true, _, Some(m_ex)) => format!("; ex-SGI {m_ex:.2}, suppressed"),
                        (true, _, None) => "; SGI-suppressed".to_string(),
                        (false, true, Some(m_ex)) => format!("; ex-SGI {m_ex:.2}, grey zone"),
                        (false, true, None) => "; ex-SGI grey zone".to_string(),
                        (false, false, _) => String::new(),
                    };
                    Some(format!("Beneish M {m:.2} (FY YoY{sgi_note}){amended}"))
                }
                None => {
                    let reason = v
                        .null_reason
                        .as_ref()
                        .map_or_else(|| "missing XBRL".to_string(), |r| r.short_label());
                    Some(format!("Beneish M {reason}"))
                }
            },
            other => other
                .null_reason(fc.issuer_class)
                .map(|r| format!("Beneish M {}", r.short_label())),
        };
        let acct = join_present(&[pio_leg, sloan_leg, beneish_leg]);
        if !acct.is_empty() {
            let acct_tone = if (!sloan_suppressed
                && matches!(
                    &f.sloan_accruals,
                    MetricValue::Computed { value: v, .. } if v.band == AccrualBand::High
                ))
                || (!beneish_sgi_suppressed
                    && !beneish_manip_downgraded
                    && matches!(
                        &f.beneish,
                        MetricValue::Computed { value: v, .. } if v.zone == BeneishZone::ManipulationWindow
                    ))
            {
                Tone::Danger
            } else if matches!(
                &f.piotroski,
                MetricValue::Computed { value: v, .. } if v.is_weak
            ) || (!sloan_suppressed
                && matches!(
                    &f.sloan_accruals,
                    MetricValue::Computed { value: v, .. } if v.band == AccrualBand::Elevated
                ))
                || (!beneish_sgi_suppressed
                    && (beneish_manip_downgraded
                        || matches!(
                            &f.beneish,
                            MetricValue::Computed { value: v, .. } if v.zone == BeneishZone::GreyZone
                        )))
            {
                Tone::Warning
            } else {
                Tone::Plain
            };
            kv_tone(out, "  ", "Accounting quality", &acct, acct_tone, theme);
        }
    }

    let wc_suppressed = matches!(
        (&f.working_capital_divergence, &fc.expectations),
        (
            MetricValue::NotApplicable { .. },
            MetricValue::NotApplicable { .. }
        )
    );
    if !wc_suppressed {
        let ar_suppressed = fc
            .forensic_summary
            .suppressed_metrics
            .iter()
            .any(|s| s.metric == "forensics.working_capital_divergence.ar");
        let inv_suppressed = fc
            .forensic_summary
            .suppressed_metrics
            .iter()
            .any(|s| s.metric == "forensics.working_capital_divergence.inventory");
        let wc_leg = match &f.working_capital_divergence {
            MetricValue::Computed { value: v, .. } => {
                let basis = v.period_basis.as_deref().unwrap_or("FY YoY");
                let ar_note = if ar_suppressed { "; suppressed" } else { "" };
                let ar_str = match v.delta_dso_days.filter(|d| d.is_finite()) {
                    Some(d) => format!("AR {:+.1}% ({d:+.1}d DSO{ar_note})", v.ar_stretch_pct),
                    None => format!("AR {:+.1}% stretch{ar_note}", v.ar_stretch_pct),
                };
                let inv_note = if inv_suppressed { "; suppressed" } else { "" };
                let inv_str = v
                    .inventory_stretch_vs_revenue_pct
                    .filter(|g| g.is_finite())
                    .map(|g| match v.delta_dio_days.filter(|d| d.is_finite()) {
                        Some(d) => format!("Inv {g:+.1}% ({d:+.1}d DIO{inv_note})"),
                        None => format!("Inv {g:+.1}% stretch{inv_note}"),
                    });
                let legs = join_present(&[Some(ar_str), inv_str]);
                Some(format!("{legs} ({basis})"))
            }
            other => other
                .null_reason(fc.issuer_class)
                .map(|r| format!("WC {}", r.short_label())),
        };
        let exp_leg = match &fc.expectations {
            MetricValue::Computed { value: v, .. } => match v.expectations_gap_pp {
                Some(gap_pp) if gap_pp.is_finite() => {
                    Some(format!("Implied-realized {gap_pp:+.1} pp (5y)"))
                }
                _ => Some(format!(
                    "Implied-realized {}",
                    v.gap_null_reason
                        .as_ref()
                        .map_or_else(|| "n/a".to_string(), |r| r.short_label())
                )),
            },
            other => other
                .null_reason(fc.issuer_class)
                .map(|r| format!("Implied-realized {}", r.short_label())),
        };
        let wc_row = join_present(&[wc_leg, exp_leg]);
        if !wc_row.is_empty() {
            let wc_tone = match &f.working_capital_divergence {
                MetricValue::Computed { value: v, .. } if v.is_divergent => {
                    let ar_active = !ar_suppressed
                        && fc
                            .forensic_summary
                            .forensic_triggers
                            .contains(&crate::stats::ForensicTrigger::ArOutpacingRevenue);
                    let inv_active = !inv_suppressed
                        && fc
                            .forensic_summary
                            .forensic_triggers
                            .contains(&crate::stats::ForensicTrigger::InventoryOutpacingRevenue);
                    if (ar_suppressed || inv_suppressed) && !ar_active && !inv_active {
                        Tone::Plain
                    } else {
                        Tone::Warning
                    }
                }
                _ => Tone::Plain,
            };
            kv_tone(out, "  ", "Working capital", &wc_row, wc_tone, theme);
        }
    }

    if let MetricValue::Computed { value: bs, .. } = &f.balance_sheet_delta {
        let debt_leg = fmt_bs_delta_leg(
            "Gross debt",
            bs.gross_debt_prev_usd,
            bs.gross_debt_curr_usd,
            bs.gross_debt_delta_usd,
            bs.gross_debt_delta_pct,
        );
        let lease_leg = fmt_bs_delta_leg(
            "Op. leases",
            bs.operating_lease_prev_usd,
            bs.operating_lease_curr_usd,
            bs.operating_lease_delta_usd,
            bs.operating_lease_delta_pct,
        );
        let joined = join_present(&[debt_leg, lease_leg]);
        if !joined.is_empty() {
            kv(
                out,
                "  ",
                "Balance sheet Δ",
                &format!("{joined} [{}]", bs.comparison_label),
                theme,
            );
        }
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
        let detail = match &shock.cure_annotation {
            Some(note) => format!("{} ({}; {note})", shock.form, shock.filing_date),
            None => format!("{} ({}) · {}", shock.form, shock.filing_date, shock.label),
        };
        kv_tone(out, "  ", "Acute SEC shock", &detail, Tone::Danger, theme);
    }
    if fc
        .forensic_summary
        .forensic_triggers
        .contains(&crate::stats::ForensicTrigger::MaterialDebtShock)
    {
        for ev in fc
            .forensics
            .acute_sec_events_90d
            .iter()
            .filter(|e| !e.is_distress_shock && e.item_code.as_deref() == Some("2.03"))
        {
            let detail = format!("{} ({}) · {}", ev.form, ev.filing_date, ev.label);
            kv_tone(out, "  ", "Acute SEC debt", &detail, Tone::Danger, theme);
        }
    }
    for ev in fc
        .forensics
        .acute_sec_events_90d
        .iter()
        .filter(|e| e.nt_filing_state.is_cured())
    {
        match &ev.nt_filing_state {
            crate::stats::NtFilingState::CuredTimely { filed_date, .. } => {
                kv_tone(
                    out,
                    "  ",
                    "SEC filing status",
                    &format!("{} cured {filed_date}", ev.form),
                    Tone::Muted,
                    theme,
                );
            }
            crate::stats::NtFilingState::CuredLate {
                filed_date,
                grace_days,
                ..
            } => {
                kv_tone(
                    out,
                    "  ",
                    "SEC filing status",
                    &format!(
                        "{} cured late {filed_date} (past {grace_days}d window)",
                        ev.form
                    ),
                    Tone::Warning,
                    theme,
                );
            }
            crate::stats::NtFilingState::None
            | crate::stats::NtFilingState::DelinquentActive { .. } => {}
        }
    }
}

pub(super) fn render_filing_text_diffs_section(
    out: &mut String,
    diffs: &[crate::service::FilingTextDiffSummary],
    theme: &Theme,
) {
    if diffs.is_empty() {
        return;
    }
    let primary = diffs
        .iter()
        .filter(|d| matches!(d.form.as_str(), "10-Q" | "10-K"))
        .max_by(|a, b| a.filing_date.cmp(&b.filing_date))
        .unwrap_or(&diffs[0]);

    let group: Vec<&crate::service::FilingTextDiffSummary> = diffs
        .iter()
        .filter(|d| d.form == primary.form && d.accession_no == primary.accession_no)
        .collect();
    let is_substantive_material = |d: &&crate::service::FilingTextDiffSummary| {
        d.is_material
            && (d.added_paragraphs > 0
                || d.removed_paragraphs > 0
                || d.has_risk_keywords
                || d.modal_hardening_count > 0
                || d.extraction_confidence == "truncated_head")
    };
    let mut material: Vec<&crate::service::FilingTextDiffSummary> =
        group.iter().copied().filter(is_substantive_material).collect();
    let suppressed_count = group.len().saturating_sub(material.len());
    // Surface material cross-form distress warnings (e.g. 8-K, DEF 14A, or prior 10-K)
    // so a clean newer 10-Q never hides active forensic-gate disclosures.
    let cross_form_warnings: Vec<&crate::service::FilingTextDiffSummary> = diffs
        .iter()
        .filter(|d| {
            !(d.form == primary.form && d.accession_no == primary.accession_no)
                && d.is_material
                && (d.has_risk_keywords || d.form == "8-K")
        })
        .collect();
    material.extend(cross_form_warnings);
    material.sort_by(|a, b| {
        b.has_risk_keywords
            .cmp(&a.has_risk_keywords)
            .then_with(|| b.filing_date.cmp(&a.filing_date))
    });

    let title = match primary.form.as_str() {
        "10-Q" => "10-Q TEXT DIFFS",
        "10-K" => "10-K TEXT DIFFS",
        _ => "FILING TEXT DIFFS",
    };
    let baseline = primary
        .diff_baseline
        .clone()
        .unwrap_or_else(|| fmt_timestamp(&primary.filing_date));
    let counts = if suppressed_count > 0 {
        format!(
            "{} · {} material · {} boilerplate/table suppressed",
            baseline,
            material.len(),
            suppressed_count
        )
    } else {
        format!("{} · {} material", baseline, material.len())
    };
    append_section_header(out, title, Some(MetricStatus::Ok), Some(&counts), theme);

    if material.is_empty() {
        append_wrapped_text(
            out,
            "  ",
            "  ",
            &format!(
                "No material prose changes detected ({} boilerplate/table/unchanged).",
                suppressed_count
            ),
            theme,
            Tone::Muted,
        );
        return;
    }

    for diff in material.into_iter().take(3) {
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
        let mut has_severe_kw = false;
        if let Some(kw) = diff.risk_keywords.as_deref() {
            let mut distress_kws = Vec::new();
            let mut risk_kws = Vec::new();
            for term in kw
                .split([',', ';'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let proxy_clawback = diff.form == "DEF 14A"
                    && diff.item_code == "clawback"
                    && term.eq_ignore_ascii_case("restatement");
                if !proxy_clawback && crate::stats::is_severe_filing_distress_keyword(term) {
                    distress_kws.push(term);
                } else {
                    risk_kws.push(term);
                }
            }
            has_severe_kw = !distress_kws.is_empty();
            if !distress_kws.is_empty() && !risk_kws.is_empty() {
                summary.push_str(&format!(
                    " [Distress: {} · Risk terms: {}]",
                    capitalize_first(&distress_kws.join(", ")),
                    risk_kws.join(", ")
                ));
            } else if !distress_kws.is_empty() {
                summary.push_str(&format!(
                    " [Distress: {}]",
                    capitalize_first(&distress_kws.join(", "))
                ));
            } else if !risk_kws.is_empty() {
                summary.push_str(&format!(" [Risk terms: {}]", risk_kws.join(", ")));
            }
        }
        let is_truncated_head = diff.extraction_confidence == "truncated_head";
        if is_truncated_head {
            summary.push_str(" · truncated head (tail unexamined)");
        }
        let tone = if has_severe_kw {
            Tone::Danger
        } else if diff.modal_hardening_count > 0
            || diff.has_risk_keywords
            || diff.is_high_churn
            || is_truncated_head
        {
            Tone::Warning
        } else {
            Tone::Plain
        };
        kv_tone(out, "  ", &label, &summary, tone, theme);
        if let Some(drift) = diff
            .thesis_drift_excerpt
            .as_deref()
            .or(diff.excerpt.as_deref())
        {
            append_wrapped_text(out, "    ", "    ", drift, theme, Tone::Muted);
        }
    }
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
                "Wikipedia 7d avg {}",
                join_present(&[
                    ratio.map(fmt_ratio),
                    pctl.map(|p| format!("{} (90d of 7d avgs)", fmt_pctl(p))),
                    w.log_z_score.map(|z| format!("log z {z:+.2}")),
                    w.log_mad_z.map(|z| format!("robust log-MAD z {z:+.2}")),
                ])
            );
            if crate::stats::is_wiki_spiking(w) {
                theme.warning(&text)
            } else {
                style_attention_band(w.percentile_band, &text, theme)
            }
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

fn fmt_bs_delta_leg(
    label: &str,
    prev: Option<f64>,
    curr: Option<f64>,
    delta: Option<f64>,
    pct: Option<f64>,
) -> Option<String> {
    let (Some(p), Some(c), Some(d)) = (prev, curr, delta) else {
        return None;
    };
    let pct_str = pct.map_or_else(String::new, |x| format!(", {x:+.1}%"));
    Some(format!(
        "{label} {} → {} ({}{pct_str})",
        fmt_compact_usd(p),
        fmt_compact_usd(c),
        fmt_signed_compact_usd(d)
    ))
}

fn fmt_pe_outlier_cap(ep_yield_pct: Option<f64>) -> String {
    match ep_yield_pct {
        Some(ep) => format!(">200x ({ep:.2}% E/P)"),
        None => ">200x (outlier cap)".to_string(),
    }
}

pub(crate) fn fmt_pe_cli(pe: f64, ep_yield_pct: Option<f64>) -> String {
    if !pe.is_finite() {
        return MISSING.to_string();
    }
    if pe > 200.0 {
        let ep = ep_yield_pct
            .filter(|v| v.is_finite())
            .unwrap_or_else(|| 100.0 / pe);
        format!(">200x ({ep:.2}% E/P)")
    } else {
        fmt_f64(pe, 1)
    }
}

pub(super) fn valuation_signal(v: &ValuationStats, theme: &Theme) -> String {
    if v.status == MetricStatus::Suspect {
        return theme.warning(&format!("Suspect — {}", unavailable(v.reason.as_deref())));
    }
    if v.pe_ttm.is_some() || v.pe_ttm_5y_pctl.is_some() {
        let pe_label = if let Some(x) = v.pe_ttm {
            Some(format!("P/E {}", fmt_pe_cli(x, v.earnings_yield_ttm_pct)))
        } else if v.pe_suppression_reason == Some(crate::stats::PeSuppressionReason::OutlierGt200)
            && let Some(ep) = v.earnings_yield_ttm_pct
        {
            Some(format!("P/E >200x ({ep:.2}% E/P)"))
        } else {
            None
        };
        let text = join_present(&[
            pe_label,
            v.pe_ttm_5y_pctl.map(|p| format!("{} (5y)", fmt_pctl(p))),
        ]);
        return style_valuation_band(v.pe_5y_band, &text, theme);
    }
    if v.ev_ebitda.is_some() || v.ev_ebitda_5y_pctl.is_some() {
        let text = join_present(&[
            v.ev_ebitda.map(|x| format!("EV/EBITDA {}", fmt_f64(x, 1))),
            v.ev_ebitda_5y_pctl.map(|p| format!("{} (5y)", fmt_pctl(p))),
            v.forward_pe
                .map(|x| format!("Fwd P/E {}", fmt_pe_cli(x, v.forward_earnings_yield_pct))),
        ]);
        return style_valuation_band(v.ev_ebitda_5y_band, &text, theme);
    }
    if v.pe_suppression_reason == Some(crate::stats::PeSuppressionReason::OutlierGt200)
        && let Some(ep) = v.earnings_yield_ttm_pct
    {
        return theme.muted(&format!("P/E >200x ({ep:.2}% E/P)"));
    }
    if let Some(fpe) = v.forward_pe {
        return format!(
            "Forward P/E {}",
            fmt_pe_cli(fpe, v.forward_earnings_yield_pct)
        );
    }
    if v.forward_pe.is_none() && v.forward_pe_display.as_deref() == Some(">200x") {
        return theme.muted(&format!(
            "Forward P/E {}",
            fmt_pe_outlier_cap(v.forward_earnings_yield_pct)
        ));
    }
    if v.pb.is_some() || v.pb_5y_pctl.is_some() {
        let text = join_present(&[
            v.pb.map(|x| format!("P/B {}", fmt_f64(x, 1))),
            v.pb_5y_pctl.map(|p| format!("{} (5y)", fmt_pctl(p))),
        ]);
        return style_valuation_band(v.pb_5y_band, &text, theme);
    }
    if let Some(fcf) = v.fcf_yield_pct {
        return style_signal(
            v.fcf_yield_tone,
            &format!("FCF yield {}", fmt_pct(fcf)),
            theme,
        );
    }
    match v.status {
        MetricStatus::Thin => theme.warning("Limited — P/E missing"),
        _ => theme.muted(&unavailable(v.reason.as_deref())),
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
            log_z_score: None,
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
            attention.contains("Wikipedia 7d avg 3.94x · 74th percentile (90d of 7d avgs)"),
            "self-contained signal: {attention}"
        );
        // Ratio-only and pctl-only still read as one line.
        assert!(
            attention_signal(&wiki_fixture(Some(3.94), None), &Theme::plain())
                .contains("Wikipedia 7d avg 3.94x")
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
            pe_suppression_reason: None,
            earnings_yield_ttm_pct: None,
            pe_ttm_display: None,
            forward_earnings_yield_pct: None,
            forward_pe_display: None,
            valuation_history_basis: None,
            pit_history_null_reason: None,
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
        use crate::stats::{CapitalStats, ForensicsStats};
        let sec = SecFundamentalsStats {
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
            latest_fiscal_period: Some("Q3".to_string()),
            latest_form_type: Some("10-Q".to_string()),
            latest_filed_date: Some("2026-11-04".to_string()),
            eps_diluted_null_reason: None,
        };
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
                balance_sheet_delta: MetricValue::unavailable(&["total_debt"]),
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
            forensic_summary: Default::default(),
        };
        let mut out = String::new();
        render_sec_fundamentals_and_forensics(&mut out, &sec, &fc, &Theme::plain());
        assert!(
            out.contains("SEC FUNDAMENTALS & FORENSICS [OK] · 2026-10-25 (10-Q, filed 2026-11-04)")
        );
        assert!(out.contains("Quarter (Q3)        Revenue $1.00B (+8.0% YoY) · GAAP EPS $0.45"));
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
        let sec = SecFundamentalsStats {
            status: MetricStatus::Missing,
            reason: None,
            as_of: None,
            latest_quarterly_revenue_usd: None,
            latest_quarterly_eps_diluted_usd: None,
            yoy_revenue_growth_pct: None,
            recent_periods: None,
            latest_period_basis_label: None,
            latest_fiscal_period: None,
            latest_form_type: None,
            latest_filed_date: None,
            eps_diluted_null_reason: None,
        };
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
                        ar_stretch_pct: 12.4,
                        inventory_stretch_vs_revenue_pct: Some(15.2),
                        inventory_stretch_vs_cogs_pct: None,
                        delta_dso_days: None,
                        delta_dio_days: None,
                        is_divergent: true,
                        period_basis: Some("FY25 YoY".into()),
                    },
                    None,
                ),
                roic: MetricValue::unavailable(&["operating_income"]),
                refinancing_cliff: MetricValue::unavailable(&["short_term_debt"]),
                balance_sheet_delta: MetricValue::unavailable(&["total_debt"]),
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
        render_sec_fundamentals_and_forensics(&mut out, &sec, &fc, &Theme::plain());
        assert!(
            out.contains("Working capital     AR +12.4% stretch · Inv +15.2% stretch (FY25 YoY)"),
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

        use crate::stats::{CapitalStats, ForensicTrigger, ForensicsStats};
        let sec = SecFundamentalsStats {
            status: MetricStatus::Missing,
            reason: None,
            as_of: None,
            latest_quarterly_revenue_usd: None,
            latest_quarterly_eps_diluted_usd: None,
            yoy_revenue_growth_pct: None,
            recent_periods: None,
            latest_period_basis_label: None,
            latest_fiscal_period: None,
            latest_form_type: None,
            latest_filed_date: None,
            eps_diluted_null_reason: None,
        };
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
                balance_sheet_delta: MetricValue::unavailable(&["total_debt"]),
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
                forensic_gate_active: true,
                forensic_triggers: vec![
                    ForensicTrigger::SloanAccrualsHigh,
                    ForensicTrigger::HighSbcBurn,
                ],
                ..Default::default()
            },
        };
        let mut f_out = String::new();
        render_sec_fundamentals_and_forensics(&mut f_out, &sec, &fc, &theme);
        assert!(f_out.contains("Forensic gate"));
        assert!(f_out.contains("ACTIVE (sloan_accruals_high, high_sbc_burn)"));
        assert!(!f_out.contains("Beneish M —"));
        for line in f_out.lines() {
            assert!(visible_width(line) <= theme.max_width(), "overflow: {line}");
        }
    }

    #[test]
    fn filing_text_diffs_section_renders_baseline_and_suppresses_noise() {
        use crate::service::FilingTextDiffSummary;
        let theme = Theme::plain();
        let diffs = vec![
            FilingTextDiffSummary {
                form: "10-Q".into(),
                period_key: "2026-11-04".into(),
                item_code: "liquidity".into(),
                filing_date: "2026-11-04".into(),
                accession_no: "0001".into(),
                prev_accession: Some("0000".into()),
                added_paragraphs: 2,
                removed_paragraphs: 1,
                jaccard_churn: Some(0.5),
                risk_keywords: None,
                excerpt: Some(
                    "As of September 26, 2026, senior notes totaled $4.75 billion.".into(),
                ),
                extraction_confidence: "full".into(),
                has_risk_keywords: false,
                is_high_churn: false,
                edgar_url: None,
                modal_hardening_count: 0,
                priority_score: 50.0,
                thesis_drift_excerpt: Some(
                    "As of September 26, 2026, senior notes totaled $4.75 billion.".into(),
                ),
                redline_tokens: vec![],
                redline_truncated: false,
                period_end: Some("2026-09-26".into()),
                prev_filing_date: Some("2026-08-05".into()),
                diff_baseline: Some("Q3'26 vs Q2'26".into()),
                is_material: true,
                suppressed_reason: None,
                raw_added_paragraphs: Some(2),
                raw_removed_paragraphs: Some(1),
            },
            FilingTextDiffSummary {
                form: "10-Q".into(),
                period_key: "2026-11-04".into(),
                item_code: "legal_proceedings".into(),
                filing_date: "2026-11-04".into(),
                accession_no: "0001".into(),
                prev_accession: Some("0000".into()),
                added_paragraphs: 0,
                removed_paragraphs: 0,
                jaccard_churn: Some(0.0),
                risk_keywords: None,
                excerpt: None,
                extraction_confidence: "full".into(),
                has_risk_keywords: false,
                is_high_churn: false,
                edgar_url: None,
                modal_hardening_count: 0,
                priority_score: 0.0,
                thesis_drift_excerpt: None,
                redline_tokens: vec![],
                redline_truncated: false,
                period_end: Some("2026-09-26".into()),
                prev_filing_date: Some("2026-08-05".into()),
                diff_baseline: Some("Q3'26 vs Q2'26".into()),
                is_material: false,
                suppressed_reason: Some("cross_reference_boilerplate".into()),
                raw_added_paragraphs: Some(1),
                raw_removed_paragraphs: Some(1),
            },
        ];
        let mut out = String::new();
        render_filing_text_diffs_section(&mut out, &diffs, &theme);
        assert!(
            out.contains("10-Q TEXT DIFFS [OK] · Q3'26 vs Q2'26 · 1 material · 1 boilerplate/table suppressed"),
            "{out}"
        );
        assert!(out.contains("As of September 26, 2026, senior notes totaled $4.75 billion."));
        assert!(!out.contains("Legal"));
        for line in out.lines() {
            assert!(visible_width(line) <= theme.max_width(), "overflow: {line}");
        }

        // Quiet truncated_head diff must surface as material with an explicit warning, never suppressed.
        let mut quiet_truncated = diffs[1].clone();
        quiet_truncated.item_code = "risk_factors".into();
        quiet_truncated.extraction_confidence = "truncated_head".into();
        quiet_truncated.is_material = true;
        quiet_truncated.suppressed_reason = None;
        let mut out_trunc = String::new();
        render_filing_text_diffs_section(&mut out_trunc, &[quiet_truncated], &theme);
        assert!(
            out_trunc.contains("10-Q TEXT DIFFS [OK] · Q3'26 vs Q2'26 · 1 material"),
            "{out_trunc}"
        );
        assert!(!out_trunc.contains("suppressed"), "{out_trunc}");
        assert!(out_trunc.contains("truncated head"), "{out_trunc}");
        for line in out_trunc.lines() {
            assert!(visible_width(line) <= theme.max_width(), "overflow: {line}");
        }
    }

    #[test]
    fn dossier_narrow_viewports_40_and_60_never_overflow_with_unicode_and_xbrl_tags() {
        use crate::stats::{CapitalStats, ForensicsStats};
        let sec = SecFundamentalsStats {
            status: MetricStatus::Missing,
            reason: Some(
                "Missing required XBRL tags (us-gaap:NetCashProvidedByUsedInOperatingActivities, us-gaap:PaymentsToAcquirePropertyPlantAndEquipment)"
                    .into(),
            ),
            as_of: Some("2026-09-26".into()),
            latest_form_type: Some("10-Q".into()),
            latest_filed_date: Some("2026-11-04".into()),
            latest_fiscal_period: Some("Q3".into()),
            latest_quarterly_revenue_usd: None,
            yoy_revenue_growth_pct: None,
            latest_quarterly_eps_diluted_usd: None,
            recent_periods: None,
            latest_period_basis_label: None,
            eps_diluted_null_reason: None,
        };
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
                balance_sheet_delta: MetricValue::unavailable(&["total_debt"]),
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
            forensic_summary: crate::service::ForensicSummary::default(),
        };
        let headlines = [HeadlineInput {
            date: Some("2026-12-10"),
            source: Some("日本経済新聞社"),
            title: "日本電信電話株式会社 reports quarterly revenue and capital allocation update",
            url: None,
        }];

        for width in [40usize, 60, 116] {
            let theme = Theme::plain().with_max_width(width);
            let mut out = String::new();
            append_data_status(
                &mut out,
                DataReadiness::Partial,
                (14, 1, 1),
                &[SourceErrorRecord::new("edgar", "request failed")],
                true,
                &theme,
            );
            append_confidence_cap(
                &mut out,
                "low",
                &[
                    "valuation is missing; sec_fundamentals is missing; both insiders and short_volume positioning missing".into(),
                ],
                &theme,
            );
            render_sec_fundamentals_and_forensics(&mut out, &sec, &fc, &theme);
            append_formatted_headlines(&mut out, &headlines, None, false, &theme);
            for line in out.lines() {
                assert!(
                    visible_width(line) <= width,
                    "dossier overflow at width {width} (line width {}): {line}",
                    visible_width(line)
                );
            }
        }
    }

    #[test]
    fn pe_gt_200_renders_cap_with_ep_and_cured_nt_moves_to_status_line() {
        assert_eq!(
            fmt_pe_cli(250.0, Some(0.4)),
            ">200x (0.40% E/P)",
            "P/E > 200 must display >200x with E/P yield"
        );
        assert_eq!(
            fmt_pe_cli(250.0, None),
            ">200x (0.40% E/P)",
            "fmt_pe_cli must compute implied E/P when omitted"
        );
        assert_eq!(
            fmt_pe_cli(200.0, Some(0.5)),
            "200.0",
            "P/E at exact 200.0 boundary must render exact multiple"
        );

        let val = ValuationStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: None,
            sources: vec![],
            confidence_flag: None,
            market_cap_usd: None,
            enterprise_value_usd: None,
            pe_ttm: Some(250.0),
            pe_ttm_5y_median: None,
            pe_ttm_5y_pctl: Some(95.0),
            forward_pe: Some(250.0),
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
            pe_5y_band: Some(PercentileBand::TopDecile),
            pb_5y_band: None,
            ev_ebitda_5y_band: None,
            fcf_yield_tone: None,
            buyback_yield_tone: None,
            pe_suppression_reason: None,
            earnings_yield_ttm_pct: Some(0.4),
            pe_ttm_display: Some(">200x".to_string()),
            forward_earnings_yield_pct: Some(0.4),
            forward_pe_display: Some(">200x".to_string()),
            valuation_history_basis: None,
            pit_history_null_reason: None,
        };
        let sig = valuation_signal(&val, &Theme::plain());
        assert!(
            sig.contains("P/E >200x (0.40% E/P)"),
            "KEY SIGNALS Valuation must display >200x (0.40% E/P), got: {sig}"
        );
        assert!(
            !sig.contains("n/a") && !sig.contains("Missing"),
            "High positive P/E must never render as n/a or Missing: {sig}"
        );

        use crate::stats::{AcuteSecEventSummary, CapitalStats, ForensicsStats, NtFilingState};
        let sec = SecFundamentalsStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-10-25".to_string()),
            latest_quarterly_revenue_usd: Some(1.0e9),
            latest_quarterly_eps_diluted_usd: Some(0.45),
            yoy_revenue_growth_pct: Some(8.0),
            recent_periods: None,
            latest_period_basis_label: Some("Q3".to_string()),
            latest_fiscal_period: Some("Q3".to_string()),
            latest_form_type: Some("10-Q".to_string()),
            latest_filed_date: Some("2026-12-09".to_string()),
            eps_diluted_null_reason: None,
        };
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
                balance_sheet_delta: MetricValue::unavailable(&["total_debt"]),
                acute_sec_shocks_90d: Vec::new(),
                acute_sec_events_90d: vec![AcuteSecEventSummary {
                    event_kind: crate::db::repo::SecAcuteEventKind::LateFilingNt10q,
                    form: "NT 10-Q".to_string(),
                    item_code: None,
                    filing_date: "2026-12-04".to_string(),
                    accession_no: "0001-26-000010".to_string(),
                    edgar_url: None,
                    is_distress_shock: false,
                    label: "Notification of late quarterly filing".to_string(),
                    nt_filing_state: NtFilingState::CuredTimely {
                        filed_form: "10-Q".to_string(),
                        filed_date: "2026-12-09".to_string(),
                        grace_days: 5,
                    },
                    cure_annotation: Some("NT 10-Q cured 2026-12-09".to_string()),
                    obligation_principal_usd: None,
                    obligation_distress_indicator: None,
                    seller_name: None,
                    seller_relationship: None,
                    planned_shares: None,
                    planned_value_usd: None,
                    is_10b5_1: None,
                    approx_sale_date: None,
                }],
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
            forensic_summary: Default::default(),
        };
        let mut out = String::new();
        render_sec_fundamentals_and_forensics(&mut out, &sec, &fc, &Theme::plain());
        assert!(
            out.contains("SEC filing status   NT 10-Q cured 2026-12-09"),
            "Cured NT 10-Q must appear under SEC filing status: {out}"
        );
        assert!(
            !out.contains("Acute SEC shock"),
            "Cured NT 10-Q without restatement must NOT emit Acute SEC shock line: {out}"
        );
    }

    #[test]
    fn cli_dossier_parity_suppressed_wc_and_cross_form_filing_diffs() {
        use crate::service::{FilingTextDiffSummary, ForensicSummary};
        use crate::stats::{
            CapitalStats, ForensicsStats, MetricValue, Provenance, SuppressedMetric,
            WorkingCapitalDivergenceProfile,
        };

        let sec = SecFundamentalsStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-09-30".into()),
            latest_quarterly_revenue_usd: Some(40_000_000_000.0),
            latest_quarterly_eps_diluted_usd: Some(1.5),
            yoy_revenue_growth_pct: Some(120.0),
            recent_periods: None,
            latest_period_basis_label: Some("Q3".into()),
            latest_fiscal_period: Some("Q3".into()),
            latest_form_type: Some("10-Q".into()),
            latest_filed_date: Some("2026-11-20".into()),
            eps_diluted_null_reason: None,
        };
        let fc = FundamentalContext {
            issuer_class: IssuerClass::GeneralCorporate,
            forensics: ForensicsStats {
                issuer_class: IssuerClass::GeneralCorporate,
                sbc_fcf: MetricValue::unavailable(&["ocf"]),
                dilution: MetricValue::unavailable(&["diluted_shares"]),
                sloan_accruals: MetricValue::unavailable(&["current_assets"]),
                piotroski: MetricValue::unavailable(&["net_income"]),
                beneish: MetricValue::unavailable(&["revenue"]),
                working_capital_divergence: MetricValue::Computed {
                    value: WorkingCapitalDivergenceProfile {
                        ar_stretch_pct: 30.0,
                        inventory_stretch_vs_revenue_pct: None,
                        inventory_stretch_vs_cogs_pct: None,
                        delta_dso_days: Some(6.5),
                        delta_dio_days: None,
                        period_basis: Some("FY YoY".into()),
                        is_divergent: true,
                    },
                    provenance: Some(Provenance {
                        accession_no: "0001-26-000001".into(),
                        form: "10-K".into(),
                        filed_date: "2026-02-20".into(),
                        period_end: "2025-12-31".into(),
                        xbrl_tags: vec![],
                        edgar_url: String::new(),
                    }),
                },
                roic: MetricValue::unavailable(&["operating_income"]),
                refinancing_cliff: MetricValue::unavailable(&["short_term_debt"]),
                balance_sheet_delta: MetricValue::unavailable(&["total_debt"]),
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
            forensic_summary: ForensicSummary {
                suppressed_metrics: vec![SuppressedMetric {
                    metric: "forensics.working_capital_divergence.ar".into(),
                    reason: "hypergrowth AR scaling".into(),
                }],
                ..Default::default()
            },
        };
        let mut wc_out = String::new();
        render_sec_fundamentals_and_forensics(&mut wc_out, &sec, &fc, &Theme::plain());
        assert!(
            wc_out.contains("; suppressed"),
            "CLI must annotate hypergrowth-suppressed WC leg: {wc_out}"
        );

        // Cross-form distress warning on 10-K must surface even when a newer 10-Q has 0 material diffs.
        let diffs = vec![
            FilingTextDiffSummary {
                form: "10-Q".into(),
                period_key: "2026-11-10".into(),
                item_code: "risk_factors".into(),
                filing_date: "2026-11-10".into(),
                accession_no: "0001-26-000004".into(),
                prev_accession: Some("0001-26-000003".into()),
                added_paragraphs: 0,
                removed_paragraphs: 0,
                jaccard_churn: Some(0.01),
                risk_keywords: None,
                excerpt: None,
                extraction_confidence: "full".into(),
                has_risk_keywords: false,
                is_high_churn: false,
                edgar_url: None,
                modal_hardening_count: 0,
                priority_score: 0.0,
                thesis_drift_excerpt: None,
                redline_tokens: vec![],
                redline_truncated: false,
                period_end: Some("2026-09-30".into()),
                prev_filing_date: Some("2026-08-10".into()),
                diff_baseline: Some("10-Q vs prior".into()),
                is_material: false,
                suppressed_reason: None,
                raw_added_paragraphs: Some(0),
                raw_removed_paragraphs: Some(0),
            },
            FilingTextDiffSummary {
                form: "10-K".into(),
                period_key: "FY2025".into(),
                item_code: "risk_factors".into(),
                filing_date: "2026-02-20".into(),
                accession_no: "0001-26-000001".into(),
                prev_accession: Some("0001-25-000001".into()),
                added_paragraphs: 2,
                removed_paragraphs: 0,
                jaccard_churn: Some(0.18),
                risk_keywords: Some("material weakness".into()),
                excerpt: Some("Material weakness identified.".into()),
                extraction_confidence: "full".into(),
                has_risk_keywords: true,
                is_high_churn: false,
                edgar_url: None,
                modal_hardening_count: 1,
                priority_score: 10.0,
                thesis_drift_excerpt: Some("Material weakness identified.".into()),
                redline_tokens: vec![],
                redline_truncated: false,
                period_end: Some("2025-12-31".into()),
                prev_filing_date: Some("2025-02-20".into()),
                diff_baseline: Some("10-K vs prior".into()),
                is_material: true,
                suppressed_reason: None,
                raw_added_paragraphs: Some(2),
                raw_removed_paragraphs: Some(0),
            },
        ];
        let mut diff_out = String::new();
        render_filing_text_diffs_section(&mut diff_out, &diffs, &Theme::plain());
        assert!(
            diff_out.contains("10-K Risk factors") && diff_out.contains("Material weakness"),
            "CLI must surface cross-form 10-K distress warning alongside clean newer 10-Q: {diff_out}"
        );
    }
}
