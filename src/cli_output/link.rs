use super::*;

pub(crate) fn render_link(
    link: &EventLinkRecord,
    snapshot: Option<&LinkedMarketStats>,
    errors: &[SourceErrorRecord],
    theme: &Theme,
) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{}",
        theme.positive(&format!("Linked prediction market to {}", link.symbol))
    );
    let _ = writeln!(out);
    kv_tone(&mut out, "  ", "Market", &link.title, Tone::Symbol, theme);
    kv(&mut out, "  ", "Venue", human_venue(&link.venue), theme);
    kv(
        &mut out,
        "  ",
        "Relationship",
        &human_flag(&link.relation),
        theme,
    );
    kv(
        &mut out,
        "  ",
        "Basis",
        &human_flag(link.link_basis.as_str()),
        theme,
    );
    if let Some(snapshot) = snapshot {
        kv_tone(
            &mut out,
            "  ",
            "YES",
            &fmt_opt_pct(snapshot.yes_prob_pct),
            if snapshot.yes_prob_pct.is_none() {
                Tone::Muted
            } else {
                Tone::Plain
            },
            theme,
        );
        kv_tone(
            &mut out,
            "  ",
            "Volume",
            &fmt_opt_compact_usd(snapshot.volume_usd),
            if snapshot.volume_usd.is_none() {
                Tone::Muted
            } else {
                Tone::Plain
            },
            theme,
        );
        if snapshot.thin_or_context_only {
            kv_tone(
                &mut out,
                "  ",
                "Signal gate",
                "[THIN / CONTEXT ONLY] — excluded from primary scan flags",
                Tone::Warning,
                theme,
            );
        }
        let updated = snapshot
            .as_of_utc
            .as_deref()
            .map_or_else(|| MISSING.to_string(), fmt_timestamp);
        kv_tone(&mut out, "  ", "Updated", &updated, Tone::Muted, theme);
    } else {
        kv_tone(
            &mut out,
            "  ",
            "Initial quote",
            &format!(
                "Not available — retry with cvc analyze {} --refresh",
                link.symbol
            ),
            Tone::Warning,
            theme,
        );
    }
    append_source_errors(&mut out, errors, theme);
    out
}

pub(crate) fn render_watch_added(record: &TickerRecord, theme: &Theme) -> String {
    let mut out = String::new();
    let incomplete = record.is_incomplete();
    if incomplete {
        append_wrapped_text(
            &mut out,
            "",
            "",
            &format!(
                "{} is on your watchlist, but some company details are incomplete.",
                record.symbol
            ),
            theme,
            Tone::Warning,
        );
    } else {
        append_wrapped_text(
            &mut out,
            "",
            "",
            &format!("{} is on your watchlist", record.symbol),
            theme,
            Tone::Positive,
        );
    }
    let _ = writeln!(out);
    kv_tone(&mut out, "  ", "Company", &record.name, Tone::Symbol, theme);
    kv_tone(
        &mut out,
        "  ",
        "SEC company",
        record.cik.as_deref().unwrap_or("Not found yet"),
        if record.cik.is_some() {
            Tone::Plain
        } else {
            Tone::Warning
        },
        theme,
    );
    kv_tone(
        &mut out,
        "  ",
        "Wikipedia",
        record.wiki_slug.as_deref().unwrap_or("Not found yet"),
        if record.wiki_slug.is_some() {
            Tone::Plain
        } else {
            Tone::Warning
        },
        theme,
    );
    kv_tone(
        &mut out,
        "  ",
        "Added",
        &fmt_watched_timestamp(record),
        Tone::Muted,
        theme,
    );
    if incomplete {
        let _ = writeln!(out, "\n{}", theme.header("How to fix:"));
        let _ = writeln!(out, "  Retry with: cvc sync {}", record.symbol);
        let _ = writeln!(
            out,
            "  Or specify a page: cvc watch add {} --wiki-slug <SLUG>",
            record.symbol
        );
    }
    out
}

pub(crate) fn render_watch_removed(symbol: &str, removed: bool, theme: &Theme) -> String {
    if removed {
        format!(
            "{}\n",
            theme.positive(&format!(
                "Removed {symbol} from your watchlist (cached data preserved)."
            ))
        )
    } else {
        format!(
            "{}\n",
            theme.warning(&format!(
                "{symbol} is not on your watchlist; nothing was removed."
            ))
        )
    }
}

