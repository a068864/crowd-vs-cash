use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use serde_json::Value;

use crate::cli_format::{
    capitalize_first, fmt_cot_market_name, fmt_f64_commas, fmt_filing_type, fmt_i64,
    fmt_market_ref_resolved, fmt_pctl, fmt_signed_f64_commas, join_present, plural, round_f64_i64,
    sanitize_market_title,
};
use crate::cli_style::{
    Theme, Tone, truncate_display_width, visible_width, wrap_plain_text, wrap_styled_items,
    write_padded,
};
use crate::db::repo::{EventLinkRecord, TickerRecord};
use crate::error::{SourceErrorRecord, format_source_warning};
use crate::service::FundamentalContext;
use crate::service::{
    FredSeriesSummary, MacroRegimeReport, MacroSection, SyncStatusReport, TickerDossier,
    WatchlistScanRow,
};
use crate::sources::polymarket::{MACRO_MARKET_CATEGORIES, PredictionMarketCandidate};
use crate::sources::{
    canonicalize_news_url, clean_snippet, is_duplicate_headline, normalize_headline_tokens,
};
use crate::stats::{
    AccrualBand, AnalystCrowding, BeneishZone, CompactTable, DataReadiness, DiffSeverity,
    DilutionBand, EarningsStats, FedDominantOutcome, FinraShortStats, InsiderRegime, InsiderStats,
    IssuerClass, LinkedMarketStats, MarketQuoteStats, MetricMove, MetricMoveKind, MetricStatus,
    MetricUnit, MetricValue, PercentileBand, PeriodBasis, PredictionMarketsStats,
    RecentFilingsStats, RetailChatterStats, SecFundamentalsStats, SignalTone, SnapshotDiff,
    SnapshotDiffReport, SnapshotDiffStatus, ValuationStats, WikiStats, describe_flag,
};
const MISSING: &str = crate::cli_format::DASH;
const UNKNOWN_DATE: &str = "unknown-date";

mod diff;
mod dossier;
mod headlines;
mod link;
mod macro_regime;
mod markets;
mod publisher;
mod scan;
mod sync;

#[cfg(test)]
use dossier::*;

use diff::{market_titles_from_dossier, render_snapshot_diff};
use markets::{human_venue, render_prediction_markets};
use publisher::append_formatted_headlines;

pub(crate) use diff::{render_snapshot_diff_report, render_watchlist_diff};
pub(crate) use dossier::render_dossier_with_freshness;
pub(crate) use link::{
    render_link, render_unlink, render_watch_added, render_watch_removed, render_watchlist,
};
pub(crate) use macro_regime::render_macro_with_options;
pub(crate) use markets::render_markets;
pub use publisher::{
    FormattedHeadline, HeadlineInput, format_headlines, format_headlines_from,
    render_watchlist_briefing_html, render_watchlist_briefing_markdown,
};
pub(crate) use scan::render_scan_with_freshness;
pub(crate) use sync::{render_status_with_freshness, render_sync};

fn append_url_line(
    out: &mut String,
    indent: &str,
    url: Option<&str>,
    show_urls: bool,
    theme: &Theme,
) {
    if !show_urls {
        return;
    }
    if let Some(url) = url.filter(|url| {
        (url.starts_with("https://") || url.starts_with("http://"))
            && url.chars().all(|c| !c.is_control() && !c.is_whitespace())
    }) {
        let _ = writeln!(out, "{indent}{} {url}", theme.paint(Tone::Muted, "URL:"));
    }
}

fn append_get_started(out: &mut String, step3: &str, theme: &Theme) {
    let _ = writeln!(out, "\n{}", theme.header("Get started:"));
    let _ = writeln!(out, "  1. cvc watch add <SYMBOL>");
    let _ = writeln!(out, "  2. cvc sync <SYMBOL>");
    let _ = writeln!(out, "  3. {step3}");
}

fn append_detail_wrapped(out: &mut String, text: &str, tone: Tone, theme: &Theme) {
    let width = theme.max_width().saturating_sub(5).max(1);
    for (idx, part) in wrap_plain_text(text, width, width).iter().enumerate() {
        if idx == 0 {
            out.push_str("  ");
            theme.write_painted(out, Tone::Muted, "└─ ");
        } else {
            out.push_str("     ");
        }
        theme.write_painted(out, tone, part);
        out.push('\n');
    }
}

#[derive(Clone, Copy)]
enum Align {
    Left,
    Right,
}

struct Col {
    label: &'static str,
    width: usize,
    align: Align,
}

impl Col {
    const fn left(label: &'static str, width: usize) -> Self {
        Self {
            label,
            width,
            align: Align::Left,
        }
    }

    const fn right(label: &'static str, width: usize) -> Self {
        Self {
            label,
            width,
            align: Align::Right,
        }
    }
}

