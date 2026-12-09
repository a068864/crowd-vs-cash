use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use serde_json::Value;

use crate::cli_format::{
    capitalize_first, fmt_cot_market_name, fmt_filing_type, fmt_market_ref_resolved, join_present,
    plural, sanitize_market_title,
};
use crate::cli_style::{
    Theme, format_wrapped_detail, pad_left, pad_right, visible_width, wrap_plain_text,
    wrap_styled_items,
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
    CompactTable, DiffSeverity, EarningsStats, FinraShortStats, InsiderStats, IssuerClass,
    LinkedMarketStats, MarketQuoteStats, MetricMove, MetricMoveKind, MetricStatus, MetricValue,
    PeriodBasis, PredictionMarketsStats, RecentFilingsStats, RetailChatterStats,
    SecFundamentalsStats, SnapshotDiff, SnapshotDiffReport, SnapshotDiffStatus, ValuationStats,
    WikiStats,
};
const MISSING: &str = "—";
const UNKNOWN_DATE: &str = "unknown-date";

mod diff;
mod dossier;
mod link;
mod macro_regime;
mod markets;
mod publisher;
mod scan;
mod sync;

#[cfg(test)]
use dossier::*;

use diff::*;
use markets::*;
use publisher::*;

pub(crate) use diff::{render_snapshot_diff_report, render_watchlist_diff};
pub(crate) use dossier::render_dossier;
pub(crate) use link::{
    render_link, render_unlink, render_watch_added, render_watch_removed, render_watchlist,
};
pub(crate) use macro_regime::render_macro_with_options;
pub(crate) use markets::render_markets;
pub use publisher::{FormattedHeadline, HeadlineInput, format_headlines, format_headlines_from};
pub(crate) use scan::render_scan;
pub(crate) use sync::{render_status, render_sync};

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
        writeln!(out, "{indent}{} {url}", theme.muted("URL:")).unwrap();
    }
}