fn fmt_watched_timestamp(record: &TickerRecord) -> String {
    record
        .watched_at
        .as_deref()
        .map_or_else(|| fmt_unix_timestamp(record.added_at), fmt_timestamp)
}

pub(crate) fn render_unlink(link: Option<&EventLinkRecord>, theme: &Theme) -> String {
    match link {
        Some(link) => format!(
            "{}\n",
            theme.positive(&format!(
                "Unlinked {} contract {} from {}.",
                link.venue, link.external_id, link.symbol
            ))
        ),
        None => format!(
            "{}\n",
            theme.warning(
                "No active link matches that symbol and contract ID; nothing was changed."
            )
        ),
    }
}

pub(crate) fn render_watchlist(list: &[TickerRecord], theme: &Theme) -> String {
    let mut out = String::new();
    if list.is_empty() {
        let _ = writeln!(out, "{}", theme.muted("Your watchlist is empty."));
        append_get_started(&mut out, "cvc analyze <SYMBOL>", theme);
        return out;
    }
    let _ = writeln!(
        out,
        "{} {}",
        theme.header("WATCHLIST"),
        theme.muted(&plural(list.len(), "company", "companies"))
    );
    out.push('\n');

    let max_company = list
        .iter()
        .map(|t| visible_width(&t.name))
        .max()
        .unwrap_or(7)
        .max(7);
    if theme.max_width() < 48 {
        let _ = writeln!(out, "{}", theme.divider(theme.max_width()));
        for (idx, t) in list.iter().enumerate() {
            if idx > 0 {
                out.push('\n');
            }
            let cik_text = t.cik.as_deref().unwrap_or("Not found");
            let cik_tone = if t.cik.is_some() {
                Tone::Plain
            } else {
                Tone::Warning
            };
            let added_text = fmt_watched_timestamp(t);
            let card_items = vec![
                theme.symbol(&t.symbol),
                format!("{} {}", theme.muted("SEC"), theme.paint(cik_tone, cik_text)),
            ];
            for line in wrap_styled_items(&card_items, " · ", "  ", "  ", theme.max_width()) {
                let _ = writeln!(out, "{line}");
            }
            append_wrapped_text(
                &mut out,
                "  ",
                "  ",
                &format!("Added: {added_text}"),
                theme,
                Tone::Muted,
            );
            append_detail_wrapped(&mut out, &t.name, Tone::Plain, theme);
            append_wiki_detail(&mut out, false, t.wiki_slug.as_deref(), theme);
        }
        return out;
    }

    let company_on_line1 = 8 + 2 + max_company + 2 + 12 + 2 + 22 <= theme.max_width();
    let cols_wide = [
        Col::left("Symbol", 8),
        Col::left("Company", max_company),
        Col::left("SEC company", 12),
        Col::left("Added", 0),
    ];
    let cols_narrow = [
        Col::left("Symbol", 8),
        Col::left("SEC company", 12),
        Col::left("Added", 0),
    ];
    let cols: &[Col] = if company_on_line1 {
        &cols_wide
    } else {
        &cols_narrow
    };
    let divider_w = if company_on_line1 {
        (8 + 2 + max_company + 2 + 12 + 2 + 22).min(theme.max_width())
    } else {
        48
    };
    append_table_header(&mut out, "", cols, 2, divider_w, theme);

    for t in list {
        let cik_text = t.cik.as_deref().unwrap_or("Not found");
        let cik_tone = if t.cik.is_some() {
            Tone::Plain
        } else {
            Tone::Warning
        };
        let added_text = fmt_watched_timestamp(t);
        if company_on_line1 {
            append_table_row(
                &mut out,
                "",
                cols,
                &[
                    (&t.symbol, Tone::Symbol),
                    (&t.name, Tone::Plain),
                    (cik_text, cik_tone),
                    (&added_text, Tone::Muted),
                ],
                2,
                theme,
            );
        } else {
            append_table_row(
                &mut out,
                "",
                cols,
                &[
                    (&t.symbol, Tone::Symbol),
                    (cik_text, cik_tone),
                    (&added_text, Tone::Muted),
                ],
                2,
                theme,
            );
            append_detail_wrapped(&mut out, &t.name, Tone::Plain, theme);
        }
        append_wiki_detail(&mut out, company_on_line1, t.wiki_slug.as_deref(), theme);
    }
    out
}