fn append_table_header(
    out: &mut String,
    indent: &str,
    cols: &[Col],
    gap: usize,
    divider_w: usize,
    theme: &Theme,
) {
    out.push_str(indent);
    for (i, col) in cols.iter().enumerate() {
        if i > 0 {
            for _ in 0..gap {
                out.push(' ');
            }
        }
        write_padded(
            out,
            col.label,
            col.width,
            matches!(col.align, Align::Right),
            theme,
            Tone::Muted,
        );
    }
    out.push('\n');
    if divider_w > 0 {
        let _ = writeln!(out, "{indent}{}", theme.divider(divider_w));
    }
}

fn append_table_row(
    out: &mut String,
    indent: &str,
    cols: &[Col],
    cells: &[(&str, Tone)],
    gap: usize,
    theme: &Theme,
) {
    out.push_str(indent);
    for (i, (col, &(text, tone))) in cols.iter().zip(cells).enumerate() {
        if i > 0 {
            for _ in 0..gap {
                out.push(' ');
            }
        }
        write_padded(
            out,
            text,
            col.width,
            matches!(col.align, Align::Right),
            theme,
            tone,
        );
    }
    out.push('\n');
}

fn append_data_status(
    out: &mut String,
    readiness: DataReadiness,
    counts: (usize, usize, usize),
    errors: &[SourceErrorRecord],
    identity_unresolved: bool,
    theme: &Theme,
) {
    let (missing_count, thin_count, suspect_count) = counts;
    let mut parts: Vec<String> = Vec::new();
    if missing_count > 0 {
        parts.push(format!("{missing_count} unavailable"));
    }
    if thin_count > 0 {
        parts.push(format!("{thin_count} limited"));
    }
    if suspect_count > 0 {
        parts.push(format!("{suspect_count} check source"));
    }
    if readiness == DataReadiness::Ready && parts.is_empty() && errors.is_empty() {
        append_wrapped_text(
            out,
            "",
            "  ",
            "Data status: READY — no source warnings",
            theme,
            Tone::Positive,
        );
        return;
    }
    if !errors.is_empty() {
        if parts.is_empty() {
            parts.push(format!(
                "{} source warning(s); available cached values retained",
                errors.len()
            ));
        } else {
            parts.push(format!("{} source warning(s)", errors.len()));
        }
    }
    let partial_msg = format!("Data status: PARTIAL — {}", parts.join(", "));
    append_wrapped_text(out, "", "  ", &partial_msg, theme, Tone::Warning);
    if identity_unresolved {
        append_wrapped_text(
            out,
            "  ",
            "  ",
            "No source confirmed this symbol; verify the ticker and wiki slug.",
            theme,
            Tone::Muted,
        );
    }
}

fn append_confidence_cap(
    out: &mut String,
    confidence_cap: &str,
    cap_reasons: &[String],
    theme: &Theme,
) {
    if confidence_cap.is_empty() {
        return;
    }
    let tone = match confidence_cap {
        "low" => Tone::Danger,
        "moderate" => Tone::Warning,
        _ => Tone::Positive,
    };
    let cap_upper = confidence_cap.to_ascii_uppercase();
    let msg = if cap_reasons.is_empty() {
        format!("Confidence cap: {cap_upper}")
    } else {
        format!("Confidence cap: {cap_upper} — {}", cap_reasons.join("; "))
    };
    append_wrapped_text(out, "", "  ", &msg, theme, tone);
}

fn append_source_errors(out: &mut String, errors: &[SourceErrorRecord], theme: &Theme) {
    if errors.is_empty() {
        return;
    }
    let _ = writeln!(out, "\n{}", theme.warning("SOURCE WARNINGS"));
    // Collapse repeats of the same rendered warning (e.g. one warning recorded per ticker)
    let mut grouped: Vec<(String, usize)> = Vec::new();
    for error in errors {
        let msg = format_source_warning(&error.source, &error.message);
        if let Some(entry) = grouped.iter_mut().find(|(m, _)| *m == msg) {
            entry.1 += 1;
        } else {
            grouped.push((msg, 1));
        }
    }
    for (mut msg, count) in grouped {
        if count > 1 {
            msg.push_str(&format!(" (×{count})"));
        }
        append_wrapped_text(out, "  - ", "    ", &msg, theme, Tone::Warning);
    }
}

fn append_reason(out: &mut String, reason: Option<&str>, theme: &Theme) {
    if let Some(reason) = reason {
        let text = human_reason(reason);
        append_wrapped_text(
            out,
            &format!("  {} ", theme.muted("Note:")),
            "        ",
            &text,
            theme,
            Tone::Plain,
        );
    }
}