fn append_data_status(
    out: &mut String,
    statuses: &[MetricStatus],
    errors: &[SourceErrorRecord],
    identity_unresolved: bool,
    theme: &Theme,
) {
    let count = |want: MetricStatus| statuses.iter().filter(|s| **s == want).count();
    let mut parts: Vec<String> = Vec::new();
    let unavailable = count(MetricStatus::Missing);
    let limited = count(MetricStatus::Thin);
    let suspect = count(MetricStatus::Suspect);
    if unavailable > 0 {
        parts.push(format!("{unavailable} unavailable"));
    }
    if limited > 0 {
        parts.push(format!("{limited} limited"));
    }
    if suspect > 0 {
        parts.push(format!("{suspect} check source"));
    }
    if parts.is_empty() && errors.is_empty() {
        writeln!(
            out,
            "{}",
            theme.positive("Data status: READY — no source warnings")
        )
        .unwrap();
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
    writeln!(
        out,
        "{}",
        theme.warning(&format!("Data status: PARTIAL — {}", parts.join(", ")))
    )
    .unwrap();
    if identity_unresolved {
        writeln!(
            out,
            "  {}",
            theme.muted("No source confirmed this symbol; verify the ticker and wiki slug.")
        )
        .unwrap();
    }
}

fn append_source_errors(out: &mut String, errors: &[SourceErrorRecord], theme: &Theme) {
    if errors.is_empty() {
        return;
    }
    writeln!(out, "\n{}", theme.warning("SOURCE WARNINGS")).unwrap();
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
        append_wrapped_text(out, "  - ", "    ", &msg, theme, |s| theme.warning(s));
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
            |s| theme.plain_text(s),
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
    let mut line = format!("\n{}", theme.header(title));
    if let Some(st) = status {
        let badge = format!("[{}]", metric_status(st));
        let styled_badge = match st {
            MetricStatus::Ok => theme.positive(&badge),
            MetricStatus::Thin | MetricStatus::Suspect => theme.warning(&badge),
            MetricStatus::Missing => theme.muted(&badge),
        };
        line.push(' ');
        line.push_str(&styled_badge);
    }
    if let Some(ts) = as_of {
        line.push_str(&theme.muted(&format!(" · {}", fmt_timestamp(ts))));
    }
    writeln!(out, "{line}").unwrap();
}

/// The one global KV standard: every key column is 20 visible chars and the
/// gutter between label and value is at least two spaces, in every section of
/// every command. Labels longer than 20 push the value out instead of
/// colliding with a single space.
const KV_LABEL_WIDTH: usize = 20;

fn kv_present(
    out: &mut String,
    indent: &str,
    label_width: usize,
    label: &str,
    value: String,
    theme: &Theme,
) {
    // Rows whose joined value is empty (all legs absent) are metric templates
    // for absent data: they are omitted rather than rendered as dashes.
    if !value.is_empty() {
        kv_line(out, indent, label_width, label, &value, theme);
    }
}

fn kv_line(
    out: &mut String,
    indent: &str,
    _label_width: usize,
    label: &str,
    value: &str,
    theme: &Theme,
) {
    // The call-site width is advisory; the global standard always wins.
    let width = KV_LABEL_WIDTH.max(visible_width(label) + 2);
    let prefix = format!("{indent}{}", pad_right(label, width, |s| theme.muted(s)));
    // Values wrap at the theme width so narrow terminals never get overflowing KV rows.
    // The value column starts right after the padded label, so the continuation
    // indent is exactly `indent + width` (the pad already provides the gap).
    let indent_w = visible_width(indent) + width;
    let first_w = theme.max_width().saturating_sub(indent_w);
    let cont_w = theme.max_width().saturating_sub(indent_w);
    let lines = wrap_plain_text(value, first_w, cont_w);
    for (idx, line) in lines.iter().enumerate() {
        if idx == 0 {
            writeln!(out, "{prefix}{line}").unwrap();
        } else {
            writeln!(out, "{:indent_w$}{}", "", line, indent_w = indent_w).unwrap();
        }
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
    let lines = wrap_plain_text(text, first_w, cont_w);
    for (idx, line) in lines.iter().enumerate() {
        if idx == 0 {
            writeln!(out, "{}{line}", theme.muted(first_prefix)).unwrap();
        } else {
            writeln!(out, "{cont_prefix}{line}").unwrap();
        }
    }
}

fn append_wrapped_text(
    out: &mut String,
    first_prefix: &str,
    cont_prefix: &str,
    plain: &str,
    theme: &Theme,
    style_fn: impl Fn(&str) -> String,
) {
    let first_w = theme
        .max_width()
        .saturating_sub(visible_width(first_prefix));
    let cont_w = theme.max_width().saturating_sub(visible_width(cont_prefix));
    for (idx, line) in wrap_plain_text(plain, first_w, cont_w).iter().enumerate() {
        let styled = style_fn(line);
        if idx == 0 {
            writeln!(out, "{first_prefix}{styled}").unwrap();
        } else {
            writeln!(out, "{cont_prefix}{styled}").unwrap();
        }
    }
}

fn style_missing_or_plain(text: &str, is_missing: bool, theme: &Theme) -> String {
    if is_missing {
        theme.muted(text)
    } else {
        text.to_string()
    }
}

fn style_missing_or_zero(text: &str, value: Option<f64>, theme: &Theme) -> String {
    match value {
        None => theme.muted(text),
        Some(0.0) => theme.muted(text),
        Some(v) if v < 0.0 => theme.warning(text),
        Some(_) => text.to_string(),
    }
}

fn style_signed_change(value: Option<f64>, text: &str, theme: &Theme) -> String {
    match value {
        None => theme.muted(text),
        Some(v) if v > 0.0 => theme.positive(text),
        Some(v) if v < 0.0 => theme.danger(text),
        Some(_) => theme.muted(text),
    }
}

fn style_valuation_pctl(pctl: Option<f64>, text: &str, theme: &Theme) -> String {
    match pctl {
        None => theme.muted(text),
        Some(p) if p <= 20.0 => theme.positive(text),
        Some(p) if p >= 80.0 => theme.danger(text),
        Some(_) => theme.muted(text),
    }
}

fn style_attention_pctl(pctl: Option<f64>, text: &str, theme: &Theme) -> String {
    match pctl {
        None => theme.muted(text),
        Some(p) if p >= 90.0 => theme.warning(text),
        Some(p) if (20.0..=80.0).contains(&p) => theme.muted(text),
        Some(_) => text.to_string(),
    }
}

fn style_short_pctl(pctl: Option<f64>, text: &str, theme: &Theme) -> String {
    match pctl {
        None => theme.muted(text),
        Some(p) if p >= 90.0 => theme.danger(text),
        Some(p) if p <= 10.0 => theme.positive(text),
        Some(p) if (20.0..=80.0).contains(&p) => theme.muted(text),
        Some(_) => text.to_string(),
    }
}

fn style_macro_pctl(pctl: Option<f64>, text: &str, theme: &Theme) -> String {
    match pctl {
        None => theme.muted(text),
        Some(p) if p >= 90.0 => theme.danger(text),
        Some(p) if p <= 10.0 => theme.warning(text),
        Some(p) if (20.0..=80.0).contains(&p) => theme.muted(text),
        Some(_) => text.to_string(),
    }
}

fn style_fed_prob(prob_pct: f64, text: &str, theme: &Theme) -> String {
    if prob_pct >= 50.0 {
        theme.symbol(text)
    } else if prob_pct == 0.0 {
        theme.muted(text)
    } else {
        text.to_string()
    }
}

fn style_flag(flag: &str, label: &str, theme: &Theme) -> String {
    match flag {
        "insider_cluster_buying"
        | "finra_short_bottom_decile"
        | "valuation_pe_bottom_quintile_5y"
        | "valuation_pb_bottom_quintile_5y"
        | "valuation_ev_ebitda_bottom_quintile_5y"
        | "valuation_bottom_quintile_5y"
        | "valuation_dislocation_positive_revisions"
        | "analyst_crowded_sell_or_hold"
        | "compounding_moat" => theme.positive(label),
        "insider_heavy_selling"
        | "finra_short_top_decile"
        | "valuation_pe_top_quintile_5y"
        | "valuation_pb_top_quintile_5y"
        | "valuation_ev_ebitda_top_quintile_5y"
        | "valuation_top_quintile_5y"
        | "valuation_rich_falling_estimates"
        | "sloan_accruals_high"
        | "beneish_m_manipulation_window"
        | "high_sbc_burn"
        | "shrine_dilution"
        | "insider_exercise_financed_selling" => theme.danger(label),
        "wiki_attention_spike"
        | "analyst_crowded_buy"
        | "news_volume_spike"
        | "news_narrative_spike_no_catalyst"
        | "retail_chatter_spike"
        | "odds_sharp_move"
        | "valuation_cheap_falling_estimates"
        | "sloan_accruals_elevated"
        | "beneish_m_grey_zone"
        | "piotroski_weak"
        | "ar_outpacing_revenue"
        | "inventory_outpacing_revenue" => theme.warning(label),
        _ => label.to_string(),
    }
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
    match flag {
        "wiki_attention_spike" => "Wikipedia attention spike".to_string(),
        "finra_short_top_decile" => "Short-volume share in top 10% of 90-day history".to_string(),
        "finra_short_bottom_decile" => {
            "Short-volume share in bottom 10% of 90-day history".to_string()
        }
        "insider_cluster_buying" => "Multiple insiders made discretionary buys".to_string(),
        "insider_heavy_selling" => "Heavy discretionary insider selling".to_string(),
        "odds_sharp_move" => "Sharp prediction-market odds move".to_string(),
        "analyst_crowded_buy" => "Crowded analyst buy consensus".to_string(),
        "analyst_crowded_sell_or_hold" => "Crowded analyst sell/hold consensus".to_string(),
        "news_volume_spike" => "News volume spike".to_string(),
        "news_narrative_spike_no_catalyst" => "News spike without a clear catalyst".to_string(),
        "retail_chatter_spike" => "Retail chatter spike".to_string(),
        "valuation_pe_bottom_quintile_5y" => "P/E in bottom 20% of 5-year history".to_string(),
        "valuation_pb_bottom_quintile_5y" => {
            "Price/book in bottom 20% of 5-year history".to_string()
        }
        "valuation_ev_ebitda_bottom_quintile_5y" => {
            "EV/EBITDA in bottom 20% of 5-year history".to_string()
        }
        "valuation_pe_top_quintile_5y" => "P/E in top 20% of 5-year history".to_string(),
        "valuation_pb_top_quintile_5y" => "Price/book in top 20% of 5-year history".to_string(),
        "valuation_ev_ebitda_top_quintile_5y" => {
            "EV/EBITDA in top 20% of 5-year history".to_string()
        }
        "valuation_bottom_quintile_5y" => "Valuation in bottom 20% of 5-year history".to_string(),
        "valuation_top_quintile_5y" => "Valuation in top 20% of 5-year history".to_string(),
        "valuation_dislocation_positive_revisions" => {
            "Low valuation with positive revisions".to_string()
        }
        "valuation_cheap_falling_estimates" => "Low valuation with falling estimates".to_string(),
        "valuation_rich_falling_estimates" => "High valuation with falling estimates".to_string(),
        "sloan_accruals_high" => {
            "Sloan accruals high (earnings run ahead of cash flow)".to_string()
        }
        "sloan_accruals_elevated" => "Sloan accruals elevated".to_string(),
        "beneish_m_manipulation_window" => "Beneish M-score in manipulation window".to_string(),
        "beneish_m_grey_zone" => "Beneish M-score in grey zone".to_string(),
        "piotroski_weak" => "Weak Piotroski F-score".to_string(),
        "high_sbc_burn" => "High stock-based compensation burn".to_string(),
        "shrine_dilution" => "Chronic share dilution (5y CAGR at least 5%)".to_string(),
        "ar_outpacing_revenue" => "Receivables outpacing revenue".to_string(),
        "inventory_outpacing_revenue" => "Inventory outpacing revenue".to_string(),
        "compounding_moat" => "Compounding moat (5y ROIC at least 15%)".to_string(),
        "insider_exercise_financed_selling" => "Sells financed by option exercises".to_string(),
        "bullish" => "Bullish".to_string(),
        "bearish" => "Bearish".to_string(),
        "macro" => "Macro".to_string(),
        other => other.replace('_', " "),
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

fn fmt_i64(value: i64) -> String {
    let negative = value < 0;
    let digits = value.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if negative { format!("-{out}") } else { out }
}

fn fmt_opt_count_f64(value: Option<f64>) -> String {
    value
        .filter(|v| v.is_finite())
        .map_or_else(|| MISSING.to_string(), |v| fmt_i64(v.round() as i64))
}

fn fmt_opt_pct(value: Option<f64>) -> String {
    value.map_or_else(|| MISSING.to_string(), fmt_pct)
}

fn fmt_pct(value: f64) -> String {
    if value.is_finite() {
        format!("{value:.1}%")
    } else {
        MISSING.to_string()
    }
}

fn fmt_opt_signed_pct(value: Option<f64>) -> String {
    value
        .filter(|v| v.is_finite())
        .map_or_else(|| MISSING.to_string(), |v| format!("{v:+.1}%"))
}

fn fmt_opt_pp(value: Option<f64>) -> String {
    value
        .filter(|v| v.is_finite())
        .map_or_else(|| MISSING.to_string(), |v| format!("{v:+.1} pp"))
}

fn fmt_signed_i64(value: i64) -> String {
    if value > 0 {
        format!("+{}", fmt_i64(value))
    } else {
        fmt_i64(value)
    }
}

fn fmt_f64_commas(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return MISSING.to_string();
    }
    let negative = value < 0.0;
    let formatted = format!("{:.decimals$}", value.abs());
    let (int_part, frac_part) = formatted
        .split_once('.')
        .map_or((formatted.as_str(), None), |(i, f)| (i, Some(f)));
    let mut with_commas = String::with_capacity(int_part.len() + int_part.len() / 3);
    for (idx, ch) in int_part.chars().enumerate() {
        if idx > 0 && (int_part.len() - idx).is_multiple_of(3) {
            with_commas.push(',');
        }
        with_commas.push(ch);
    }
    let sign = if negative && value != 0.0 { "-" } else { "" };
    match frac_part {
        Some(frac) => format!("{sign}{with_commas}.{frac}"),
        None => format!("{sign}{with_commas}"),
    }
}

fn fmt_signed_f64_commas(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return MISSING.to_string();
    }
    let rounded_zero = format!("{:.decimals$}", value.abs())
        .chars()
        .all(|c| c == '0' || c == '.');
    if rounded_zero {
        return fmt_f64_commas(0.0, decimals);
    }
    let base = fmt_f64_commas(value.abs(), decimals);
    if value > 0.0 {
        format!("+{base}")
    } else {
        format!("-{base}")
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
    let filled = ((clamped / 10.0).round() as usize).min(10);
    let empty = 10 - filled;
    format!(
        "[{}{}] {:>3.0}%",
        "█".repeat(filled),
        "░".repeat(empty),
        clamped
    )
}

fn fmt_pctl(value: f64) -> String {
    if !value.is_finite() {
        return MISSING.to_string();
    }
    let rounded = value.clamp(0.0, 100.0).round() as i64;
    let suffix = if (11..=13).contains(&(rounded % 100)) {
        "th"
    } else {
        match rounded % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        }
    };
    format!("{rounded}{suffix} percentile")
}

fn fmt_opt_ratio(value: Option<f64>) -> String {
    value.map_or_else(|| MISSING.to_string(), fmt_ratio)
}

fn fmt_ratio(value: f64) -> String {
    if value.is_finite() {
        format!("{value:.2}x")
    } else {
        MISSING.to_string()
    }
}

fn fmt_opt_usd(value: Option<f64>) -> String {
    value.filter(|v| v.is_finite()).map_or_else(
        || MISSING.to_string(),
        |v| {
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
        return format!("${}", fmt_i64(value.round() as i64)).replace("$-", "-$");
    };
    format!("${:.2}{suffix}", value / divisor).replace("$-", "-$")
}

fn fmt_opt_signed_contracts(value: Option<f64>) -> String {
    value.filter(|v| v.is_finite()).map_or_else(
        || MISSING.to_string(),
        |v| format!("{} contracts", fmt_signed_i64(v.round() as i64)),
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
            human_flag("shrine_dilution"),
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
            "valuation_top_quintile_5y",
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
        };
        db.upsert_ticker(&rec).await.unwrap();
        let cfg = crate::config::AppConfig::default();
        let clients = crate::sources::SourceClients::new(&cfg).unwrap();
        let svc = crate::service::CvcService::from_parts(cfg, db, clients);
        let mut dossier = svc.build_ticker_dossier(&rec, false, vec![]).await.unwrap();
        dossier.attention.wikipedia.status = MetricStatus::Suspect;
        dossier.attention.wikipedia.ratio_7d_to_90d_median = Some(4.2);
        dossier.attention.wikipedia.reason = Some("wrong wikipedia slug".into());
        dossier.insiders.status = MetricStatus::Suspect;
        dossier.insiders.reason = Some("post-IPO lockup window".into());

        let rendered = render_dossier(&dossier, false, &Theme::plain());
        assert!(rendered.contains("Crowd attention     Suspect — Wrong wikipedia slug"));
        assert!(rendered.contains("Cash / insiders     Suspect — Post-IPO lockup window"));
        assert!(!rendered.contains("Wikipedia 7d / 90d median: 4.20x"));
        assert!(!rendered.contains("discretionary buyers"));
        // Top-line status derives from section badges; KEY SIGNALS matches the badge.
        assert!(rendered.contains("Data status: PARTIAL — "));
        assert!(rendered.contains("2 check source"));
        dossier.market_context.valuation.status = MetricStatus::Thin;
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
        };
        db.upsert_ticker(&rec).await.unwrap();
        let cfg = crate::config::AppConfig::default();
        let clients = crate::sources::SourceClients::new(&cfg).unwrap();
        let svc = crate::service::CvcService::from_parts(cfg, db, clients);
        let mut dossier = svc.build_ticker_dossier(&rec, false, vec![]).await.unwrap();
        dossier.attention.wikipedia.status = MetricStatus::Suspect;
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

    #[test]
    fn kv_line_wraps_long_values_within_theme_width() {
        let theme = Theme::plain().with_max_width(40);
        let mut out = String::new();
        kv_line(
            &mut out,
            "  ",
            18,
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
        kv_line(
            &mut out,
            "  ",
            18,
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