pub(super) fn append_wiki_detail(
    out: &mut String,
    as_branch: bool,
    wiki_slug: Option<&str>,
    theme: &Theme,
) {
    let lead = if as_branch {
        theme.detail_line(2, &theme.muted("Wikipedia:"))
    } else {
        format!("     {}", theme.muted("Wikipedia:"))
    };
    match wiki_slug {
        Some(slug) => {
            append_wrapped_text(out, &format!("{lead} "), "     ", slug, theme, Tone::Plain)
        }
        None => {
            let _ = writeln!(out, "{lead} {}", theme.warning("Not linked"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_watchlist_has_next_steps() {
        let output = render_watchlist(&[], &Theme::plain());
        assert!(output.contains("Your watchlist is empty"));
        assert!(output.contains("cvc watch add <SYMBOL>"));
    }

    #[test]
    fn linked_market_section_toggles_url_and_omits_legacy_missing_url() {
        let mut market = LinkedMarketStats {
            venue: "kalshi".into(),
            external_id: "KXTEST".into(),
            title: "Test contract".into(),
            relation: "macro".into(),
            yes_prob_pct: Some(50.0),
            delta_24h_pp: None,
            delta_7d_pp: None,
            delta_14d_pp: None,
            volume_usd: Some(20_000.0),
            spread_pp: Some(2.0),
            link_basis: crate::db::repo::LinkBasis::MacroProxy,
            liquidity_usd: None,
            open_interest_usd: None,
            thin_or_context_only: false,
            as_of_utc: None,
            url: Some("https://kalshi.com/markets/kxtest".into()),
        };
        let stats = crate::stats::compute_prediction_markets_stats(std::slice::from_ref(&market));
        let mut output = String::new();
        render_prediction_markets(&mut output, &stats, false, &Theme::plain());
        assert!(output.contains("    Kalshi · Macro · YES 50.0%"));
        assert!(output.contains("    Contract ID: KXTEST\n"));
        assert!(!output.contains("URL:"));

        output.clear();
        render_prediction_markets(&mut output, &stats, true, &Theme::plain());
        assert!(output.contains("    URL: https://kalshi.com/markets/kxtest\n"));

        market.url = None;
        let stats = crate::stats::compute_prediction_markets_stats(&[market]);
        output.clear();
        render_prediction_markets(&mut output, &stats, true, &Theme::plain());
        assert!(!output.contains("https://"));
    }

    #[test]
    fn watchlist_and_watch_mutations_preserve_full_text_and_style() {
        let records = vec![
            TickerRecord {
                symbol: "TSM".into(),
                name: "Taiwan Semiconductor Manufacturing".into(),
                cik: Some("0001046179".into()),
                wiki_slug: Some("Taiwan_Semiconductor_Manufacturing".into()),
                added_at: 1_796_604_240,
                watched_at: Some("2026-12-01T00:00:00Z".into()),
            },
            TickerRecord {
                symbol: "NEW".into(),
                name: "New Corp".into(),
                cik: None,
                wiki_slug: None,
                added_at: 1_796_604_240,
                watched_at: Some("2026-12-01T00:00:00Z".into()),
            },
        ];

        let list_plain = render_watchlist(&records, &Theme::plain());
        assert!(list_plain.contains("Taiwan Semiconductor Manufacturing"));
        assert!(list_plain.contains("  └─ Wikipedia: Taiwan_Semiconductor_Manufacturing"));
        assert!(!list_plain.contains('…'));
        for line in list_plain.lines() {
            assert!(visible_width(line) <= 120, "line overflow: {line}");
        }

        let list_color = render_watchlist(&records, &Theme::colored());
        for line in list_color.lines() {
            assert!(visible_width(line) <= 120, "color line overflow: {line}");
        }

        let added_incomplete = render_watch_added(&records[1], &Theme::plain());
        assert!(
            added_incomplete
                .contains("NEW is on your watchlist, but some company details are incomplete.")
        );
        assert!(added_incomplete.contains("Not found yet"));
        assert!(added_incomplete.contains("How to fix:"));

        let added_ok = render_watch_added(&records[0], &Theme::colored());
        assert!(added_ok.contains("\x1b["));
        assert!(added_ok.contains("Taiwan Semiconductor Manufacturing"));

        assert_eq!(
            render_watch_removed("TSM", true, &Theme::plain()),
            "Removed TSM from your watchlist (cached data preserved).\n"
        );
        assert_eq!(
            render_watch_removed("TSM", false, &Theme::plain()),
            "TSM is not on your watchlist; nothing was removed.\n"
        );
    }
}