fn append_section_header(
    out: &mut String,
    title: &str,
    status: Option<MetricStatus>,
    as_of: Option<&str>,
    theme: &Theme,
) {
    out.push('\n');
    let max_w = theme.max_width();
    let title_fitted = truncate_display_width(title, max_w);
    let title_w = visible_width(&title_fitted);
    let badge_info = status.map(|st| {
        let tone = match st {
            MetricStatus::Ok => Tone::Positive,
            MetricStatus::Thin | MetricStatus::Suspect => Tone::Warning,
            MetricStatus::Missing => Tone::Muted,
        };
        (format!("[{}]", metric_status(st)), tone)
    });
    let ts_plain = as_of.map(fmt_timestamp);
    let ts_suffix = ts_plain.as_deref().map(|ts| format!(" · {ts}"));

    let badge_w = badge_info
        .as_ref()
        .map_or(0, |(badge, _)| 1 + visible_width(badge));
    let ts_w = ts_suffix.as_deref().map_or(0, visible_width);

    if title_w + badge_w + ts_w <= max_w {
        theme.write_painted(out, Tone::Header, &title_fitted);
        if let Some((badge, tone)) = badge_info {
            out.push(' ');
            theme.write_painted(out, tone, &badge);
        }
        if let Some(suffix) = ts_suffix {
            theme.write_painted(out, Tone::Muted, &suffix);
        }
        out.push('\n');
        return;
    }

    theme.write_painted(out, Tone::Header, &title_fitted);
    let mut second_parts: Vec<String> = Vec::new();
    if let Some((badge, tone)) = badge_info {
        if title_w + 1 + visible_width(&badge) <= max_w {
            out.push(' ');
            theme.write_painted(out, tone, &badge);
        } else {
            second_parts.push(theme.paint(tone, &badge));
        }
    }
    out.push('\n');
    if let Some(ts) = ts_plain {
        second_parts.push(theme.muted(&ts));
    }
    for line in wrap_styled_items(&second_parts, " · ", "  ", "  ", max_w) {
        out.push_str(&line);
        out.push('\n');
    }
}

/// The one global KV standard: every key column is 20 visible chars and the
/// gutter between label and value is at least two spaces, in every section of
/// every command. Labels longer than 20 push the value out instead of
/// colliding with a single space. Only when the remaining value column would
/// shrink below [`MIN_KV_VALUE_WIDTH`] does the row stack label over value.
const KV_LABEL_WIDTH: usize = 20;
const MIN_KV_VALUE_WIDTH: usize = 12;

fn kv_present(out: &mut String, indent: &str, label: &str, value: String, theme: &Theme) {
    // Rows whose joined value is empty (all legs absent) are metric templates
    // for absent data: they are omitted rather than rendered as dashes.
    if !value.is_empty() {
        kv_tone(out, indent, label, &value, Tone::Plain, theme);
    }
}

fn kv(out: &mut String, indent: &str, label: &str, value: &str, theme: &Theme) {
    kv_tone(out, indent, label, value, Tone::Plain, theme);
}

fn kv_tone(out: &mut String, indent: &str, label: &str, value: &str, tone: Tone, theme: &Theme) {
    kv_col(out, indent, KV_LABEL_WIDTH, label, value, tone, theme);
}

fn kv_col(
    out: &mut String,
    indent: &str,
    min_width: usize,
    label: &str,
    value: &str,
    tone: Tone,
    theme: &Theme,
) {
    let width = min_width.max(visible_width(label) + 2);
    let indent_w = visible_width(indent) + width;
    if indent_w + MIN_KV_VALUE_WIDTH > theme.max_width() {
        let label_budget = theme
            .max_width()
            .saturating_sub(visible_width(indent))
            .max(1);
        let fitted_label = truncate_display_width(label, label_budget);
        out.push_str(indent);
        theme.write_painted(out, Tone::Muted, &fitted_label);
        out.push('\n');
        let val_indent = format!("{indent}  ");
        let val_w = theme
            .max_width()
            .saturating_sub(visible_width(&val_indent))
            .max(1);
        for line in wrap_plain_text(value, val_w, val_w) {
            out.push_str(&val_indent);
            theme.write_painted(out, tone, &line);
            out.push('\n');
        }
        return;
    }

    let first_w = theme.max_width().saturating_sub(indent_w);
    let cont_w = theme.max_width().saturating_sub(indent_w);
    for (idx, line) in wrap_plain_text(value, first_w, cont_w).iter().enumerate() {
        if idx == 0 {
            out.push_str(indent);
            write_padded(out, label, width, false, theme, Tone::Muted);
        } else {
            for _ in 0..indent_w {
                out.push(' ');
            }
        }
        theme.write_painted(out, tone, line);
        out.push('\n');
    }
}

fn append_wrapped_bullet(
    out: &mut String,
    first_prefix: &str,
    cont_prefix: &str,
    text: &str,
    theme: &Theme,
) {
    let first_w = theme
        .max_width()
        .saturating_sub(visible_width(first_prefix));
    let cont_w = theme.max_width().saturating_sub(visible_width(cont_prefix));
    for (idx, line) in wrap_plain_text(text, first_w, cont_w).iter().enumerate() {
        if idx == 0 {
            theme.write_painted(out, Tone::Muted, first_prefix);
        } else {
            out.push_str(cont_prefix);
        }
        out.push_str(line);
        out.push('\n');
    }
}

