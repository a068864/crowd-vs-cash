use super::*;

pub(crate) fn render_link(
    link: &EventLinkRecord,
    snapshot: Option<&LinkedMarketStats>,
    errors: &[SourceErrorRecord],
    theme: &Theme,
) -> String {
    let mut out = String::new();
    writeln!(
        out,
        "{}",
        theme.positive(&format!("Linked prediction market to {}", link.symbol))
    )
    .unwrap();
    writeln!(out).unwrap();
    kv_line(
        &mut out,
        "  ",
        13,
        "Market",
        &theme.symbol(&link.title),
        theme,
    );
    kv_line(&mut out, "  ", 13, "Venue", human_venue(&link.venue), theme);
    kv_line(
        &mut out,
        "  ",
        13,
        "Relationship",
        &human_flag(&link.relation),
        theme,
    );
    if let Some(snapshot) = snapshot {
        kv_line(
            &mut out,
            "  ",
            13,
            "YES",
            &style_missing_or_plain(
                &fmt_opt_pct(snapshot.yes_prob_pct),
                snapshot.yes_prob_pct.is_none(),
                theme,
            ),
            theme,
        );
        kv_line(
            &mut out,
            "  ",
            13,
            "Volume",
            &style_missing_or_plain(
                &fmt_opt_compact_usd(snapshot.volume_usd),
                snapshot.volume_usd.is_none(),
                theme,
            ),
            theme,
        );
        let updated = snapshot
            .as_of_utc
            .as_deref()
            .map_or_else(|| MISSING.to_string(), fmt_timestamp);
        kv_line(&mut out, "  ", 13, "Updated", &theme.muted(&updated), theme);
    } else {
        kv_line(
            &mut out,
            "  ",
            13,
            "Initial quote",
            &theme.warning(&format!(
                "Not available — retry with cvc analyze {} --refresh",
                link.symbol
            )),
            theme,
        );
    }
    append_source_errors(&mut out, errors, theme);
    out
}

pub(crate) fn render_watch_added(record: &TickerRecord, theme: &Theme) -> String {
    let mut out = String::new();
    let incomplete = record.cik.is_none() || record.wiki_slug.is_none();
    if incomplete {
        writeln!(
            out,
            "{}",
            theme.warning(&format!(
                "{} is on your watchlist, but some company details are incomplete.",
                record.symbol
            ))
        )
        .unwrap();
    } else {
        writeln!(
            out,
            "{}",
            theme.positive(&format!("{} is on your watchlist", record.symbol))
        )
        .unwrap();
    }
    writeln!(out).unwrap();
    kv_line(
        &mut out,
        "  ",
        14,
        "Company",
        &theme.symbol(&record.name),
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        14,
        "SEC company",
        &record
            .cik
            .as_deref()
            .map_or_else(|| theme.warning("Not found yet"), str::to_string),
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        14,
        "Wikipedia",
        &record
            .wiki_slug
            .as_deref()
            .map_or_else(|| theme.warning("Not found yet"), str::to_string),
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        14,
        "Added",
        &theme.muted(&fmt_unix_timestamp(record.added_at)),
        theme,
    );
    if incomplete {
        writeln!(out, "\n{}", theme.header("How to fix:")).unwrap();
        writeln!(out, "  Retry with: cvc sync {}", record.symbol).unwrap();
        writeln!(
            out,
            "  Or specify a page: cvc watch add {} --wiki-slug <SLUG>",
            record.symbol
        )
        .unwrap();
    }
    out
}

pub(crate) fn render_watch_removed(symbol: &str, removed: bool, theme: &Theme) -> String {
    if removed {
        format!(
            "{}\n",
            theme.positive(&format!("Removed {symbol} and its local history."))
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
    if list.is_empty() {
        return format!(
            "{}\n\n{}\n  1. cvc watch add <SYMBOL>\n  2. cvc sync <SYMBOL>\n  3. cvc analyze <SYMBOL>\n",
            theme.muted("Your watchlist is empty."),
            theme.header("Get started:")
        );
    }
    let mut out = String::new();
    writeln!(
        out,
        "{} {}",
        theme.header("WATCHLIST"),
        theme.muted(&plural(list.len(), "company", "companies"))
    )
    .unwrap();
    writeln!(out).unwrap();

    let max_company = list
        .iter()
        .map(|t| visible_width(&t.name))
        .max()
        .unwrap_or(7)
        .max(7);
    let company_on_line1 = 8 + 2 + max_company + 2 + 12 + 2 + 22 <= theme.max_width();

    if company_on_line1 {
        let header = format!(
            "{}  {}  {}  {}",
            pad_right("Symbol", 8, |s| theme.muted(s)),
            pad_right("Company", max_company, |s| theme.muted(s)),
            pad_right("SEC company", 12, |s| theme.muted(s)),
            theme.muted("Added"),
        );
        let width = (8 + 2 + max_company + 2 + 12 + 2 + 22).min(theme.max_width());
        writeln!(out, "{header}").unwrap();
        writeln!(out, "{}", theme.divider(width)).unwrap();
        for t in list {
            let cik_text = t.cik.as_deref().unwrap_or("Not found");
            let added_text = fmt_unix_timestamp(t.added_at);
            let row1 = format!(
                "{}  {}  {}  {}",
                pad_right(&t.symbol, 8, |s| theme.symbol(s)),
                pad_right(&t.name, max_company, |s| theme.plain_text(s)),
                pad_right(cik_text, 12, |s| if t.cik.is_some() {
                    theme.plain_text(s)
                } else {
                    theme.warning(s)
                }),
                theme.muted(&added_text),
            );
            writeln!(out, "{row1}").unwrap();
            append_wiki_detail(&mut out, true, t.wiki_slug.as_deref(), theme);
        }
    } else {
        let header = format!(
            "{}  {}  {}",
            pad_right("Symbol", 8, |s| theme.muted(s)),
            pad_right("SEC company", 12, |s| theme.muted(s)),
            theme.muted("Added"),
        );
        writeln!(out, "{header}").unwrap();
        writeln!(out, "{}", theme.divider(48)).unwrap();
        for t in list {
            let cik_text = t.cik.as_deref().unwrap_or("Not found");
            let added_text = fmt_unix_timestamp(t.added_at);
            let row1 = format!(
                "{}  {}  {}",
                pad_right(&t.symbol, 8, |s| theme.symbol(s)),
                pad_right(cik_text, 12, |s| if t.cik.is_some() {
                    theme.plain_text(s)
                } else {
                    theme.warning(s)
                }),
                theme.muted(&added_text),
            );
            writeln!(out, "{row1}").unwrap();
            writeln!(
                out,
                "{}",
                format_wrapped_detail(theme, 2, &t.name, theme.max_width())
            )
            .unwrap();
            append_wiki_detail(&mut out, false, t.wiki_slug.as_deref(), theme);
        }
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
        Some(slug) => append_wrapped_text(out, &format!("{lead} "), "     ", slug, theme, |s| {
            theme.plain_text(s)
        }),
        None => writeln!(out, "{lead} {}", theme.warning("Not linked")).unwrap(),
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
            },
            TickerRecord {
                symbol: "NEW".into(),
                name: "New Corp".into(),
                cik: None,
                wiki_slug: None,
                added_at: 1_796_604_240,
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
            "Removed TSM and its local history.\n"
        );
        assert_eq!(
            render_watch_removed("TSM", false, &Theme::plain()),
            "TSM is not on your watchlist; nothing was removed.\n"
        );
    }
}
