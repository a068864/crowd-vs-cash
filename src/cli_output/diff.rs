use super::*;

pub(crate) fn render_snapshot_diff_report(
    report: &SnapshotDiffReport,
    theme: &Theme,
    market_titles: &BTreeMap<String, String>,
) -> String {
    let mut out = match (&report.status, &report.diff) {
        (SnapshotDiffStatus::Ready, Some(diff)) => render_snapshot_diff(diff, theme, market_titles),
        (SnapshotDiffStatus::NoSnapshots, _) => format!(
            "{}\n  {}\n",
            theme.header(&format!("SNAPSHOT DIFF · {}", report.symbol)),
            theme.muted("No snapshots yet. Run `cvc analyze <SYMBOL>` first.")
        ),
        _ => format!(
            "{}\n  {}\n",
            theme.header(&format!("SNAPSHOT DIFF · {}", report.symbol)),
            theme.muted(&format!(
                "Snapshot {} captured; no baseline is available for --since {}.",
                report.current_snapshot_date.as_deref().unwrap_or("unknown"),
                report.since
            ))
        ),
    };
    if !report.filing_text_highlights.is_empty() {
        let _ = writeln!(out, "{}", theme.header("THESIS-DRIFT FILING DIFFS"));
        for h in &report.filing_text_highlights {
            let modal_note = if h.modal_hardening_count > 0 {
                format!(" · modal hardening ×{}", h.modal_hardening_count)
            } else {
                String::new()
            };
            let _ = writeln!(
                out,
                "  • {} {} ({}, +{}/-{} paragraphs{modal_note})",
                h.form, h.item_code, h.filing_date, h.added_paragraphs, h.removed_paragraphs
            );
            if let Some(excerpt) = h.thesis_drift_excerpt.as_deref().or(h.excerpt.as_deref()) {
                let _ = writeln!(out, "    {}", theme.muted(excerpt));
            }
        }
    }
    out
}

pub(crate) fn render_watchlist_diff(
    reports: &[SnapshotDiffReport],
    theme: &Theme,
    market_titles: &BTreeMap<String, String>,
) -> String {
    let mut out = format!("{}\n", theme.header("SNAPSHOT DIFF TRIAGE"));
    let mut quiet = 0usize;
    let mut no_baseline = 0usize;
    for report in reports {
        match (&report.status, &report.diff) {
            (SnapshotDiffStatus::Ready, Some(diff))
                if diff.severity == DiffSeverity::Actionable =>
            {
                let _ = writeln!(
                    out,
                    "{} · {} · {} → {}",
                    theme.symbol(&report.symbol),
                    theme.warning("Actionable"),
                    diff.previous_snapshot_date,
                    diff.current_snapshot_date
                );
                for line in snapshot_diff_lines(diff, market_titles) {
                    let _ = writeln!(out, "  • {line}");
                }
            }
            (SnapshotDiffStatus::Ready, Some(_)) => quiet += 1,
            _ => no_baseline += 1,
        }
    }
    if quiet > 0 {
        let _ = writeln!(
            out,
            "{}: no material change",
            plural(quiet, "ticker", "tickers")
        );
    }
    if no_baseline > 0 {
        let _ = writeln!(
            out,
            "{}: no comparison baseline (analyze again on a later date)",
            plural(no_baseline, "ticker", "tickers")
        );
    }
    if reports.is_empty() {
        let _ = writeln!(out, "{}", theme.muted("No watchlist snapshots."));
    }
    let _ = writeln!(out);
    out
}

/// Linked/cached prediction-market titles keyed by the raw snapshot metric
/// key (`venue:external_id`) so diff lines show the full contract question
/// instead of a shortened id.
pub(super) fn market_titles_from_dossier(d: &TickerDossier) -> BTreeMap<String, String> {
    let mut titles = BTreeMap::new();
    if let Some(tbl) = &d.prediction_markets.contracts {
        for row in &tbl.rows {
            let external_id = json_str(tbl.cell(row, "external_id"));
            let title = json_str(tbl.cell(row, "title"));
            if !external_id.is_empty() && !title.is_empty() {
                titles.insert(
                    format!("{}:{}", json_str(tbl.cell(row, "venue")), external_id),
                    title.to_string(),
                );
            }
        }
    }
    titles
}

pub(super) fn render_snapshot_diff(
    diff: &SnapshotDiff,
    theme: &Theme,
    market_titles: &BTreeMap<String, String>,
) -> String {
    let severity = match diff.severity {
        DiffSeverity::Actionable => theme.warning("Actionable"),
        DiffSeverity::Minor => theme.muted("Minor"),
        DiffSeverity::Unchanged => theme.muted("Unchanged"),
    };
    let mut out = format!(
        "\n{} · {} → {} · {}\n",
        theme.header("SINCE LAST SCAN"),
        diff.previous_snapshot_date,
        diff.current_snapshot_date,
        severity
    );
    if diff.severity == DiffSeverity::Unchanged {
        let _ = writeln!(out, "  {}", theme.muted("No material change."));
        return out;
    }
    if diff.severity == DiffSeverity::Minor {
        let _ = writeln!(
            out,
            "  {}",
            theme.muted("Only below-threshold snapshot changes.")
        );
        return out;
    }
    for line in snapshot_diff_lines(diff, market_titles) {
        let _ = writeln!(out, "  • {line}");
    }
    out
}