fn append_wrapped_text(
    out: &mut String,
    first_prefix: &str,
    cont_prefix: &str,
    plain: &str,
    theme: &Theme,
    tone: Tone,
) {
    let first_w = theme
        .max_width()
        .saturating_sub(visible_width(first_prefix));
    let cont_w = theme.max_width().saturating_sub(visible_width(cont_prefix));
    for (idx, line) in wrap_plain_text(plain, first_w, cont_w).iter().enumerate() {
        out.push_str(if idx == 0 { first_prefix } else { cont_prefix });
        theme.write_painted(out, tone, line);
        out.push('\n');
    }
}

fn tone_from_signal(signal: SignalTone) -> Tone {
    match signal {
        SignalTone::Positive => Tone::Positive,
        SignalTone::Warning => Tone::Warning,
        SignalTone::Danger => Tone::Danger,
        SignalTone::Muted => Tone::Muted,
        SignalTone::Plain => Tone::Plain,
        SignalTone::Symbol => Tone::Symbol,
    }
}

fn tone_from_valuation_band(band: Option<PercentileBand>) -> Tone {
    match band {
        None => Tone::Muted,
        Some(PercentileBand::BottomDecile | PercentileBand::BottomQuintile) => Tone::Positive,
        Some(PercentileBand::TopQuintile | PercentileBand::TopDecile) => Tone::Danger,
        Some(PercentileBand::Neutral) => Tone::Muted,
    }
}

fn tone_from_attention_band(band: Option<PercentileBand>) -> Tone {
    match band {
        None => Tone::Muted,
        Some(PercentileBand::TopDecile) => Tone::Warning,
        Some(PercentileBand::Neutral) => Tone::Muted,
        Some(
            PercentileBand::BottomDecile
            | PercentileBand::BottomQuintile
            | PercentileBand::TopQuintile,
        ) => Tone::Plain,
    }
}

fn tone_from_short_band(band: Option<PercentileBand>) -> Tone {
    match band {
        None => Tone::Muted,
        Some(PercentileBand::Neutral) => Tone::Muted,
        Some(
            PercentileBand::BottomDecile
            | PercentileBand::BottomQuintile
            | PercentileBand::TopQuintile
            | PercentileBand::TopDecile,
        ) => Tone::Plain,
    }
}

fn tone_from_macro_band(band: Option<PercentileBand>) -> Tone {
    match band {
        None => Tone::Muted,
        Some(PercentileBand::TopDecile) => Tone::Danger,
        Some(PercentileBand::BottomDecile) => Tone::Warning,
        Some(PercentileBand::Neutral) => Tone::Muted,
        Some(PercentileBand::BottomQuintile | PercentileBand::TopQuintile) => Tone::Plain,
    }
}

fn tone_from_fed_col(
    dominant: FedDominantOutcome,
    column: FedDominantOutcome,
    prob_pct: f64,
) -> Tone {
    if dominant == column {
        Tone::Symbol
    } else if prob_pct == 0.0 {
        Tone::Muted
    } else {
        Tone::Plain
    }
}

fn tone_flag(flag: &str) -> Tone {
    tone_from_signal(describe_flag(flag).tone)
}

fn style_signal(signal: Option<SignalTone>, text: &str, theme: &Theme) -> String {
    theme.paint(signal.map_or(Tone::Muted, tone_from_signal), text)
}

fn style_valuation_band(band: Option<PercentileBand>, text: &str, theme: &Theme) -> String {
    theme.paint(tone_from_valuation_band(band), text)
}

fn style_attention_band(band: Option<PercentileBand>, text: &str, theme: &Theme) -> String {
    theme.paint(tone_from_attention_band(band), text)
}

fn style_short_band(band: Option<PercentileBand>, text: &str, theme: &Theme) -> String {
    theme.paint(tone_from_short_band(band), text)
}

fn style_flag(flag: &str, label: &str, theme: &Theme) -> String {
    theme.paint(tone_flag(flag), label)
}

fn unavailable(reason: Option<&str>) -> String {
    reason.map_or_else(|| "Not available".to_string(), human_reason)
}

fn human_reason(reason: &str) -> String {
    let lower = reason.to_lowercase();
    if lower.contains("finnhub") && lower.contains("not configured") {
        "Finnhub is not configured. Add FINNHUB_API_KEY to ~/.crowd-vs-cash/.env.".to_string()
    } else if reason.starts_with("no prediction markets linked") {
        "No linked contracts. Use cvc search-markets, then cvc link.".to_string()
    } else {
        capitalize_first(&reason.replace('_', " "))
    }
}

pub(crate) fn human_flag(flag: &str) -> String {
    let desc = describe_flag(flag);
    if desc.code == "unknown" {
        flag.replace('_', " ")
    } else {
        desc.label.to_string()
    }
}

fn metric_status(status: MetricStatus) -> &'static str {
    match status {
        MetricStatus::Ok => "OK",
        MetricStatus::Thin => "LIMITED HISTORY",
        MetricStatus::Missing => "NOT AVAILABLE",
        MetricStatus::Suspect => "CHECK SOURCE",
    }
}

fn json_str(value: Option<&Value>) -> &str {
    value.and_then(Value::as_str).unwrap_or(MISSING)
}

fn json_f64(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|v| v.is_finite())
}

fn fmt_opt_f64(value: Option<f64>, decimals: usize) -> String {
    value.map_or_else(|| MISSING.to_string(), |v| fmt_f64(v, decimals))
}

fn fmt_f64(value: f64, decimals: usize) -> String {
    if value.is_finite() {
        let value = if value == 0.0 { 0.0 } else { value };
        format!("{value:.decimals$}")
    } else {
        MISSING.to_string()
    }
}

fn fmt_opt_i64(value: Option<i64>) -> String {
    value.map_or_else(|| MISSING.to_string(), fmt_i64)
}

fn fmt_opt_count_f64(value: Option<f64>) -> String {
    value
        .filter(|v| v.is_finite())
        .map_or_else(|| MISSING.to_string(), |v| fmt_i64(round_f64_i64(v)))
}

fn fmt_opt_pct(value: Option<f64>) -> String {
    value.map_or_else(|| MISSING.to_string(), fmt_pct)
}

fn fmt_pct(value: f64) -> String {
    if value.is_finite() {
        let v = if value == 0.0 { 0.0 } else { value };
        format!("{v:.1}%")
    } else {
        MISSING.to_string()
    }
}

fn fmt_opt_signed_pct(value: Option<f64>) -> String {
    value.filter(|v| v.is_finite()).map_or_else(
        || MISSING.to_string(),
        |v| {
            let v = if v == 0.0 { 0.0 } else { v };
            format!("{v:+.1}%")
        },
    )
}

fn fmt_opt_pp(value: Option<f64>) -> String {
    value.filter(|v| v.is_finite()).map_or_else(
        || MISSING.to_string(),
        |v| {
            let v = if v == 0.0 { 0.0 } else { v };
            format!("{v:+.1} pp")
        },
    )
}

fn fmt_signed_i64(value: i64) -> String {
    if value > 0 {
        format!("+{}", fmt_i64(value))
    } else {
        fmt_i64(value)
    }
}

fn fmt_opt_probability(value: Option<f64>) -> String {
    value
        .filter(|v| v.is_finite())
        .map_or_else(|| MISSING.to_string(), |v| format!("{:.1}%", v * 100.0))
}

fn fmt_opt_pctl_short(value: Option<f64>) -> String {
    value.map_or_else(|| MISSING.to_string(), fmt_pctl)
}

fn fmt_pctl_bar(value: Option<f64>) -> String {
    let Some(p) = value.filter(|v| v.is_finite()) else {
        return MISSING.to_string();
    };
    let clamped = p.clamp(0.0, 100.0);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0.0..=100.0 so bar count is bounded in 0..=10"
    )]
    let filled = ((clamped / 10.0).round() as usize).min(10);
    let empty = 10 - filled;
    format!(
        "[{}{}] {:>3.0}%",
        "█".repeat(filled),
        "░".repeat(empty),
        clamped
    )
}

fn fmt_opt_ratio(value: Option<f64>) -> String {
    value.map_or_else(|| MISSING.to_string(), fmt_ratio)
}

fn fmt_ratio(value: f64) -> String {
    if value.is_finite() {
        let v = if value == 0.0 { 0.0 } else { value };
        format!("{v:.2}x")
    } else {
        MISSING.to_string()
    }
}

fn fmt_opt_usd(value: Option<f64>) -> String {
    value.filter(|v| v.is_finite()).map_or_else(
        || MISSING.to_string(),
        |v| {
            let v = if v == 0.0 { 0.0 } else { v };
            if v < 0.0 {
                format!("-${:.2}", v.abs())
            } else {
                format!("${v:.2}")
            }
        },
    )
}

fn fmt_opt_signed_usd(value: Option<f64>) -> String {
    value.filter(|v| v.is_finite()).map_or_else(
        || MISSING.to_string(),
        |v| {
            let v = if v == 0.0 { 0.0 } else { v };
            if v < 0.0 {
                format!("-${:.2}", v.abs())
            } else {
                format!("+${v:.2}")
            }
        },
    )
}

fn fmt_opt_compact_usd(value: Option<f64>) -> String {
    value.map_or_else(|| MISSING.to_string(), fmt_compact_usd)
}

fn fmt_compact_usd(value: f64) -> String {
    if !value.is_finite() {
        return MISSING.to_string();
    }
    let abs = value.abs();
    let (divisor, suffix) = if abs >= 1_000_000_000_000.0 {
        (1_000_000_000_000.0, "T")
    } else if abs >= 1_000_000_000.0 {
        (1_000_000_000.0, "B")
    } else if abs >= 1_000_000.0 {
        (1_000_000.0, "M")
    } else if abs >= 1_000.0 {
        (1_000.0, "K")
    } else {
        let rounded = round_f64_i64(value);
        return if rounded < 0 {
            format!("-${}", fmt_i64(-rounded))
        } else {
            format!("${}", fmt_i64(rounded))
        };
    };
    let scaled = abs / divisor;
    if value < 0.0 {
        format!("-${scaled:.2}{suffix}")
    } else {
        format!("${scaled:.2}{suffix}")
    }
}