pub(super) fn snapshot_diff_lines(
    diff: &SnapshotDiff,
    market_titles: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut lines = Vec::new();
    if !diff.added_flags.is_empty() {
        lines.push(format!(
            "New flags: {}",
            diff.added_flags
                .iter()
                .map(|flag| human_flag(flag))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !diff.removed_flags.is_empty() {
        lines.push(format!(
            "Cleared flags: {}",
            diff.removed_flags
                .iter()
                .map(|flag| human_flag(flag))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    for event in &diff.new_primary_events {
        // Human-facing primary-filing transition: formal filing type, and the
        // new accession only (the previous one is visible in earlier snapshots).
        let filing = fmt_filing_type(&event.event);
        lines.push(
            match (
                event.previous_identifier.as_deref(),
                event.current_identifier.as_deref(),
            ) {
                (_, Some(current)) => format!("{filing}: new filing ({current})"),
                (Some(previous), None) => {
                    format!("{filing}: latest filing unavailable (was {previous})")
                }
                (None, None) => format!("{filing}: no filing reported"),
            },
        );
    }
    lines.extend(
        diff.material_metric_moves
            .iter()
            .map(|change| format_metric_move(change, market_titles)),
    );
    lines
}

pub(super) fn format_metric_move(
    change: &MetricMove,
    market_titles: &BTreeMap<String, String>,
) -> String {
    let metric = human_change_metric(&change.metric, market_titles);
    match change.kind {
        MetricMoveKind::NewlyAvailable => format!(
            "{metric}: newly available ({})",
            fmt_snapshot_value(change.unit, change.current_value)
        ),
        MetricMoveKind::Unavailable => format!(
            "{metric}: unavailable (was {})",
            fmt_snapshot_value(change.unit, change.previous_value)
        ),
        MetricMoveKind::Relative => match change.relative_change_pct {
            Some(pct) => format!(
                "{metric}: {} → {} ({pct:+.1}%)",
                fmt_snapshot_value(change.unit, change.previous_value),
                fmt_snapshot_value(change.unit, change.current_value),
            ),
            None => format!(
                "{metric}: {} → {}",
                fmt_snapshot_value(change.unit, change.previous_value),
                fmt_snapshot_value(change.unit, change.current_value),
            ),
        },
        MetricMoveKind::Absolute => {
            let delta = change.delta.unwrap_or(0.0);
            let delta_text = match change.unit {
                MetricUnit::Usd => {
                    let compact = fmt_compact_usd(delta);
                    if delta > 0.0 {
                        format!("+{compact}")
                    } else {
                        compact
                    }
                }
                MetricUnit::ProbabilityPct => format!("{delta:+.1} pp"),
                MetricUnit::Pct | MetricUnit::Ratio | MetricUnit::ZScore | MetricUnit::Raw => {
                    format!("{delta:+.2}")
                }
            };
            format!(
                "{metric}: {} → {} ({delta_text})",
                fmt_snapshot_value(change.unit, change.previous_value),
                fmt_snapshot_value(change.unit, change.current_value),
            )
        }
    }
}

pub(super) fn fmt_snapshot_value(unit: MetricUnit, value: Option<f64>) -> String {
    match value {
        Some(value) => match unit {
            MetricUnit::Usd => fmt_compact_usd(value),
            MetricUnit::Pct | MetricUnit::ProbabilityPct => format!("{value:.1}%"),
            MetricUnit::Ratio | MetricUnit::ZScore | MetricUnit::Raw => format!("{value:.2}"),
        },
        None => MISSING.to_string(),
    }
}

pub(super) fn human_change_metric(
    metric: &str,
    market_titles: &BTreeMap<String, String>,
) -> String {
    if let Some(market) = metric.strip_prefix("prediction_probability:") {
        return fmt_market_ref_resolved(market, market_titles);
    }
    match metric {
        "pe_ttm" => "Trailing P/E",
        "ev_ebitda" => "EV / EBITDA",
        "fcf_yield_pct" => "FCF yield",
        "operating_margin_ttm_pct" => "Operating margin",
        "net_cash_pct_mcap" => "Net cash / market cap",
        "yoy_revenue_growth_pct" => "Revenue growth YoY",
        "insider_net_30d_usd" => "Insider net activity (30d)",
        "attention_z_score" => "Wikipedia attention z-score",
        "retail_chatter_z_score" => "Retail chatter z-score",
        "news_velocity_z_score" => "News velocity z-score",
        _ => metric,
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_changes_are_formatted_without_raw_metric_names() {
        let changes = SnapshotDiff {
            symbol: "NVDA".into(),
            previous_snapshot_date: "2026-02-13".into(),
            current_snapshot_date: "2026-02-14".into(),
            severity: DiffSeverity::Actionable,
            added_flags: vec!["wiki_attention_spike".into()],
            removed_flags: vec![],
            new_primary_events: vec![crate::stats::PrimaryEventChange {
                event: "10q".into(),
                previous_identifier: Some("old-filing".into()),
                current_identifier: Some("new-filing".into()),
            }],
            material_metric_moves: vec![
                MetricMove {
                    metric: "pe_ttm".into(),
                    kind: MetricMoveKind::Relative,
                    previous_value: Some(20.0),
                    current_value: Some(22.0),
                    delta: Some(2.0),
                    relative_change_pct: Some(10.0),
                    unit: MetricUnit::Ratio,
                },
                MetricMove {
                    metric: "attention_z_score".into(),
                    kind: MetricMoveKind::Absolute,
                    previous_value: Some(1.0),
                    current_value: Some(2.0),
                    delta: Some(1.0),
                    relative_change_pct: None,
                    unit: MetricUnit::ZScore,
                },
                MetricMove {
                    metric: "net_cash_pct_mcap".into(),
                    kind: MetricMoveKind::Relative,
                    previous_value: Some(12.5),
                    current_value: Some(15.0),
                    delta: Some(2.5),
                    relative_change_pct: Some(20.0),
                    unit: MetricUnit::Pct,
                },
                MetricMove {
                    metric: "insider_net_30d_usd".into(),
                    kind: MetricMoveKind::Absolute,
                    previous_value: Some(0.0),
                    current_value: Some(5_000_000.0),
                    delta: Some(5_000_000.0),
                    relative_change_pct: None,
                    unit: MetricUnit::Usd,
                },
                MetricMove {
                    metric: "prediction_probability:kalshi:KX1".into(),
                    kind: MetricMoveKind::Absolute,
                    previous_value: Some(50.0),
                    current_value: Some(58.0),
                    delta: Some(8.0),
                    relative_change_pct: None,
                    unit: MetricUnit::ProbabilityPct,
                },
            ],
        };
        let output = render_snapshot_diff(&changes, &Theme::plain(), &BTreeMap::new());
        assert!(output.contains("SINCE LAST SCAN · 2026-02-13 → 2026-02-14 · Actionable"));
        assert!(output.contains("Wikipedia attention spike"));
        assert!(output.contains("SEC Form 10-Q: new filing (new-filing)"));
        assert!(output.contains("Trailing P/E: 20.00 → 22.00 (+10.0%)"));
        assert!(output.contains("Wikipedia attention z-score: 1.00 → 2.00 (+1.00)"));
        assert!(output.contains("Net cash / market cap: 12.5% → 15.0% (+20.0%)"));
        assert!(output.contains("Insider net activity (30d): $0 → $5.00M (+$5.00M)"));
        assert!(output.contains("Kalshi market …KX1: 50.0% → 58.0% (+8.0 pp)"));
        assert!(!output.contains("wiki_attention_spike"));
        assert!(!output.contains("pe_ttm"));
        assert!(!output.contains("prediction_probability:"));
    }

    #[test]
    fn snapshot_diff_resolves_linked_prediction_market_titles() {
        let changes = SnapshotDiff {
            symbol: "NVDA".into(),
            previous_snapshot_date: "2026-02-13".into(),
            current_snapshot_date: "2026-02-14".into(),
            severity: DiffSeverity::Actionable,
            added_flags: vec![],
            removed_flags: vec![],
            new_primary_events: vec![],
            material_metric_moves: vec![MetricMove {
                metric: "prediction_probability:kalshi:KX1".into(),
                kind: MetricMoveKind::NewlyAvailable,
                previous_value: None,
                current_value: Some(3.5),
                delta: None,
                relative_change_pct: None,
                unit: MetricUnit::ProbabilityPct,
            }],
        };
        let mut titles = BTreeMap::new();
        titles.insert(
            "kalshi:KX1".to_string(),
            "Will NVDA beat Q4 earnings estimates?".to_string(),
        );
        let output = render_snapshot_diff(&changes, &Theme::plain(), &titles);
        assert!(
            output.contains("Will NVDA beat Q4 earnings estimates?: newly available (3.5%)"),
            "resolved title should replace the shortened id: {output}"
        );
        assert!(!output.contains("Kalshi market"));
        // Unknown markets keep the shortened-id fallback.
        let fallback = render_snapshot_diff(&changes, &Theme::plain(), &BTreeMap::new());
        assert!(fallback.contains("Kalshi market …KX1: newly available (3.5%)"));
    }

    #[test]
    fn relative_move_without_percentage_never_renders_zero_percent() {
        let change = MetricMove {
            metric: "pe_ttm".into(),
            kind: MetricMoveKind::Relative,
            previous_value: Some(-50.0),
            current_value: Some(-20.0),
            delta: Some(30.0),
            relative_change_pct: None,
            unit: MetricUnit::Ratio,
        };
        let rendered = format_metric_move(&change, &BTreeMap::new());
        assert_eq!(rendered, "Trailing P/E: -50.00 → -20.00");
        assert!(!rendered.contains("0.0%"));
    }
}