fn fmt_signed_compact_usd(value: f64) -> String {
    if !value.is_finite() {
        return MISSING.to_string();
    }
    if value > 0.0 {
        format!("+{}", fmt_compact_usd(value))
    } else {
        fmt_compact_usd(value)
    }
}

fn fmt_opt_signed_contracts(value: Option<f64>) -> String {
    value.filter(|v| v.is_finite()).map_or_else(
        || MISSING.to_string(),
        |v| format!("{} contracts", fmt_signed_i64(round_f64_i64(v))),
    )
}

pub(crate) fn fmt_timestamp(raw: &str) -> String {
    if let Ok(value) = DateTime::parse_from_rfc3339(raw) {
        return value
            .with_timezone(&Utc)
            .format("%Y-%m-%d %H:%M UTC")
            .to_string();
    }
    if let Ok(value) = NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        return value.format("%Y-%m-%d").to_string();
    }
    raw.to_string()
}

fn fmt_unix_timestamp(timestamp: i64) -> String {
    DateTime::<Utc>::from_timestamp(timestamp, 0).map_or_else(
        || MISSING.to_string(),
        |v| v.format("%Y-%m-%d %H:%M UTC").to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_warnings_dedupe_rendered_aliases() {
        let errors = vec![
            SourceErrorRecord::new("edgar", "HTTP 500"),
            SourceErrorRecord::new("edgar_xbrl", "HTTP 500"),
        ];
        let mut output = String::new();
        append_source_errors(&mut output, &errors, &Theme::plain());
        assert_eq!(output.matches("SEC EDGAR: Refresh failed.").count(), 1);
        assert!(output.contains("(×2)"));
    }

    #[test]
    fn formats_finance_values_and_missing_states() {
        assert_eq!(fmt_compact_usd(1_250_000.0), "$1.25M");
        assert_eq!(fmt_compact_usd(1.68e12), "$1.68T");
        assert_eq!(fmt_compact_usd(1684.2e9), "$1.68T");
        assert_eq!(fmt_compact_usd(-1_250_000.0), "-$1.25M");
        assert_eq!(fmt_opt_signed_usd(Some(-2.29)), "-$2.29");
        assert_eq!(fmt_opt_probability(Some(0.62)), "62.0%");
        assert_eq!(fmt_opt_pp(Some(-2.4)), "-2.4 pp");
        assert_eq!(fmt_opt_f64(Some(f64::NAN), 2), "—");
        assert_eq!(fmt_opt_f64(None, 2), "—");
    }

    #[test]
    fn formats_percentile_suffixes_and_dates() {
        for (value, expected) in [
            (1.0, "1st"),
            (2.0, "2nd"),
            (3.0, "3rd"),
            (11.0, "11th"),
            (21.0, "21st"),
            (92.0, "92nd"),
        ] {
            assert!(fmt_pctl(value).starts_with(expected));
        }
        assert_eq!(
            fmt_timestamp("2026-02-14T15:30:00Z"),
            "2026-02-14 15:30 UTC"
        );
        assert_eq!(fmt_timestamp("2026-02-14"), "2026-02-14");
        assert_eq!(
            fmt_timestamp("2026-02-14T15:30:00+02:00"),
            "2026-02-14 13:30 UTC"
        );
    }

    #[test]
    fn forensic_flags_have_human_labels_and_colors() {
        assert_eq!(
            human_flag("sloan_accruals_high"),
            "Sloan accruals high (earnings run ahead of cash flow)"
        );
        assert_eq!(
            human_flag("chronic_dilution"),
            "Chronic share dilution (5y CAGR at least 5%)"
        );
        assert_eq!(
            human_flag("insider_exercise_financed_selling"),
            "Sells financed by option exercises"
        );
        // Colored flags are styled (non-empty); unknown flags fall through unchanged.
        assert_eq!(human_flag("some_unknown_flag"), "some unknown flag");
    }

    #[test]
    fn translates_all_known_flags() {
        for flag in [
            "wiki_attention_spike",
            "finra_short_top_decile",
            "insider_cluster_buying",
            "valuation_pe_bottom_quintile_5y",
            "valuation_pb_bottom_quintile_5y",
            "valuation_ev_ebitda_bottom_quintile_5y",
            "valuation_pe_top_quintile_5y",
            "valuation_pb_top_quintile_5y",
            "valuation_ev_ebitda_top_quintile_5y",
            "chronic_dilution",
        ] {
            assert!(!human_flag(flag).contains('_'));
        }
    }

    #[tokio::test]
    async fn key_signals_flag_suspect_wikipedia_and_insiders() {
        let db = crate::db::Db::open_in_memory().await.unwrap();
        let rec = TickerRecord {
            symbol: "SUSP".into(),
            name: "Suspect Corp".into(),
            cik: Some("0000000001".into()),
            wiki_slug: Some("Suspect_Corp".into()),
            added_at: 1_796_000_000,
            watched_at: None,
        };
        db.upsert_cached_ticker(&rec.metadata()).await.unwrap();
        let cfg = crate::config::AppConfig::default();
        let clients = crate::sources::SourceClients::new(&cfg).unwrap();
        let svc = crate::service::CvcService::from_parts(cfg, db, clients);
        let mut dossier = svc.build_ticker_dossier(&rec, false, vec![]).await.unwrap();
        dossier.attention.wikipedia.status = MetricStatus::Suspect;
        dossier.attention.wikipedia.ratio_7d_to_90d_median = Some(4.2);
        dossier.attention.wikipedia.reason = Some("wrong wikipedia slug".into());
        dossier.insiders.status = MetricStatus::Suspect;
        dossier.insiders.reason = Some("post-IPO lockup window".into());
        dossier.data_completeness.suspect_count = 2;
        dossier.data_completeness.readiness = DataReadiness::Partial;

        let rendered = render_dossier(&dossier, false, &Theme::plain());
        assert!(rendered.contains("Crowd attention     Suspect — Wrong wikipedia slug"));
        assert!(rendered.contains("Cash / insiders     Suspect — Post-IPO lockup window"));
        assert!(!rendered.contains("Wikipedia 7d / 90d median: 4.20x"));
        assert!(!rendered.contains("discretionary buyers"));
        assert!(rendered.contains("Data status: PARTIAL — "));
        assert!(rendered.contains("2 check source"));
        dossier.market_context.valuation.status = MetricStatus::Thin;
        dossier.data_completeness.thin_count = 1;
        let rendered = render_dossier(&dossier, false, &Theme::plain());
        assert!(rendered.contains("Valuation           Limited — P/E missing"));
        assert!(rendered.contains("VALUATION [LIMITED HISTORY]"));
    }

    #[tokio::test]
    async fn key_signals_suspect_wikipedia_shows_pageview_summary_and_note_hypothesis() {
        let db = crate::db::Db::open_in_memory().await.unwrap();
        let rec = TickerRecord {
            symbol: "SUSP".into(),
            name: "Suspect Corp".into(),
            cik: Some("0000000001".into()),
            wiki_slug: Some("Suspect_Corp".into()),
            added_at: 1_796_000_000,
            watched_at: None,
        };
        db.upsert_cached_ticker(&rec.metadata()).await.unwrap();
        let cfg = crate::config::AppConfig::default();
        let clients = crate::sources::SourceClients::new(&cfg).unwrap();
        let svc = crate::service::CvcService::from_parts(cfg, db, clients);
        let mut dossier = svc.build_ticker_dossier(&rec, false, vec![]).await.unwrap();
        dossier.attention.wikipedia.status = MetricStatus::Suspect;
        dossier.attention.wikipedia.is_possible_redirect = true;
        dossier.attention.wikipedia.reason = Some(
            "possible redirect or wrong article for slug 'Nebius Group N.V.'; re-link the article with `cvc watch add <SYMBOL> --wiki-slug <SLUG>`".into(),
        );
        dossier.attention.wikipedia.median_90d_views_per_day = Some(0.0);
        dossier.attention.wikipedia.avg_7d_views_per_day = Some(0.29);

        let rendered = render_dossier(&dossier, false, &Theme::plain());
        // KEY SIGNALS shows the pageview evidence alone.
        assert!(rendered.contains(
            "Crowd attention     Suspect — Near-zero pageviews (median 0/day, 7d avg 0.29/day)"
        ));
        assert!(!rendered.contains("suggest redirect"));
        // The section note carries the slug hypothesis and the override advice.
        assert!(rendered.contains("Note: Possible redirect or wrong article for slug"));
        // Rejoin the wrapped note before asserting the advice tail verbatim.
        let flat = rendered.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flat.contains(
            "Note: Possible redirect or wrong article for slug 'Nebius Group N.V.'; re-link the article with `cvc watch add <SYMBOL> --wiki-slug <SLUG>`"
        ));
    }

    #[tokio::test]
    async fn rich_multiple_fixture_renders_fallback_valuation_suppressed_pe_and_dynamic_regime() {
        use crate::stats::{
            ContrarianRegime, ContrarianRegimeAssessment, CrowdState, ForensicTrigger,
            PeSuppressionReason, PercentileBand, ValuationState,
        };

        let db = crate::db::Db::open_in_memory().await.unwrap();
        let rec = TickerRecord {
            symbol: "RICH".into(),
            name: "Rich Multiple Co".into(),
            cik: Some("0001318605".into()),
            wiki_slug: Some("Rich_Multiple_Co".into()),
            added_at: 1_796_000_000,
            watched_at: None,
        };
        db.upsert_cached_ticker(&rec.metadata()).await.unwrap();
        let cfg = crate::config::AppConfig::default();
        let clients = crate::sources::SourceClients::new(&cfg).unwrap();
        let svc = crate::service::CvcService::from_parts(cfg, db, clients);
        let mut dossier = svc.build_ticker_dossier(&rec, false, vec![]).await.unwrap();

        dossier.market_context.valuation.status = MetricStatus::Ok;
        dossier.market_context.valuation.pe_ttm = None;
        dossier.market_context.valuation.pe_suppression_reason =
            Some(PeSuppressionReason::OutlierGt200);
        dossier.market_context.valuation.forward_pe = Some(196.3);
        dossier.market_context.valuation.ev_ebitda = Some(132.1);
        dossier.market_context.valuation.ev_ebitda_5y_median = Some(67.3);
        dossier.market_context.valuation.ev_ebitda_5y_pctl = Some(80.0);
        dossier.market_context.valuation.ev_ebitda_5y_band = Some(PercentileBand::TopQuintile);
        dossier
            .fundamental_context
            .forensic_summary
            .forensic_gate_active = true;
        dossier
            .fundamental_context
            .forensic_summary
            .forensic_triggers = vec![
            ForensicTrigger::SbcTurnsPositiveFcfNegative,
            ForensicTrigger::FilingRiskChurn,
        ];
        dossier.divergence_context.contrarian_regime = Some(ContrarianRegimeAssessment {
            regime: Some(ContrarianRegime::RichMultipleDivergence),
            conviction_tier: None,
            valuation_state: ValuationState::Rich,
            crowd_state: CrowdState::Cooling,
            forensic_triggers: vec![
                ForensicTrigger::SbcTurnsPositiveFcfNegative,
                ForensicTrigger::FilingRiskChurn,
            ],
            confidence_capped: false,
            reasons: vec![
                "sbc_turns_positive_fcf_negative".into(),
                "filing_high_risk_churn".into(),
            ],
        });

        let rendered = render_dossier(&dossier, false, &Theme::plain());
        assert!(
            rendered.contains("EV/EBITDA 132.1 · 80th percentile (5y) · Fwd P/E 196.3"),
            "KEY SIGNALS valuation must fall back to EV/EBITDA + Fwd P/E: {rendered}"
        );
        assert!(
            rendered.contains(">200x (outlier cap)"),
            "VALUATION section must render >200x outlier cap for suppressed P/E: {rendered}"
        );
        assert!(
            !rendered.contains("Missing             P/E"),
            "suppressed >200x P/E must not appear under Missing: {rendered}"
        );
        assert!(
            rendered.contains("Forensic gate ACTIVE"),
            "Forensic gate label missing: {rendered}"
        );
        assert!(
            rendered.contains(
                "Rich multiple / fundamental divergence (SBC flips FCF negative, elevated filing risk churn)"
            ),
            "Dynamic regime headline/reasons mismatch: {rendered}"
        );
        let regime_line = rendered
            .lines()
            .find(|l| l.trim_start().starts_with("Regime"))
            .unwrap_or("")
            .to_ascii_lowercase();
        let low = rendered.to_ascii_lowercase();
        assert!(
            !low.contains("value trap"),
            "Rich stock must never say value trap: {rendered}"
        );
        assert!(
            !low.contains("crowded"),
            "Cooling crowd must never say crowded: {rendered}"
        );
        assert!(
            !regime_line.contains("accruals"),
            "Unfired accruals must not leak into regime: {regime_line}"
        );
        assert!(
            !regime_line.contains("acute sec debt/accounting shock"),
            "Unfired debt shock must not leak into regime: {regime_line}"
        );
    }

    #[test]
    fn kv_line_wraps_long_values_within_theme_width() {
        let theme = Theme::plain().with_max_width(40);
        let mut out = String::new();
        kv(
            &mut out,
            "  ",
            "Missing",
            "one two three four five six seven eight nine ten eleven",
            &theme,
        );
        let lines: Vec<&str> = out.lines().collect();
        assert!(lines.len() > 1, "expected wrapping: {out:?}");
        for line in &lines {
            assert!(
                line.chars().count() <= 40,
                "line overflows 40 cols: {line:?}"
            );
        }
        let indent_w = 2 + 20; // indent + KV_LABEL_WIDTH
        for cont in &lines[1..] {
            assert!(
                cont.starts_with(&" ".repeat(indent_w)),
                "misaligned continuation: {cont:?}"
            );
        }
    }

    #[test]
    fn kv_line_wrap_measures_styled_values_by_visible_width() {
        let theme = Theme::plain().with_max_width(40);
        let mut out = String::new();
        // 17 visible columns inside 9 columns of ANSI escape codes; measuring
        // the raw string would wrongly wrap this short value.
        kv(
            &mut out,
            "  ",
            "Key",
            "\x1b[90m01234 56789 abcde\x1b[0m",
            &theme,
        );
        assert_eq!(
            out.lines().count(),
            1,
            "styled value should fit one line: {out:?}"
        );
    }
}
