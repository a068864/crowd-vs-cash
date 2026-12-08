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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadlineInput<'a> {
    pub date: Option<&'a str>,
    pub source: Option<&'a str>,
    pub title: &'a str,
    pub url: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedHeadline {
    pub id: String,
    pub date: String,
    pub publisher: String,
    pub title: String,
    pub url: Option<String>,
    pub line: String,
}

/// Standardizes, deduplicates, and sequentially numbers news headlines into
/// `[H01] YYYY-MM-DD [Publisher] <Clean Headline>`.
pub fn format_headlines(items: &[HeadlineInput<'_>]) -> Vec<FormattedHeadline> {
    format_headlines_from(items, 1)
}

/// Standardizes, deduplicates, and sequentially numbers news headlines starting at `start_id`
/// so merged queries, feeds, or sections never reset numbering back to `[H01]`.
pub fn format_headlines_from(
    items: &[HeadlineInput<'_>],
    start_id: usize,
) -> Vec<FormattedHeadline> {
    struct Entry {
        date: String,
        publisher: String,
        publisher_is_fallback: bool,
        title: String,
        url: Option<String>,
        canon_url: Option<String>,
        norm_title: String,
        tokens: BTreeSet<String>,
    }

    let mut kept: Vec<Entry> = Vec::new();

    for item in items {
        let cleaned_raw = clean_headline_text(item.title);
        if cleaned_raw.is_empty() {
            continue;
        }
        let (publisher, publisher_is_fallback, clean_title) =
            extract_publisher_and_title(&cleaned_raw, item.source);
        if clean_title.is_empty() {
            continue;
        }

        let date = normalize_headline_date(item.date);
        let url = item
            .url
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .map(String::from);
        let canon_url = url.as_deref().and_then(canonicalize_news_url);
        let (norm_title, tokens) = normalize_headline_tokens(&clean_title, None, None, false);
        if norm_title.is_empty() {
            continue;
        }

        let dup_idx = kept.iter().position(|prev| {
            let url_match = prev
                .canon_url
                .as_deref()
                .zip(canon_url.as_deref())
                .is_some_and(|(a, b)| a == b);
            url_match
                || is_duplicate_headline(
                    &prev.norm_title,
                    &prev.tokens,
                    &norm_title,
                    &tokens,
                    0.85,
                    3,
                    None,
                )
        });

        if let Some(idx) = dup_idx {
            let existing = &mut kept[idx];
            if existing.publisher_is_fallback && !publisher_is_fallback {
                existing.publisher = publisher;
                existing.publisher_is_fallback = false;
            }
            if existing.date == UNKNOWN_DATE && date != UNKNOWN_DATE {
                existing.date = date;
            }
            if existing.url.is_none() && url.is_some() {
                existing.url = url;
                existing.canon_url = canon_url;
            }
            continue;
        }

        kept.push(Entry {
            date,
            publisher,
            publisher_is_fallback,
            title: clean_title,
            url,
            canon_url,
            norm_title,
            tokens,
        });
    }

    let start = start_id.max(1);
    kept.into_iter()
        .enumerate()
        .map(|(offset, entry)| {
            let id = format!("H{:02}", start + offset);
            let line = format!(
                "[{id}] {} [{}] {}",
                entry.date, entry.publisher, entry.title
            );
            FormattedHeadline {
                id,
                date: entry.date,
                publisher: entry.publisher,
                title: entry.title,
                url: entry.url,
                line,
            }
        })
        .collect()
}

fn append_formatted_headlines(
    out: &mut String,
    items: &[HeadlineInput<'_>],
    limit: Option<usize>,
    show_urls: bool,
    theme: &Theme,
) -> usize {
    let mut formatted = format_headlines(items);
    if let Some(max_items) = limit {
        formatted.truncate(max_items);
    }
    for h in &formatted {
        let prefix_plain = format!("[{}] {} [{}]", h.id, h.date, h.publisher);
        let prefix_styled = theme.muted(&prefix_plain);
        let first_avail = theme
            .max_width()
            .saturating_sub(4 + visible_width(&prefix_plain) + 1);
        let cont_avail = theme.max_width().saturating_sub(4);
        let wrapped = wrap_plain_text(&h.title, first_avail, cont_avail);
        if let Some((first, rest)) = wrapped.split_first() {
            writeln!(out, "  - {prefix_styled} {first}").unwrap();
            for line in rest {
                writeln!(out, "    {line}").unwrap();
            }
        }
        append_url_line(out, "    ", h.url.as_deref(), show_urls, theme);
    }
    formatted.len()
}

fn normalize_headline_date(raw: Option<&str>) -> String {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return UNKNOWN_DATE.to_string();
    };
    let lower = s.to_ascii_lowercase();
    if matches!(lower.as_str(), "unknown" | "unknown-date" | "not reported") {
        return UNKNOWN_DATE.to_string();
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return dt.with_timezone(&Utc).format("%Y-%m-%d").to_string();
    }
    if let Ok(dt) = DateTime::parse_from_rfc2822(s) {
        return dt.with_timezone(&Utc).format("%Y-%m-%d").to_string();
    }
    for fmt in ["%Y-%m-%d", "%Y/%m/%d", "%d %b %Y", "%b %d, %Y"] {
        if let Ok(d) = NaiveDate::parse_from_str(s, fmt) {
            return d.format("%Y-%m-%d").to_string();
        }
    }
    for fmt in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(s, fmt) {
            return dt.format("%Y-%m-%d").to_string();
        }
    }
    if let Ok(epoch) = s.parse::<i64>() {
        let secs = if epoch.abs() >= 100_000_000_000 {
            epoch / 1_000
        } else {
            epoch
        };
        if let Some(dt) = DateTime::<Utc>::from_timestamp(secs, 0) {
            return dt.format("%Y-%m-%d").to_string();
        }
    }
    UNKNOWN_DATE.to_string()
}

fn clean_headline_text(raw: &str) -> String {
    let mut normalized = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\u{2018}' | '\u{2019}' => normalized.push('\''),
            '\u{201c}' | '\u{201d}' => normalized.push('"'),
            '\u{2013}' | '\u{2014}' => normalized.push('-'),
            '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{feff}' => {}
            c if c.is_control() || c.is_whitespace() => normalized.push(' '),
            c => normalized.push(c),
        }
    }
    clean_snippet(&normalized, usize::MAX)
}

fn extract_publisher_and_title(cleaned: &str, raw_source: Option<&str>) -> (String, bool, String) {
    let provider = raw_source
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && !s.eq_ignore_ascii_case("unknown")
                && !s.eq_ignore_ascii_case("not reported")
        })
        .map(canonicalize_publisher);
    let source_is_aggregator = provider.as_ref().map(|(_, is_agg)| *is_agg).unwrap_or(true);

    let mut extracted: Option<(String, bool)> = None;
    let mut text = cleaned.trim();

    // 1. Strip leading bracketed tags (including stacked tags like `[finnhub] [Yahoo]`).
    for _ in 0..4 {
        let Some(after_open) = text.strip_prefix('[') else {
            break;
        };
        let Some(end) = after_open.find(']') else {
            break;
        };
        let tag = after_open[..end].trim();
        let rest = &after_open[end + 1..];
        let valid_boundary = rest.is_empty()
            || rest.starts_with(|c: char| c.is_whitespace() || matches!(c, ':' | '-'));
        if tag.is_empty()
            || tag.chars().count() > 45
            || tag.contains('?')
            || tag.contains('!')
            || !valid_boundary
        {
            break;
        }
        record_extracted_publisher(&mut extracted, tag);
        text = rest.trim_start();
        if let Some(stripped) = text.strip_prefix(": ").or_else(|| text.strip_prefix("- ")) {
            text = stripped.trim_start();
        }
    }

    // 2. Strip explicit known leading publisher prefixes such as `Seeking Alpha: ...`.
    for sep in [": ", " - "] {
        if let Some((prefix, rest)) = text.split_once(sep) {
            let prefix = prefix.trim();
            let rest = rest.trim();
            if !rest.is_empty()
                && (is_known_publisher(prefix) || matches_provider(prefix, provider.as_ref()))
            {
                record_extracted_publisher(&mut extracted, prefix);
                text = rest;
                break;
            }
        }
    }

    // 3. Strip trailing publisher suffixes (e.g. ` - Seeking Alpha`, ` | Bloomberg`).
    for _ in 0..2 {
        let split = [" - ", " | "]
            .iter()
            .filter_map(|sep| text.rfind(sep).map(|idx| (idx, sep.len())))
            .max_by_key(|(idx, _)| *idx);
        let Some((idx, sep_len)) = split else {
            break;
        };
        let left = text[..idx].trim();
        let suffix = text[idx + sep_len..].trim();
        if left.is_empty()
            || suffix.is_empty()
            || suffix.chars().count() > 45
            || suffix.contains('?')
            || suffix.contains('!')
        {
            break;
        }
        let qualifies = is_known_publisher(suffix)
            || looks_like_domain(suffix)
            || matches_provider(suffix, provider.as_ref())
            || matches_provider(suffix, extracted.as_ref())
            || (source_is_aggregator && looks_like_generic_publisher(suffix));
        if !qualifies {
            break;
        }
        record_extracted_publisher(&mut extracted, suffix);
        text = left;
    }

    let final_title = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let (publisher, is_fallback) = match (extracted, provider) {
        (Some((name, false)), _) => (name, false),
        (_, Some((name, false))) => (name, false),
        (_, Some((name, true))) => (name, true),
        (Some((name, true)), None) => (name, true),
        (None, None) => ("Unknown".to_string(), true),
    };

    (publisher, is_fallback, final_title)
}

fn record_extracted_publisher(extracted: &mut Option<(String, bool)>, raw_tag: &str) {
    if is_headline_id_tag(raw_tag) {
        return;
    }
    let (canon, is_agg) = canonicalize_publisher(raw_tag);
    if canon.is_empty() {
        return;
    }
    match extracted {
        None => *extracted = Some((canon, is_agg)),
        Some((_, true)) if !is_agg => *extracted = Some((canon, false)),
        _ => {}
    }
}

fn is_headline_id_tag(tag: &str) -> bool {
    let trimmed = tag.trim();
    let Some(rest) = trimmed
        .strip_prefix('H')
        .or_else(|| trimmed.strip_prefix('h'))
    else {
        return false;
    };
    !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
}

fn matches_provider(candidate: &str, provider: Option<&(String, bool)>) -> bool {
    let Some((prov_name, _)) = provider else {
        return false;
    };
    let (cand_name, _) = canonicalize_publisher(candidate);
    cand_name.eq_ignore_ascii_case(prov_name)
}

fn looks_like_domain(raw: &str) -> bool {
    let s = raw.trim().to_ascii_lowercase();
    !s.contains(' ')
        && (s.ends_with(".com")
            || s.ends_with(".org")
            || s.ends_with(".net")
            || s.ends_with(".io")
            || s.ends_with(".co")
            || s.ends_with(".uk")
            || s.ends_with(".gov"))
}

fn looks_like_generic_publisher(raw: &str) -> bool {
    let words: Vec<&str> = raw.split_whitespace().collect();
    if words.is_empty() || words.len() > 6 {
        return false;
    }
    if !raw.chars().any(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    if raw.ends_with(['?', '!', ';', ':']) {
        return false;
    }
    if words.len() >= 4 {
        let first = words[0].to_ascii_lowercase();
        if matches!(
            first.as_str(),
            "what"
                | "why"
                | "how"
                | "when"
                | "where"
                | "here"
                | "here's"
                | "is"
                | "are"
                | "will"
                | "can"
                | "should"
                | "could"
                | "still"
        ) {
            return false;
        }
    }
    true
}

fn lookup_canonical_publisher(raw: &str) -> Option<(&'static str, bool)> {
    let trimmed = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '[' | ']' | '"' | '\'' | '(' | ')'));
    if trimmed.is_empty() {
        return None;
    }
    let spaced = trimmed
        .replace('_', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let compact: String = spaced
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();

    match spaced.as_str() {
        "finnhub" => Some(("Finnhub", true)),
        "google news" | "gnews" => Some(("Google News", true)),
        "rss local" => Some(("RSS Local", true)),
        "yahoo" | "yahoo rss" | "yahoo.com" | "finance.yahoo.com" => Some(("Yahoo", false)),
        "yahoo finance" => Some(("Yahoo Finance", false)),
        "seeking alpha" | "sa rss" | "seekingalpha.com" => Some(("Seeking Alpha", false)),
        "reuters" | "reuters.com" => Some(("Reuters", false)),
        "bloomberg" | "bloomberg.com" | "bloomberg news" => Some(("Bloomberg", false)),
        "cnbc" | "cnbc.com" => Some(("CNBC", false)),
        "wsj" | "wsj.com" => Some(("WSJ", false)),
        "wall street journal" | "the wall street journal" => Some(("Wall Street Journal", false)),
        "financial times" | "ft.com" => Some(("Financial Times", false)),
        "ft" => Some(("FT", false)),
        "marketwatch" | "marketwatch.com" => Some(("MarketWatch", false)),
        "barrons" | "barron's" | "barrons.com" => Some(("Barron's", false)),
        "benzinga" | "benzinga.com" => Some(("Benzinga", false)),
        "tipranks" | "tipranks.com" => Some(("TipRanks", false)),
        "zacks" | "zacks.com" | "zacks investment research" => Some(("Zacks", false)),
        "motley fool" | "the motley fool" | "fool.com" => Some(("The Motley Fool", false)),
        "investorplace" | "investorplace.com" => Some(("InvestorPlace", false)),
        "associated press" => Some(("Associated Press", false)),
        "ap" | "ap news" | "apnews.com" => Some(("AP News", false)),
        "dow jones" => Some(("Dow Jones", false)),
        "forbes" | "forbes.com" => Some(("Forbes", false)),
        "fortune" | "fortune.com" => Some(("Fortune", false)),
        "business insider" | "businessinsider.com" => Some(("Business Insider", false)),
        "techcrunch" | "techcrunch.com" => Some(("TechCrunch", false)),
        "investopedia" | "investopedia.com" => Some(("Investopedia", false)),
        "thestreet" | "the street" | "thestreet.com" => Some(("TheStreet", false)),
        "barchart" | "barchart.com" => Some(("Barchart", false)),
        "gurufocus" | "gurufocus.com" => Some(("GuruFocus", false)),
        "simply wall st" | "simply wall st." => Some(("Simply Wall St", false)),
        "globenewswire" | "globe newswire" => Some(("GlobeNewswire", false)),
        "pr newswire" => Some(("PR Newswire", false)),
        "business wire" => Some(("Business Wire", false)),
        "fox business" | "foxbusiness.com" => Some(("Fox Business", false)),
        "cnn" | "cnn.com" => Some(("CNN", false)),
        "cnn business" => Some(("CNN Business", false)),
        "bbc" | "bbc news" | "bbc.com" => Some(("BBC News", false)),
        "nyt" | "nytimes" | "nytimes.com" => Some(("NYT", false)),
        "new york times" | "the new york times" => Some(("New York Times", false)),
        "washington post" | "the washington post" => Some(("Washington Post", false)),
        "morningstar" | "morningstar.com" => Some(("Morningstar", false)),
        "insider monkey" => Some(("Insider Monkey", false)),
        "24/7 wall st" | "24/7 wall st." => Some(("24/7 Wall St.", false)),
        "sec" | "edgar" => Some(("SEC", false)),
        "fred" => Some(("FRED", false)),
        "cftc" => Some(("CFTC", false)),
        "federal reserve" => Some(("Federal Reserve", false)),
        _ => match compact.as_str() {
            "googlenews" => Some(("Google News", true)),
            "rsslocal" => Some(("RSS Local", true)),
            "seekingalpha" | "sarss" => Some(("Seeking Alpha", false)),
            "yahoofinance" => Some(("Yahoo Finance", false)),
            "yahoorss" => Some(("Yahoo", false)),
            "dowjones" => Some(("Dow Jones", false)),
            "prnewswire" => Some(("PR Newswire", false)),
            "businesswire" => Some(("Business Wire", false)),
            "foxbusiness" => Some(("Fox Business", false)),
            "cnnbusiness" => Some(("CNN Business", false)),
            "apnews" => Some(("AP News", false)),
            _ => None,
        },
    }
}

fn is_known_publisher(raw: &str) -> bool {
    lookup_canonical_publisher(raw).is_some()
}

fn canonicalize_publisher(raw: &str) -> (String, bool) {
    if let Some((canon, is_agg)) = lookup_canonical_publisher(raw) {
        return (canon.to_string(), is_agg);
    }
    let cleaned = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '[' | ']' | '"' | '\'' | '(' | ')'))
        .replace('_', " ");
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    if words.is_empty() {
        return (String::new(), false);
    }
    const MINOR_WORDS: &[&str] = &[
        "a", "an", "and", "at", "by", "for", "in", "of", "on", "or", "the", "to",
    ];
    let formatted = words
        .into_iter()
        .enumerate()
        .map(|(idx, word)| {
            let all_caps_acronym = word.len() >= 2
                && word.len() <= 5
                && word.chars().all(|c| c.is_ascii_uppercase() || c == '&');
            if all_caps_acronym {
                return word.to_string();
            }
            let lower = word.to_ascii_lowercase();
            if idx > 0 && MINOR_WORDS.contains(&lower.as_str()) {
                return lower;
            }
            word.split('-')
                .map(|part| {
                    let mut chars = part.chars();
                    match chars.next() {
                        Some(first) => {
                            let mut out = first.to_uppercase().to_string();
                            out.push_str(&chars.as_str().to_lowercase());
                            out
                        }
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join("-")
        })
        .collect::<Vec<_>>()
        .join(" ");
    (formatted, false)
}

pub(crate) fn render_dossier(d: &TickerDossier, show_urls: bool, theme: &Theme) -> String {
    let mut out = String::new();
    writeln!(
        out,
        "{}",
        theme.header(&format!("{} ({})", d.name, d.symbol))
    )
    .unwrap();
    writeln!(
        out,
        "{}",
        theme.muted(&format!("As of {}", fmt_timestamp(&d.as_of_utc)))
    )
    .unwrap();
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
    writeln!(out, "{}", theme.divider(78)).unwrap();

    writeln!(
        out,
        "\n{} {}",
        theme.header("KEY SIGNALS"),
        theme.muted("— factual indicators, not a recommendation")
    )
    .unwrap();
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
        writeln!(out, "\n{}", theme.header("SIGNAL DETAILS")).unwrap();
        for flag in &d.empirical_flags {
            let styled = style_flag(flag, &human_flag(flag), theme);
            writeln!(out, "  - {styled}").unwrap();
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
                v.market_cap_usd.map(fmt_compact_usd).unwrap_or_default(),
            ),
            (
                "Enterprise value",
                v.enterprise_value_usd
                    .map(fmt_compact_usd)
                    .unwrap_or_default(),
            ),
            ("P/E", pe_row),
            (
                "Forward P/E",
                v.forward_pe.map(|x| fmt_f64(x, 1)).unwrap_or_default(),
            ),
            ("Price / book", pb_row),
            ("EV / EBITDA", ev_row),
            (
                "FCF yield",
                v.fcf_yield_pct
                    .map(|x| style_missing_or_zero(&fmt_pct(x), Some(x), theme))
                    .unwrap_or_default(),
            ),
            (
                "Operating margin",
                v.operating_margin_ttm_pct.map(fmt_pct).unwrap_or_default(),
            ),
            (
                "Net cash / cap",
                v.net_cash_pct_mcap.map(fmt_pct).unwrap_or_default(),
            ),
            (
                "Gross buyback",
                v.gross_buyback_yield_pct
                    .map(|x| style_missing_or_zero(&fmt_pct(x), Some(x), theme))
                    .unwrap_or_default(),
            ),
            (
                "Share change YoY",
                v.net_diluted_share_chg_yoy_pct
                    .map(|x| fmt_opt_signed_pct(Some(x)))
                    .unwrap_or_default(),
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
                b if b >= 80.0 => format!("{} / {}", theme.warning(&fmt_pct(b)), fmt_pct(*s)),
                b if b <= 20.0 => format!("{} / {}", theme.positive(&fmt_pct(b)), fmt_pct(*s)),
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
    writeln!(
        out,
        "  {}",
        theme.muted("Not short interest; this is off-exchange short volume / total volume.")
    )
    .unwrap();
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

fn append_earnings_section(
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
                .map(|b| plural(b, "beat", "beats"))
                .unwrap_or_else(|| MISSING.to_string()),
            earnings
                .misses_count
                .map(|m| plural(m, "miss", "misses"))
                .unwrap_or_else(|| MISSING.to_string()),
        );
        kv_line(out, "  ", 20, "History", &history, theme);
    }
    // The earnings note belongs to this section; never orphaned under the
    // preceding section.
    append_reason(out, earnings.reason.as_deref(), theme);
}

fn append_sec_fundamentals_section(out: &mut String, f: &SecFundamentalsStats, theme: &Theme) {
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

fn append_retail_chatter_section(out: &mut String, rc: &RetailChatterStats, theme: &Theme) {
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

fn render_fundamental_context(out: &mut String, fc: &FundamentalContext, theme: &Theme) {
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
        let styled = if v.available_components == 9 && v.score <= 3 {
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
/// 20-char kv_line label column and never loses its separator.
fn diff_item_short_label(item_code: &str) -> &str {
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

fn append_market_quote(out: &mut String, q: &MarketQuoteStats, theme: &Theme) {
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
    let usd_leg = q
        .change_usd
        .map(|v| fmt_opt_signed_usd(Some(v)))
        .unwrap_or_default();
    let pct_leg = q
        .change_pct
        .map(|v| format!("({})", fmt_opt_signed_pct(Some(v))))
        .unwrap_or_default();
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

fn append_insider_stats(out: &mut String, ins: &InsiderStats, theme: &Theme) {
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

pub(crate) fn render_snapshot_diff_report(
    report: &SnapshotDiffReport,
    theme: &Theme,
    market_titles: &BTreeMap<String, String>,
) -> String {
    match (&report.status, &report.diff) {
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
    }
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
                writeln!(
                    out,
                    "{} · {} · {} → {}",
                    theme.symbol(&report.symbol),
                    theme.warning("Actionable"),
                    diff.previous_snapshot_date,
                    diff.current_snapshot_date
                )
                .unwrap();
                for line in snapshot_diff_lines(diff, market_titles) {
                    writeln!(out, "  • {line}").unwrap();
                }
            }
            (SnapshotDiffStatus::Ready, Some(_)) => quiet += 1,
            _ => no_baseline += 1,
        }
    }
    if quiet > 0 {
        writeln!(
            out,
            "{}: no material change",
            plural(quiet, "ticker", "tickers")
        )
        .unwrap();
    }
    if no_baseline > 0 {
        writeln!(
            out,
            "{}: no comparison baseline (analyze again on a later date)",
            plural(no_baseline, "ticker", "tickers")
        )
        .unwrap();
    }
    if reports.is_empty() {
        writeln!(out, "{}", theme.muted("No watchlist snapshots.")).unwrap();
    }
    writeln!(out).unwrap();
    out
}

/// Linked/cached prediction-market titles keyed by the raw snapshot metric
/// key (`venue:external_id`) so diff lines show the full contract question
/// instead of a shortened id.
fn market_titles_from_dossier(d: &TickerDossier) -> BTreeMap<String, String> {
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

fn render_snapshot_diff(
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
        writeln!(out, "  {}", theme.muted("No material change.")).unwrap();
        return out;
    }
    if diff.severity == DiffSeverity::Minor {
        writeln!(
            out,
            "  {}",
            theme.muted("Only below-threshold snapshot changes.")
        )
        .unwrap();
        return out;
    }
    for line in snapshot_diff_lines(diff, market_titles) {
        writeln!(out, "  • {line}").unwrap();
    }
    out
}

fn snapshot_diff_lines(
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

fn format_metric_move(change: &MetricMove, market_titles: &BTreeMap<String, String>) -> String {
    let metric = human_change_metric(&change.metric, market_titles);
    match change.kind {
        MetricMoveKind::NewlyAvailable => format!(
            "{metric}: newly available ({})",
            fmt_snapshot_value(&change.metric, change.current_value)
        ),
        MetricMoveKind::Unavailable => format!(
            "{metric}: unavailable (was {})",
            fmt_snapshot_value(&change.metric, change.previous_value)
        ),
        MetricMoveKind::Relative => format!(
            "{metric}: {} → {} ({:+.1}%)",
            fmt_snapshot_value(&change.metric, change.previous_value),
            fmt_snapshot_value(&change.metric, change.current_value),
            change.relative_change_pct.unwrap_or(0.0)
        ),
        MetricMoveKind::Absolute => {
            let delta = change.delta.unwrap_or(0.0);
            let delta_text = if change.metric.ends_with("_usd") {
                let compact = fmt_compact_usd(delta);
                if delta > 0.0 {
                    format!("+{compact}")
                } else {
                    compact
                }
            } else if change.metric.starts_with("prediction_probability:") {
                format!("{delta:+.1} pp")
            } else {
                format!("{delta:+.2}")
            };
            format!(
                "{metric}: {} → {} ({delta_text})",
                fmt_snapshot_value(&change.metric, change.previous_value),
                fmt_snapshot_value(&change.metric, change.current_value),
            )
        }
    }
}

fn fmt_snapshot_value(metric: &str, value: Option<f64>) -> String {
    match value {
        Some(value) if metric.ends_with("_usd") => fmt_compact_usd(value),
        Some(value)
            if metric.ends_with("_pct")
                || metric == "net_cash_pct_mcap"
                || metric.starts_with("prediction_probability:") =>
        {
            format!("{value:.1}%")
        }
        Some(value) => format!("{value:.2}"),
        None => MISSING.to_string(),
    }
}

fn human_change_metric(metric: &str, market_titles: &BTreeMap<String, String>) -> String {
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

pub(crate) fn render_scan(rows: &[WatchlistScanRow], sort_by: &str, theme: &Theme) -> String {
    if rows.is_empty() {
        return format!(
            "{}\n\n{}\n  1. cvc watch add <SYMBOL>\n  2. cvc sync <SYMBOL>\n  3. cvc scan\n",
            theme.muted("Your watchlist is empty or has no cached rows."),
            theme.header("Get started:")
        );
    }
    let mut out = String::new();
    writeln!(out, "{}", theme.header("WATCHLIST SCAN")).unwrap();
    let sort_label = match sort_by {
        "flag_count" => "Flag count",
        "wiki_pct_desc" => "Wiki attention",
        "news_vel_desc" => "News attention",
        "short_pct_desc" => "Short volume",
        "insider_buys_desc" => "Insider buys",
        "odds_move_desc" => "Odds move",
        "analyst_buy_desc" | "analyst_buy_asc" => "Buy ratings",
        "pe_asc" => "P/E",
        "fcf_yield_desc" => "FCF yield",
        _ => sort_by,
    };
    writeln!(
        out,
        "{}\n",
        theme.muted(&format!(
            "{} · Sorted by {sort_label} · Cached data only",
            plural(rows.len(), "company", "companies")
        ))
    )
    .unwrap();
    let header_line = format!(
        "{} {}  {}  {}  {}  {}  {}  {}",
        pad_right("Symbol", 8, |s| theme.muted(s)),
        pad_left("Signals", 7, |s| theme.muted(s)),
        pad_left("Attention", 16, |s| theme.muted(s)),
        pad_left("News", 16, |s| theme.muted(s)),
        pad_left("Short", 16, |s| theme.muted(s)),
        pad_left("Insider buys", 13, |s| theme.muted(s)),
        pad_left("Buy ratings", 12, |s| theme.muted(s)),
        pad_left("P/E", 12, |s| theme.muted(s)),
    );
    writeln!(out, "{header_line}").unwrap();
    writeln!(out, "{}", theme.divider(113)).unwrap();

    for (idx, r) in rows.iter().enumerate() {
        if idx > 0 {
            writeln!(out).unwrap();
        }
        let signals_raw = r.flag_count.to_string();
        let attention_raw = fmt_opt_pctl_short(r.wiki_90d_pctl);
        let news_raw = fmt_opt_pctl_short(r.news_vel_90d_pctl);
        let short_raw = fmt_opt_pctl_short(r.finra_short_90d_pctl);
        let buys_raw = fmt_opt_compact_usd(r.insider_discretionary_buys_usd_90d);
        let buy_ratings_raw = fmt_opt_pct(r.analyst_buy_pct);
        let pe_raw = fmt_opt_f64(r.pe_ttm, 1);

        let pe_is_cheap = r
            .empirical_flags
            .iter()
            .any(|f| f == "valuation_pe_bottom_quintile_5y");
        let pe_is_rich = r
            .empirical_flags
            .iter()
            .any(|f| f == "valuation_pe_top_quintile_5y");

        let line1 = format!(
            "{} {}  {}  {}  {}  {}  {}  {}",
            pad_right(&r.symbol, 8, |s| theme.symbol(s)),
            pad_left(&signals_raw, 7, |s| {
                if r.flag_count > 0 {
                    theme.symbol(s)
                } else {
                    theme.muted(s)
                }
            }),
            pad_left(&attention_raw, 16, |s| {
                if r.wiki_status == MetricStatus::Suspect {
                    theme.warning(s)
                } else {
                    style_attention_pctl(r.wiki_90d_pctl, s, theme)
                }
            }),
            pad_left(&news_raw, 16, |s| style_attention_pctl(
                r.news_vel_90d_pctl,
                s,
                theme
            )),
            pad_left(&short_raw, 16, |s| style_short_pctl(
                r.finra_short_90d_pctl,
                s,
                theme
            )),
            pad_left(&buys_raw, 13, |s| {
                match r.insider_discretionary_buys_usd_90d {
                    Some(v) if v > 0.0 => theme.positive(s),
                    _ => theme.muted(s),
                }
            }),
            pad_left(&buy_ratings_raw, 12, |s| match r.analyst_buy_pct {
                None => theme.muted(s),
                Some(b) if b >= 80.0 => theme.warning(s),
                Some(b) if b <= 20.0 => theme.positive(s),
                _ => theme.plain_text(s),
            }),
            pad_left(&pe_raw, 12, |s| {
                if r.pe_ttm.is_none() {
                    theme.muted(s)
                } else if pe_is_cheap {
                    theme.positive(s)
                } else if pe_is_rich {
                    theme.danger(s)
                } else {
                    theme.plain_text(s)
                }
            }),
        );
        writeln!(out, "{line1}").unwrap();

        if !r.empirical_flags.is_empty() {
            let styled_flags: Vec<String> = r
                .empirical_flags
                .iter()
                .map(|f| style_flag(f, &human_flag(f), theme))
                .collect();
            let prefix = theme.detail_line(2, "");
            for flag_line in
                wrap_styled_items(&styled_flags, "; ", &prefix, "     ", theme.max_width())
            {
                writeln!(out, "{flag_line}").unwrap();
            }
        }
    }
    writeln!(
        out,
        "\n{}",
        theme.muted("Percentiles compare each company with its own 90-day history.")
    )
    .unwrap();
    writeln!(
        out,
        "{}",
        theme.muted("FINRA short-volume share is not short interest.")
    )
    .unwrap();
    out
}

pub(crate) fn render_markets(
    query: &str,
    markets: &[PredictionMarketCandidate],
    errors: &[SourceErrorRecord],
    show_urls: bool,
    theme: &Theme,
) -> String {
    let mut out = String::new();
    writeln!(
        out,
        "{}",
        theme.header(&format!("PREDICTION MARKETS — “{query}”"))
    )
    .unwrap();
    writeln!(
        out,
        "{}\n",
        theme.muted(&plural(markets.len(), "match", "matches"))
    )
    .unwrap();
    if markets.is_empty() {
        if errors.is_empty() {
            writeln!(out, "No active markets matched this search.").unwrap();
            writeln!(out, "\n{}", theme.header("How to fix:")).unwrap();
            writeln!(out, "  Try fewer words, a company name, or --venue all.").unwrap();
        } else {
            writeln!(
                out,
                "{}",
                theme.warning("No matches were returned; the search was incomplete.")
            )
            .unwrap();
            writeln!(out, "\n{}", theme.header("How to fix:")).unwrap();
            writeln!(out, "  Review the source warnings below, then retry.").unwrap();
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
        writeln!(out, "{header}").unwrap();
        writeln!(out, "{}", theme.divider(69)).unwrap();
    }
    for (i, m) in markets.iter().enumerate() {
        if i > 0 {
            writeln!(out).unwrap();
        }
        let idx_str = format!("{}.", i + 1);
        let yes_str = fmt_opt_probability(m.yes_prob);
        let vol_str = fmt_opt_compact_usd(m.volume_usd);
        let end_str = m
            .end_date
            .as_deref()
            .map(fmt_timestamp)
            .unwrap_or_else(|| MISSING.to_string());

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
        writeln!(out, "{row1}").unwrap();

        let title_w = theme.max_width().saturating_sub(5);
        let title_wrapped = wrap_plain_text(&m.title, title_w, title_w);
        for (line_idx, part) in title_wrapped.iter().enumerate() {
            if line_idx == 0 {
                writeln!(out, "{}", theme.detail_line(2, &theme.symbol(part))).unwrap();
            } else {
                writeln!(out, "     {}", theme.symbol(part)).unwrap();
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
                writeln!(out, "{sig_line}").unwrap();
            }
        }
        writeln!(
            out,
            "     {}",
            theme.muted(&format!("Contract ID: {}", m.external_id))
        )
        .unwrap();
        append_url_line(&mut out, "   ", m.url.as_deref(), show_urls, theme);
        if let Some(via) = &m.matched_query {
            writeln!(out, "     {}", theme.muted(&format!("Matched via: {via}"))).unwrap();
        }
    }
    append_source_errors(&mut out, errors, theme);
    out
}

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
            .map(fmt_timestamp)
            .unwrap_or_else(|| MISSING.to_string());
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
            .map(str::to_string)
            .unwrap_or_else(|| theme.warning("Not found yet")),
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
            .map(str::to_string)
            .unwrap_or_else(|| theme.warning("Not found yet")),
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

fn append_wiki_detail(out: &mut String, as_branch: bool, wiki_slug: Option<&str>, theme: &Theme) {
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
pub(crate) fn render_macro(r: &MacroRegimeReport, show_urls: bool) -> String {
    render_macro_with_options(r, show_urls, None, false, &Theme::plain())
}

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
        writeln!(out).unwrap();
    }
    writeln!(out, "{}", theme.header("US MACRO DASHBOARD")).unwrap();
    writeln!(
        out,
        "{}",
        theme.muted(&format!("As of {}", fmt_timestamp(&r.as_of_utc)))
    )
    .unwrap();
    append_data_status(&mut out, &[], &r.source_errors, false, theme);
    writeln!(out, "{}", theme.divider(108)).unwrap();

    // Regime & Divergence Synthesis Banner (always shown right below Data status)
    if !r.synthesis.banner_lines.is_empty()
        || !r.synthesis.extreme_flags.is_empty()
        || !r.synthesis.divergence_flags.is_empty()
    {
        writeln!(out, "\n{}", theme.header("REGIME & DIVERGENCE BANNER")).unwrap();
        append_macro_banner(&mut out, &r.synthesis.banner_lines, theme);
        if compact || section == Some(MacroSection::Flags) {
            if !r.synthesis.extreme_flags.is_empty() {
                writeln!(
                    out,
                    "\n{}",
                    theme.warning("EXTREME FLAGS (<=10th / >=90th 52w pctl)")
                )
                .unwrap();
                for flag in &r.synthesis.extreme_flags {
                    append_wrapped_bullet(&mut out, "  - ", "    ", flag, theme);
                }
            }
            if !r.synthesis.divergence_flags.is_empty() {
                writeln!(out, "\n{}", theme.warning("CROSS-SOURCE DIVERGENCES")).unwrap();
                for flag in &r.synthesis.divergence_flags {
                    append_wrapped_bullet(&mut out, "  - ", "    ", flag, theme);
                }
            }
        }
    }

    // Historical Diff block when --diff 7d|30d was requested
    if let Some(diff) = &r.historical_diff {
        writeln!(
            out,
            "\n{} · {}",
            theme.header("HISTORICAL DIFF"),
            theme.muted(&format!(
                "trailing {} (vs. ~{})",
                diff.window, diff.target_date
            ))
        )
        .unwrap();
        if diff.fred_changes.is_empty() && diff.cot_changes.is_empty() {
            writeln!(
                out,
                "  {}",
                theme.muted("No prior observations within lookback window to compare.")
            )
            .unwrap();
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
                    "persons" => fmt_signed_i64(fc.delta.round() as i64),
                    "USD bn" => format!("{} bn", fmt_signed_f64_commas(fc.delta, 1)),
                    "USD tn" => format!("{} tn", fmt_signed_f64_commas(fc.delta, 2)),
                    "bps" => format!("{} bps", fmt_signed_f64_commas(fc.delta, 1)),
                    _ => fmt_signed_f64_commas(fc.delta, 2),
                };
                let styled_delta = pad_left(&delta_str, 12, |s| {
                    style_signed_change(Some(fc.delta), s, theme)
                });
                let dates = theme.muted(&format!("({} -> {})", fc.prior_date, fc.latest_date));
                if visible_width(&fc.label) <= label_w {
                    writeln!(
                        out,
                        "  {} {} {styled_delta}  {dates}",
                        theme.muted("[FRED]"),
                        pad_right(&fc.label, label_w, |s| theme.plain_text(s)),
                    )
                    .unwrap();
                } else {
                    writeln!(out, "  {} {}", theme.muted("[FRED]"), fc.label).unwrap();
                    writeln!(
                        out,
                        "{}",
                        theme.detail_line(
                            2,
                            &format!(
                                "{}  {dates}",
                                style_signed_change(Some(fc.delta), &delta_str, theme)
                            )
                        )
                    )
                    .unwrap();
                }
            }
            for cc in &diff.cot_changes {
                let contracts = fmt_opt_signed_contracts(Some(cc.net_contracts_delta));
                let styled_contracts = pad_left(&contracts, 21, |s| {
                    style_signed_change(Some(cc.net_contracts_delta), s, theme)
                });
                let oi_note = theme.muted(&format!(
                    "({:+.1} pp OI; {} -> {})",
                    cc.net_pct_oi_delta_pp, cc.prior_date, cc.latest_date
                ));
                if visible_width(&cc.market_name) <= label_w {
                    writeln!(
                        out,
                        "  {} {} {styled_contracts} {oi_note}",
                        theme.muted("[COT] "),
                        pad_right(&cc.market_name, label_w, |s| theme.plain_text(s)),
                    )
                    .unwrap();
                } else {
                    writeln!(out, "  {} {}", theme.muted("[COT] "), cc.market_name).unwrap();
                    writeln!(
                        out,
                        "{}",
                        theme.detail_line(2, &format!("{styled_contracts} {oi_note}"))
                    )
                    .unwrap();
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
        writeln!(out, "\n{}", theme.header("PREDICTION MARKETS")).unwrap();
        if !r.implied_fed_path.is_empty() {
            writeln!(out, "  {}", theme.symbol("Implied Fed Path (normalized)")).unwrap();
            for m in &r.implied_fed_path {
                let cut_s = format!("{:.1}%", m.cut_prob_pct);
                let hold_s = format!("{:.1}%", m.hold_prob_pct);
                let hike_s = format!("{:.1}%", m.hike_prob_pct);
                writeln!(
                    out,
                    "    {}   Cut {} · Hold {} · Hike {} ({})",
                    theme.symbol(&m.meeting),
                    style_fed_prob(m.cut_prob_pct, &cut_s, theme),
                    style_fed_prob(m.hold_prob_pct, &hold_s, theme),
                    style_fed_prob(m.hike_prob_pct, &hike_s, theme),
                    theme.muted(&plural(m.contract_count, "contract", "contracts"))
                )
                .unwrap();
            }
        }
        if !r.cross_venue_markets.is_empty() {
            for (category, _) in MACRO_MARKET_CATEGORIES {
                let markets: Vec<_> = r
                    .cross_venue_markets
                    .iter()
                    .filter(|m| m.category == *category)
                    .collect();
                if markets.is_empty() {
                    continue;
                }
                writeln!(out, "\n  {}", theme.symbol(category)).unwrap();
                for m in markets {
                    append_wrapped_text(
                        &mut out,
                        "    ",
                        "    ",
                        &sanitize_market_title(&m.title),
                        theme,
                        |s| theme.symbol(s),
                    );
                    let detail = if let Some(spread) = m.spread_pp {
                        let spread_s = format!("{spread:+.1} pp");
                        let spread_styled = if spread >= 5.0 {
                            theme.warning(&spread_s)
                        } else {
                            theme.muted(&spread_s)
                        };
                        format!(
                            "Consensus YES {} · venue spread {spread_styled} · Polymarket {:.1}% / Kalshi {:.1}% · volume {}",
                            theme.symbol(&format!("{:.1}%", m.consensus_prob_pct)),
                            m.polymarket_prob_pct.unwrap_or(0.0),
                            m.kalshi_prob_pct.unwrap_or(0.0),
                            fmt_opt_compact_usd(m.total_volume_usd)
                        )
                    } else {
                        let venues = m
                            .venues
                            .iter()
                            .map(|v| human_venue(v))
                            .collect::<Vec<_>>()
                            .join("/");
                        format!(
                            "{} · YES {} · volume {}",
                            theme.muted(&venues),
                            theme.symbol(&format!("{:.1}%", m.consensus_prob_pct)),
                            fmt_opt_compact_usd(m.total_volume_usd)
                        )
                    };
                    writeln!(out, "{}", theme.detail_line(4, &detail)).unwrap();
                    for url in &m.urls {
                        append_url_line(&mut out, "      ", Some(url.as_str()), show_urls, theme);
                    }
                }
            }
        } else if r.polymarket_macro.is_empty() && r.kalshi_macro.is_empty() {
            writeln!(
                out,
                "  {}",
                theme.muted("Not available — no macro markets returned.")
            )
            .unwrap();
        } else {
            for (category, _) in MACRO_MARKET_CATEGORIES {
                let mut markets: Vec<_> = r
                    .polymarket_macro
                    .iter()
                    .chain(&r.kalshi_macro)
                    .filter(|m| m.matched_query.as_deref() == Some(*category))
                    .collect();
                markets.sort_by(|a, b| {
                    b.volume_usd
                        .unwrap_or(0.0)
                        .total_cmp(&a.volume_usd.unwrap_or(0.0))
                });
                if markets.is_empty() {
                    continue;
                }
                writeln!(out, "\n  {}", theme.symbol(category)).unwrap();
                for m in markets {
                    append_wrapped_text(
                        &mut out,
                        "    ",
                        "    ",
                        &sanitize_market_title(&m.title),
                        theme,
                        |s| theme.symbol(s),
                    );
                    let detail = format!(
                        "{} · YES {} · volume {}",
                        theme.muted(human_venue(&m.venue)),
                        theme.symbol(&fmt_opt_probability(m.yes_prob)),
                        fmt_opt_compact_usd(m.volume_usd)
                    );
                    writeln!(out, "{}", theme.detail_line(4, &detail)).unwrap();
                    append_url_line(&mut out, "      ", m.url.as_deref(), show_urls, theme);
                }
            }
        }
    }

    if show_cot {
        if r.cftc_macro_cot.is_empty() {
            writeln!(
                out,
                "\n{}",
                theme.header("FUTURES POSITIONING · CFTC COT (Legacy + TFF / Disaggregated)")
            )
            .unwrap();
            writeln!(
                out,
                "  {}",
                theme.muted("Not available — no cached CFTC reports.")
            )
            .unwrap();
        } else {
            // Hoist shared metadata: when every contract shares one report date
            // and OK status with no caveats, say it once in the header instead
            // of repeating `Report date: … · OK` under every row.
            let first = &r.cftc_macro_cot[0];
            let uniform = r
                .cftc_macro_cot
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
            writeln!(
                out,
                "\n{}{}",
                theme.header("FUTURES POSITIONING · CFTC COT (Legacy + TFF / Disaggregated)"),
                theme.muted(&header_meta)
            )
            .unwrap();
            let market_w = r
                .cftc_macro_cot
                .iter()
                .map(|c| visible_width(&fmt_cot_market_name(&c.market_name)))
                .max()
                .unwrap_or(20)
                .clamp(18, 24);
            let header = format!(
                "  {}  {}  {}  {}  {}  {}",
                pad_right("Market", market_w, |s| theme.muted(s)),
                pad_left("Net contracts", 13, |s| theme.muted(s)),
                pad_left("% OI", 7, |s| theme.muted(s)),
                pad_left("4w change", 12, |s| theme.muted(s)),
                pad_left("52w percentile", 17, |s| theme.muted(s)),
                pad_right("Code", 6, |s| theme.muted(s)),
            );
            let table_w = 2 + market_w + 2 + 13 + 2 + 7 + 2 + 12 + 2 + 17 + 2 + 6;
            writeln!(out, "{header}").unwrap();
            writeln!(out, "  {}", theme.divider(table_w.saturating_sub(2))).unwrap();

            for c in &r.cftc_macro_cot {
                let market = fmt_cot_market_name(&c.market_name);
                let net_str = c
                    .noncomm_net_contracts
                    .map(|v| fmt_signed_f64_commas(v, 0))
                    .unwrap_or_else(|| MISSING.to_string());
                let oi_str = fmt_opt_signed_pct(c.noncomm_net_pct_oi);
                let chg_str = c
                    .noncomm_net_4w_change_contracts
                    .map(|v| fmt_signed_f64_commas(v, 0))
                    .unwrap_or_else(|| MISSING.to_string());
                let pctl_str = fmt_pctl_bar(c.percentile_52w);

                let market_fit = visible_width(&market) <= market_w;
                let market_cell = if market_fit {
                    pad_right(&market, market_w, |s| theme.symbol(s))
                } else {
                    pad_right("", market_w, |s| theme.plain_text(s))
                };
                let row1 = format!(
                    "  {}  {}  {}  {}  {}  {}",
                    market_cell,
                    pad_left(&net_str, 13, |s| style_missing_or_plain(
                        s,
                        c.noncomm_net_contracts.is_none(),
                        theme
                    )),
                    pad_left(&oi_str, 7, |s| style_signed_change(
                        c.noncomm_net_pct_oi,
                        s,
                        theme
                    )),
                    pad_left(&chg_str, 12, |s| style_signed_change(
                        c.noncomm_net_4w_change_contracts,
                        s,
                        theme
                    )),
                    pad_left(&pctl_str, 17, |s| style_macro_pctl(
                        c.percentile_52w,
                        s,
                        theme
                    )),
                    pad_right(&c.contract_code, 6, |s| theme.muted(s)),
                );
                writeln!(out, "{row1}").unwrap();
                if !market_fit {
                    writeln!(out, "{}", theme.detail_line(2, &theme.symbol(&market))).unwrap();
                }

                if let (Some(fast_lbl), Some(slow_lbl), Some(fast_pct), Some(slow_pct)) = (
                    c.fast_money_label.as_deref(),
                    c.slow_money_label.as_deref(),
                    c.fast_money_net_pct_oi,
                    c.slow_money_net_pct_oi,
                ) {
                    let div_note = c
                        .fast_vs_slow_divergence_pp
                        .map(|d| {
                            let note = format!("{d:+.1} pp");
                            if d.abs() >= 25.0 {
                                format!(" · {}", theme.warning(&note))
                            } else {
                                format!(" · {note}")
                            }
                        })
                        .unwrap_or_default();
                    let split_text = format!(
                        "Split: {fast_lbl} {fast_pct:+.1}% OI vs. {slow_lbl} {slow_pct:+.1}% OI{div_note}"
                    );
                    writeln!(out, "{}", theme.detail_line(2, &split_text)).unwrap();
                }
                if (!uniform || c.as_of != first.as_of || c.status != MetricStatus::Ok)
                    && let Some(date) = &c.as_of
                {
                    writeln!(
                        out,
                        "     {}",
                        theme.muted(&format!(
                            "Report date: {} · {}",
                            fmt_timestamp(date),
                            metric_status(c.status)
                        ))
                    )
                    .unwrap();
                }
                append_reason(&mut out, c.reason.as_deref(), theme);
            }
        }
    }

    if show_fred {
        writeln!(
            out,
            "\n{}",
            theme.header("MACRO INDICATORS (FRED + DERIVED)")
        )
        .unwrap();
        if r.fred_macro.is_empty() && r.treasury_daily.is_empty() {
            writeln!(
                out,
                "  {}",
                theme.muted("Not available — no FRED observations.")
            )
            .unwrap();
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
                    writeln!(out, "\n  {}", theme.symbol(category)).unwrap();
                }
                append_fred_series_row(&mut out, series, ind_w, theme);
                if series.series_id == "DERIVED_NET_LIQUIDITY"
                    && let Some(c13) = series.change_13w
                {
                    let c13_str = format!("{} USD bn", fmt_signed_f64_commas(c13, 1));
                    writeln!(
                        out,
                        "{}",
                        theme.detail_line(
                            4,
                            &format!(
                                "{} {}",
                                theme.muted("13w Net Liquidity change:"),
                                style_signed_change(Some(c13), &c13_str, theme)
                            )
                        )
                    )
                    .unwrap();
                }
            }
            if !r.treasury_daily.is_empty() {
                writeln!(
                    out,
                    "\n  {}",
                    theme.symbol("Liquidity — daily (Fiscal Data)")
                )
                .unwrap();
                for series in &r.treasury_daily {
                    append_fred_series_row(&mut out, series, ind_w, theme);
                }
            }
        }
    }

    if show_news {
        writeln!(out, "\n{}", theme.header("MACRO HEADLINES")).unwrap();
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
                append_kv_wrapped(&mut out, "Narrative surges (3d)", &tags, 21, theme);
                wrote_velocity_context = true;
            } else if let Some(reason) = &nv.reason {
                writeln!(
                    out,
                    "  {}",
                    theme.muted(&format!("Velocity note: {}", capitalize_first(reason)))
                )
                .unwrap();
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
            writeln!(out, "  {}", theme.muted(MISSING)).unwrap();
        }
    }

    if section != Some(MacroSection::Flags) {
        append_catalysts_footer(&mut out, &r.upcoming_catalysts, theme);
    }
    append_source_errors(&mut out, &r.source_errors, theme);
    if !r.optional_enhancers_inactive.is_empty() {
        writeln!(
            out,
            "\n{}",
            theme.warning("OPTIONAL SOURCES NOT CONFIGURED")
        )
        .unwrap();
        for source in &r.optional_enhancers_inactive {
            append_wrapped_text(
                &mut out,
                "  - ",
                "    ",
                &capitalize_first(source),
                theme,
                |s| theme.plain_text(s),
            );
        }
    }
    out
}

fn append_fred_table_header<'a>(
    out: &mut String,
    series: impl Iterator<Item = &'a FredSeriesSummary>,
    theme: &Theme,
) -> usize {
    const FRED_FIXED_COLS: usize = 2 + 2 + 11 + 2 + 11 + 2 + 14 + 2 + 17;
    let max_ind_w = theme.max_width().saturating_sub(FRED_FIXED_COLS);
    let ind_w = series
        .map(|s| visible_width(&format!("{} ({})", s.label, s.unit)))
        .filter(|&w| w <= max_ind_w)
        .max()
        .unwrap_or(42)
        .clamp(max_ind_w.min(42), max_ind_w);
    let table_w = FRED_FIXED_COLS + ind_w;
    let header = format!(
        "  {}  {}  {}  {}  {}",
        pad_right("Indicator", ind_w, |s| theme.muted(s)),
        pad_left("Latest", 11, |s| theme.muted(s)),
        pad_left("As of", 11, |s| theme.muted(s)),
        pad_left("4w change", 14, |s| theme.muted(s)),
        pad_left("52w percentile", 17, |s| theme.muted(s)),
    );
    writeln!(out, "{header}").unwrap();
    writeln!(out, "  {}", theme.divider(table_w.saturating_sub(2))).unwrap();
    ind_w
}

fn append_fred_series_row(
    out: &mut String,
    series: &FredSeriesSummary,
    ind_w: usize,
    theme: &Theme,
) {
    let label = format!("{} ({})", series.label, series.unit);
    let latest = format_fred_latest(series);
    let change = format_fred_change(series);
    let pctl = fmt_pctl_bar(series.percentile_52w);

    if visible_width(&label) <= ind_w {
        writeln!(
            out,
            "  {}  {}  {}  {}  {}",
            pad_right(&label, ind_w, |s| theme.plain_text(s)),
            pad_left(&latest, 11, |s| theme.plain_text(s)),
            pad_left(&series.observation_date, 11, |s| theme.muted(s)),
            pad_left(&change, 14, |s| style_signed_change(
                series.change_4w,
                s,
                theme
            )),
            pad_left(&pctl, 17, |s| style_macro_pctl(
                series.percentile_52w,
                s,
                theme
            )),
        )
        .unwrap();
    } else {
        append_wrapped_text(out, "  ", "  ", &label, theme, |s| theme.symbol(s));
        let line = format!(
            "Latest {} · {} · 4w {} · {}",
            latest,
            theme.muted(&series.observation_date),
            style_signed_change(series.change_4w, &change, theme),
            style_macro_pctl(series.percentile_52w, &pctl, theme)
        );
        writeln!(out, "{}", theme.detail_line(2, &line)).unwrap();
    }
}

fn append_catalysts_footer(
    out: &mut String,
    catalysts: &[crate::stats::MacroCatalystDate],
    theme: &Theme,
) {
    if catalysts.is_empty() {
        return;
    }
    writeln!(out, "\n{}", theme.header("UPCOMING MACRO CATALYSTS")).unwrap();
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
        let est = if c.source == "estimated_schedule" {
            " (estimated)"
        } else {
            ""
        };
        let day = if c.days_away == 1 { "day" } else { "days" };
        let row = format!(
            "  {}{} {:>4} {day}{est}",
            pad_right(&c.event, event_w, |s| theme.plain_text(s)),
            fmt_timestamp(&c.date),
            c.days_away,
        );
        if c.days_away <= 7 {
            writeln!(out, "{}", theme.warning(&row)).unwrap();
        } else {
            writeln!(out, "{row}").unwrap();
        }
    }
}

/// Renders `Key: value` banner strings as an aligned fixed-width KV block
/// (matching KEY SIGNALS in `cvc analyze`) with clean hanging wraps, so no
/// line reads as a ragged bullet with a double colon.
fn append_macro_banner(out: &mut String, lines: &[String], theme: &Theme) {
    let key_w = lines
        .iter()
        .map(|l| l.split_once(": ").map_or(0, |(k, _)| visible_width(k)))
        .max()
        .unwrap_or(10)
        .clamp(8, 22);
    for line in lines {
        let (key, value) = line.split_once(": ").unwrap_or(("", line.as_str()));
        append_kv_wrapped(out, key, value, key_w, theme);
    }
}

/// One aligned `key  value` row at indent 2, values hanging-wrapped.
fn append_kv_wrapped(out: &mut String, key: &str, value: &str, key_w: usize, theme: &Theme) {
    let indent = 2 + key_w + 2;
    let first_w = theme.max_width().saturating_sub(indent);
    for (idx, part) in wrap_plain_text(value, first_w, first_w).iter().enumerate() {
        if idx == 0 {
            let padded = pad_right(key, key_w, |s| theme.muted(s));
            writeln!(out, "  {padded}  {}", theme.plain_text(part)).unwrap();
        } else {
            writeln!(
                out,
                "{:indent$}{}",
                "",
                theme.plain_text(part),
                indent = indent
            )
            .unwrap();
        }
    }
}

pub(crate) fn render_sync(r: &SyncStatusReport, theme: &Theme) -> String {
    if r.tracked_tickers == 0 && r.synced_symbols.is_empty() {
        let mut out = format!(
            "{}\n{}\n",
            theme.warning("Your watchlist is empty; no companies were processed."),
            theme.muted("Market-wide snapshots were attempted.")
        );
        if !r.source_errors.is_empty() {
            out.push('\n');
            out.push_str(&theme.warning(
                "Some market-wide updates failed. Available cached values were retained.",
            ));
            out.push('\n');
            append_source_errors(&mut out, &r.source_errors, theme);
        }
        writeln!(out, "\n{}", theme.header("Get started:")).unwrap();
        writeln!(out, "  1. cvc watch add <SYMBOL>").unwrap();
        writeln!(out, "  2. cvc sync <SYMBOL>").unwrap();
        writeln!(out, "  3. cvc scan").unwrap();
        return out;
    }
    let mut out = String::new();
    if r.source_errors.is_empty() {
        writeln!(out, "{}", theme.positive("WATCHLIST UPDATE — COMPLETE")).unwrap();
    } else {
        writeln!(
            out,
            "{}",
            theme.warning("WATCHLIST UPDATE — COMPLETED WITH WARNINGS")
        )
        .unwrap();
    }
    writeln!(out, "{}\n", theme.divider(48)).unwrap();

    kv_line(
        &mut out,
        "  ",
        22,
        "Companies processed",
        &theme.symbol(&r.synced_symbols.len().to_string()),
        theme,
    );
    if !r.synced_symbols.is_empty() {
        let joined = r.synced_symbols.join(", ");
        writeln!(
            out,
            "{}",
            format_wrapped_detail(theme, 2, &joined, theme.max_width())
        )
        .unwrap();
    }
    let warn_count = r.source_errors.len();
    let warn_str = warn_count.to_string();
    kv_line(
        &mut out,
        "  ",
        22,
        "Source warnings",
        &if warn_count == 0 {
            theme.positive(&warn_str)
        } else {
            theme.warning(&warn_str)
        },
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        22,
        "Active cache entries",
        &format!("{} of {}", r.cache_entries_active, r.cache_entries_total),
        theme,
    );
    if r.source_errors.is_empty() {
        writeln!(
            out,
            "\n{}",
            theme.muted("No source warnings were reported.")
        )
        .unwrap();
    } else {
        writeln!(
            out,
            "\n{}",
            theme.muted("Available cached values were retained.")
        )
        .unwrap();
        append_source_errors(&mut out, &r.source_errors, theme);
    }
    out
}

pub(crate) fn render_status(r: &SyncStatusReport, db_path: &Path, theme: &Theme) -> String {
    let mut out = String::new();
    let finnhub = r.active_optional_sources.contains(&"finnhub");
    let fred = r.active_optional_sources.contains(&"fred");
    writeln!(out, "{}", theme.header("LOCAL DATA")).unwrap();
    kv_line(
        &mut out,
        "  ",
        22,
        "Database",
        &db_path.display().to_string(),
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        22,
        "Watchlist",
        &plural(r.tracked_tickers, "company", "companies"),
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        22,
        "Cache",
        &format!(
            "{} active entries, {} expired",
            r.cache_entries_active,
            r.cache_entries_total - r.cache_entries_active
        ),
        theme,
    );
    writeln!(
        out,
        "\n{} {}",
        theme.header("DATA SOURCES"),
        theme.muted("· offline status; no source checks performed")
    )
    .unwrap();
    kv_line(
        &mut out,
        "  ",
        22,
        "SEC / Wikipedia",
        &theme.positive("Available"),
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        22,
        "Finnhub",
        &if finnhub {
            theme.positive("Configured")
        } else {
            theme.warning("Not configured")
        },
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        22,
        "FRED",
        &if fred {
            theme.positive("Configured")
        } else {
            theme.warning("Not configured")
        },
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        22,
        "Seeking Alpha",
        &theme.positive("Available"),
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        22,
        "SEC identity",
        &if r.has_custom_sec_user_agent {
            theme.positive("Custom contact configured")
        } else {
            theme.muted("Using default contact")
        },
        theme,
    );
    kv_line(
        &mut out,
        "  ",
        22,
        "Wikipedia identity",
        &if r.has_custom_wiki_user_agent {
            theme.positive("Custom contact configured")
        } else {
            theme.muted("Using default contact")
        },
        theme,
    );
    if !finnhub || !fred {
        writeln!(out, "\n{}", theme.warning("LIMITED DATA")).unwrap();
        if !finnhub {
            writeln!(
                out,
                "  Finnhub: Quotes, valuation, analyst, earnings, and company-news sections are limited."
            )
            .unwrap();
        }
        if !fred {
            writeln!(
                out,
                "  FRED: Macro rates, credit, inflation, labor, and liquidity series are unavailable."
            )
            .unwrap();
        }
        let env_path = db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.join(".env").display().to_string().replace('\\', "/"))
            .unwrap_or_else(|| "~/.crowd-vs-cash/.env".to_string());
        writeln!(out, "\n{}", theme.header("How to fix:")).unwrap();
        if !finnhub {
            writeln!(
                out,
                "  Add FINNHUB_API_KEY to {env_path}, then run cvc sync."
            )
            .unwrap();
        }
        if !fred {
            writeln!(out, "  Add FRED_API_KEY to {env_path}, then run cvc macro.").unwrap();
        }
    }
    append_source_errors(&mut out, &r.source_errors, theme);
    out
}

fn human_venue(venue: &str) -> &str {
    let trimmed = venue.trim();
    if trimmed.eq_ignore_ascii_case("polymarket") {
        "Polymarket"
    } else if trimmed.eq_ignore_ascii_case("kalshi") {
        "Kalshi"
    } else {
        venue
    }
}

fn render_prediction_markets(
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
            writeln!(
                out,
                "    {} · {} · YES {} · 7d {}",
                theme.muted(human_venue(json_str(tbl.cell(row, "venue")))),
                human_flag(json_str(tbl.cell(row, "relation"))),
                theme.symbol(&fmt_opt_pct(json_f64(tbl.cell(row, "yes_prob_pct")))),
                style_signed_change(delta, &delta_str, theme)
            )
            .unwrap();
            writeln!(
                out,
                "    {}",
                theme.muted(&format!(
                    "Contract ID: {}",
                    json_str(tbl.cell(row, "external_id"))
                ))
            )
            .unwrap();
            append_url_line(
                out,
                "    ",
                tbl.cell(row, "url").and_then(Value::as_str),
                show_urls,
                theme,
            );
        }
    } else {
        writeln!(out, "  {}", theme.muted("No linked contracts.")).unwrap();
        if let Some(reason) = pm.reason.as_deref()
            && !reason.starts_with("no prediction markets linked")
        {
            append_reason(out, Some(reason), theme);
        }
    }
}

fn render_filings_and_headlines(
    out: &mut String,
    recent_filings: &RecentFilingsStats,
    headlines: &CompactTable,
    show_urls: bool,
    theme: &Theme,
) {
    if let Some(tbl) = &recent_filings.items {
        writeln!(out, "\n{}", theme.header("RECENT SEC FILINGS")).unwrap();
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
                writeln!(out, "  - {} {first}", theme.muted(&date)).unwrap();
                for cont in rest {
                    writeln!(out, "    {cont}").unwrap();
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
            writeln!(out, "\n{}", theme.header("HEADLINES")).unwrap();
            out.push_str(&section);
        }
    }
}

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

fn human_filing_summary(summary: &str) -> String {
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

fn attention_signal(w: &WikiStats, theme: &Theme) -> String {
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

fn positioning_signal(f: &FinraShortStats, theme: &Theme) -> String {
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

fn insider_signal(d: &TickerDossier, theme: &Theme) -> String {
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

fn valuation_signal(v: &ValuationStats, theme: &Theme) -> String {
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
    reason
        .map(human_reason)
        .unwrap_or_else(|| "Not available".to_string())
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
    value
        .map(|v| fmt_f64(v, decimals))
        .unwrap_or_else(|| MISSING.to_string())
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
    value.map(fmt_i64).unwrap_or_else(|| MISSING.to_string())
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
        .map(|v| fmt_i64(v.round() as i64))
        .unwrap_or_else(|| MISSING.to_string())
}

fn fmt_opt_pct(value: Option<f64>) -> String {
    value.map(fmt_pct).unwrap_or_else(|| MISSING.to_string())
}

fn fmt_pct(value: f64) -> String {
    if value.is_finite() {
        format!("{:.1}%", value)
    } else {
        MISSING.to_string()
    }
}

fn fmt_opt_signed_pct(value: Option<f64>) -> String {
    value
        .filter(|v| v.is_finite())
        .map(|v| format!("{v:+.1}%"))
        .unwrap_or_else(|| MISSING.to_string())
}

fn fmt_opt_pp(value: Option<f64>) -> String {
    value
        .filter(|v| v.is_finite())
        .map(|v| format!("{v:+.1} pp"))
        .unwrap_or_else(|| MISSING.to_string())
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

fn format_fred_latest(series: &FredSeriesSummary) -> String {
    match series.unit.as_str() {
        "persons" => fmt_i64(series.latest_value.round() as i64),
        "USD bn" => fmt_f64_commas(series.latest_value, 1),
        "USD tn" => fmt_f64_commas(series.latest_value, 2),
        "bps" => format!("{:.1}", series.latest_value),
        _ => format!("{:.2}", series.latest_value),
    }
}

fn format_fred_change(series: &FredSeriesSummary) -> String {
    let Some(value) = series.change_4w.filter(|value| value.is_finite()) else {
        return MISSING.to_string();
    };
    match series.unit.as_str() {
        "%" | "pp" => format!("{} pp", fmt_signed_f64_commas(value, 2)),
        "persons" => fmt_signed_i64(value.round() as i64),
        "USD bn" => fmt_signed_f64_commas(value, 1),
        "USD tn" => fmt_signed_f64_commas(value, 2),
        "bps" => format!("{} bps", fmt_signed_f64_commas(value, 1)),
        _ => fmt_signed_f64_commas(value, 2),
    }
}

fn fmt_opt_probability(value: Option<f64>) -> String {
    value
        .filter(|v| v.is_finite())
        .map(|v| format!("{:.1}%", v * 100.0))
        .unwrap_or_else(|| MISSING.to_string())
}

fn fmt_opt_pctl_short(value: Option<f64>) -> String {
    value.map(fmt_pctl).unwrap_or_else(|| MISSING.to_string())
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
    value.map(fmt_ratio).unwrap_or_else(|| MISSING.to_string())
}

fn fmt_ratio(value: f64) -> String {
    if value.is_finite() {
        format!("{value:.2}x")
    } else {
        MISSING.to_string()
    }
}

fn fmt_opt_usd(value: Option<f64>) -> String {
    value
        .filter(|v| v.is_finite())
        .map(|v| {
            if v < 0.0 {
                format!("-${:.2}", v.abs())
            } else {
                format!("${v:.2}")
            }
        })
        .unwrap_or_else(|| MISSING.to_string())
}

fn fmt_opt_signed_usd(value: Option<f64>) -> String {
    value
        .filter(|v| v.is_finite())
        .map(|v| {
            if v < 0.0 {
                format!("-${:.2}", v.abs())
            } else {
                format!("+${v:.2}")
            }
        })
        .unwrap_or_else(|| MISSING.to_string())
}

fn fmt_opt_compact_usd(value: Option<f64>) -> String {
    value
        .map(fmt_compact_usd)
        .unwrap_or_else(|| MISSING.to_string())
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
    value
        .filter(|v| v.is_finite())
        .map(|v| format!("{} contracts", fmt_signed_i64(v.round() as i64)))
        .unwrap_or_else(|| MISSING.to_string())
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
    DateTime::<Utc>::from_timestamp(timestamp, 0)
        .map(|v| v.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_else(|| MISSING.to_string())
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

    fn status_report() -> SyncStatusReport {
        SyncStatusReport {
            db_path: "test.db".to_string(),
            tracked_tickers: 1,
            synced_symbols: vec!["NVDA".to_string()],
            cache_entries_total: 12,
            cache_entries_active: 10,
            has_custom_sec_user_agent: false,
            has_custom_wiki_user_agent: false,
            active_optional_sources: vec![],
            quota_ledger: vec![],
            source_errors: vec![],
        }
    }

    #[test]
    fn partial_sync_is_not_reported_as_success() {
        let mut report = status_report();
        report.source_errors.push(SourceErrorRecord::new(
            "finnhub_quote",
            "HTTP 429 for url (https://secret.example/query?key=secret)",
        ));
        let output = render_sync(&report, &Theme::plain());
        assert!(output.contains("COMPLETED WITH WARNINGS"));
        assert!(!output.contains("WATCHLIST UPDATE — COMPLETE\n"));
        assert!(output.contains("Rate limit reached"));
        assert!(output.contains("cached data is unchanged"));
        assert!(!output.contains("Next:"));
        assert!(!output.contains("Inspect a company:"));
        assert!(!output.contains("secret.example"));
    }

    #[test]
    fn empty_sync_and_status_have_clear_next_steps() {
        let mut report = status_report();
        report.tracked_tickers = 0;
        report.synced_symbols.clear();
        let sync = render_sync(&report, &Theme::plain());
        assert!(sync.contains("watchlist is empty"));
        assert!(sync.contains("cvc watch add <SYMBOL>"));
        assert!(!sync.contains("COMPLETE"));

        let status = render_status(&report, Path::new("test.db"), &Theme::plain());
        assert!(status.contains("offline status; no source checks performed"));
        assert!(status.contains("Finnhub             Not configured"));
        assert!(status.contains("FRED                Not configured"));
        assert!(status.contains("How to fix:"));
        assert!(status.contains("FINNHUB_API_KEY"));
        assert!(status.contains("FRED_API_KEY"));
        assert!(!status.contains("Next:"));
        assert!(!status.contains("Raw data:"));
    }

    #[test]
    fn empty_sync_still_reports_market_wide_source_failures() {
        let mut report = status_report();
        report.tracked_tickers = 0;
        report.synced_symbols.clear();
        report.source_errors.push(SourceErrorRecord::new(
            "apewisdom",
            "HTTP 500 for url (https://secret.example/query?key=secret)",
        ));
        let output = render_sync(&report, &Theme::plain());
        assert!(output.contains("Market-wide snapshots were attempted"));
        assert!(output.contains("Some market-wide updates failed"));
        assert!(output.contains("ApeWisdom: Refresh failed"));
        assert!(!output.contains("secret.example"));
    }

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

    #[test]
    fn scan_missing_attention_renders_em_dash() {
        assert_eq!(fmt_opt_pctl_short(None), "—");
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
        };
        let mut out = String::new();
        render_fundamental_context(&mut out, &fc, &Theme::plain());
        assert!(
            out.contains("AR / inv vs rev     AR +12.4 pp · inv +15.2 pp"),
            "flags are never orphaned: {out}"
        );
    }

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
                },
                MetricMove {
                    metric: "attention_z_score".into(),
                    kind: MetricMoveKind::Absolute,
                    previous_value: Some(1.0),
                    current_value: Some(2.0),
                    delta: Some(1.0),
                    relative_change_pct: None,
                },
                MetricMove {
                    metric: "net_cash_pct_mcap".into(),
                    kind: MetricMoveKind::Relative,
                    previous_value: Some(12.5),
                    current_value: Some(15.0),
                    delta: Some(2.5),
                    relative_change_pct: Some(20.0),
                },
                MetricMove {
                    metric: "insider_net_30d_usd".into(),
                    kind: MetricMoveKind::Absolute,
                    previous_value: Some(0.0),
                    current_value: Some(5_000_000.0),
                    delta: Some(5_000_000.0),
                    relative_change_pct: None,
                },
                MetricMove {
                    metric: "prediction_probability:kalshi:KX1".into(),
                    kind: MetricMoveKind::Absolute,
                    previous_value: Some(50.0),
                    current_value: Some(58.0),
                    delta: Some(8.0),
                    relative_change_pct: None,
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
    fn empty_watchlist_has_next_steps() {
        let output = render_watchlist(&[], &Theme::plain());
        assert!(output.contains("Your watchlist is empty"));
        assert!(output.contains("cvc watch add <SYMBOL>"));
    }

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
    fn macro_dashboard_toggles_prediction_market_urls() {
        let report = MacroRegimeReport {
            as_of_utc: "2026-12-06T12:00:00Z".into(),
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
    fn macro_dashboard_formats_bars_signed_deltas_compact_and_diff() {
        use crate::stats::{
            CftcCotStats, CopperGoldMetric, CrossVenueMacroMarket, ImpliedFedMeetingPath,
            MacroCatalystDate, MacroHistoricalDiff, MacroRegimeSynthesis, MacroSeriesDiff,
        };

        let report = MacroRegimeReport {
            as_of_utc: "2026-12-06T12:00:00Z".into(),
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
            implied_fed_path: vec![ImpliedFedMeetingPath {
                meeting: "Jun 2026".into(),
                cut_prob_pct: 65.0,
                hold_prob_pct: 30.0,
                hike_prob_pct: 5.0,
                contract_count: 3,
                venues: vec!["polymarket".into()],
            }],
            cross_venue_markets: vec![CrossVenueMacroMarket {
                category: "Recession".into(),
                title: "US Recession in 2026?".into(),
                consensus_prob_pct: 32.0,
                spread_pp: Some(4.5),
                polymarket_prob_pct: Some(34.0),
                kalshi_prob_pct: Some(29.5),
                total_volume_usd: Some(500_000.0),
                end_date: None,
                venues: vec!["polymarket".into(), "kalshi".into()],
                urls: vec![],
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
        assert!(full.contains("Jun 2026   Cut 65.0% · Hold 30.0% · Hike 5.0% (3 contracts)"));
        assert!(full.contains("+4.5 pp"));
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
    fn format_headlines_standardizes_mixed_feeds_stacked_tags_suffixes_and_dates() {
        let items = [
            HeadlineInput {
                date: Some("2026-12-06T23:30:00Z"),
                source: Some("yahoo"),
                title: "  Nvidia\tshares\nrally on “Blackwell” demand  ",
                url: Some("https://finance.yahoo.com/news/nvda-rally?utm_source=test"),
            },
            HeadlineInput {
                date: Some("Thu, 03 Dec 2026 16:00:00 -0500"),
                source: Some("seeking_alpha"),
                title: "Nvidia: AI Data Center Margin Outlook - Seeking Alpha",
                url: Some("https://seekingalpha.com/article/4700001-nvidia-outlook"),
            },
            HeadlineInput {
                date: Some("2026-12-05"),
                source: Some("finnhub"),
                title: "[finnhub] [Yahoo] Hyperscalers lift 2027 capex guidance",
                url: Some("https://finnhub.io/news/1"),
            },
            HeadlineInput {
                date: Some("2026-12-04T02:00:00+05:00"),
                source: Some("google_news"),
                title: "Fed officials signal patience on rate cuts — Reuters",
                url: Some("https://news.google.com/rss/articles/fed-1"),
            },
            HeadlineInput {
                date: Some("2026-12-02"),
                source: Some("finnhub"),
                title: "[SeekingAlpha] Chipmakers extend gains after export update",
                url: Some("https://finnhub.io/news/2"),
            },
            HeadlineInput {
                date: None,
                source: Some("finnhub"),
                title: "Unattributed wire flash without publisher tag",
                url: None,
            },
            HeadlineInput {
                date: Some("unknown"),
                source: Some("google_news"),
                title: "Macro recap without trailing outlet",
                url: None,
            },
            HeadlineInput {
                date: Some("2026-12-06"),
                source: Some("seeking_alpha"),
                title: "Nvidia - Still A Strong Buy For 2027",
                url: Some("https://seekingalpha.com/article/4700002-nvidia-buy"),
            },
        ];

        let formatted = format_headlines(&items);
        let lines: Vec<&str> = formatted.iter().map(|h| h.line.as_str()).collect();
        assert_eq!(
            lines,
            vec![
                "[H01] 2026-12-06 [Yahoo] Nvidia shares rally on \"Blackwell\" demand",
                "[H02] 2026-12-03 [Seeking Alpha] Nvidia: AI Data Center Margin Outlook",
                "[H03] 2026-12-05 [Yahoo] Hyperscalers lift 2027 capex guidance",
                "[H04] 2026-12-03 [Reuters] Fed officials signal patience on rate cuts",
                "[H05] 2026-12-02 [Seeking Alpha] Chipmakers extend gains after export update",
                "[H06] unknown-date [Finnhub] Unattributed wire flash without publisher tag",
                "[H07] unknown-date [Google News] Macro recap without trailing outlet",
                "[H08] 2026-12-06 [Seeking Alpha] Nvidia - Still A Strong Buy For 2027",
            ]
        );
        for h in &formatted {
            assert!(!h.line.contains("[finnhub]"));
            assert!(!h.line.contains("[google_news]"));
            assert!(!h.line.contains("] ["));
            assert!(!h.title.contains('\n'));
            assert!(!h.title.contains('\t'));
        }
    }

    #[test]
    fn format_headlines_deduplicates_by_title_or_url_and_never_resets_ids() {
        let merged = [
            // Feed A (google_news) — aggregator fallback with tracking URL
            HeadlineInput {
                date: None,
                source: Some("google_news"),
                title: "Nvidia beats quarterly revenue estimates",
                url: Some("https://www.example.com/nvda-q4/?utm_medium=rss"),
            },
            // Feed B (finnhub) — same story with same canonical URL, real publisher, and date
            HeadlineInput {
                date: Some("2026-12-06"),
                source: Some("finnhub"),
                title: "[Yahoo] Nvidia beats quarterly revenue estimates",
                url: Some("https://example.com/nvda-q4"),
            },
            // Feed C (google_news) — duplicate by normalized title with trailing publisher suffix
            HeadlineInput {
                date: Some("2026-12-06"),
                source: Some("google_news"),
                title: "Nvidia beats quarterly revenue estimates - Yahoo Finance",
                url: Some("https://news.google.com/rss/articles/other-link"),
            },
            // Distinct story from Seeking Alpha
            HeadlineInput {
                date: Some("2026-12-06"),
                source: Some("seeking_alpha"),
                title: "[H1] Why Data Center Margins Matter Most - Seeking Alpha",
                url: Some("https://seekingalpha.com/article/999"),
            },
        ];

        let batch1 = format_headlines(&merged);
        assert_eq!(batch1.len(), 2);
        assert_eq!(
            batch1[0].line,
            "[H01] 2026-12-06 [Yahoo] Nvidia beats quarterly revenue estimates"
        );
        assert_eq!(
            batch1[1].line,
            "[H02] 2026-12-06 [Seeking Alpha] Why Data Center Margins Matter Most"
        );

        // Continuing numbering across another feed/query never resets to [H01].
        let batch2 = format_headlines_from(
            &[HeadlineInput {
                date: Some("2026-12-05"),
                source: Some("yahoo"),
                title: "AMD unveils next-gen accelerator roadmap",
                url: None,
            }],
            batch1.len() + 1,
        );
        assert_eq!(batch2.len(), 1);
        assert_eq!(
            batch2[0].line,
            "[H03] 2026-12-05 [Yahoo] AMD unveils next-gen accelerator roadmap"
        );
    }

    #[test]
    fn cli_dossier_and_macro_headline_printers_share_consistent_format_and_fix_duplicate_ids() {
        let filings = RecentFilingsStats {
            status: MetricStatus::Missing,
            reason: None,
            as_of: None,
            latest_10q_accession: None,
            latest_10k_accession: None,
            items: None,
        };
        // Simulate merged rows that both arrived with duplicate "H1" IDs and stacked/suffix tags.
        let headlines = CompactTable::new(
            &["id", "date", "source", "text", "url"],
            vec![
                vec![
                    serde_json::json!("H1"),
                    serde_json::json!("2026-12-06"),
                    serde_json::json!("finnhub"),
                    serde_json::json!("[Yahoo] Nvidia expands sovereign AI deals"),
                    serde_json::json!("https://finance.yahoo.com/news/sovereign-ai"),
                ],
                vec![
                    serde_json::json!("H1"),
                    serde_json::json!("2026-12-06"),
                    serde_json::json!("seeking_alpha"),
                    serde_json::json!("Nvidia: Sovereign AI Tailwinds - Seeking Alpha"),
                    serde_json::json!("https://seekingalpha.com/article/sovereign-ai"),
                ],
                vec![
                    serde_json::json!("H1"),
                    serde_json::json!("2026-12-05"),
                    serde_json::json!("google_news"),
                    serde_json::json!("Chip supply tightens into 2027 - Reuters"),
                    serde_json::Value::Null,
                ],
            ],
        );

        let mut dossier_out = String::new();
        render_filings_and_headlines(
            &mut dossier_out,
            &filings,
            &headlines,
            false,
            &Theme::plain(),
        );
        assert!(
            dossier_out
                .contains("  - [H01] 2026-12-06 [Yahoo] Nvidia expands sovereign AI deals\n")
        );
        assert!(
            dossier_out
                .contains("  - [H02] 2026-12-06 [Seeking Alpha] Nvidia: Sovereign AI Tailwinds\n")
        );
        assert!(
            dossier_out.contains("  - [H03] 2026-12-05 [Reuters] Chip supply tightens into 2027\n")
        );
        assert_eq!(dossier_out.matches("[H01]").count(), 1);
        assert!(!dossier_out.contains("[finnhub]"));
        assert!(!dossier_out.contains("[google_news]"));

        let macro_report = MacroRegimeReport {
            as_of_utc: "2026-12-06T12:00:00Z".into(),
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
            macro_headlines: vec![
                crate::service::EvidenceItem {
                    date: "2026-12-06".into(),
                    source: "google_news".into(),
                    text: "Federal Reserve holds benchmark rate steady - Reuters".into(),
                },
                crate::service::EvidenceItem {
                    date: "2026-12-06".into(),
                    source: "seeking_alpha".into(),
                    text: "Treasury yields climb after payrolls surprise".into(),
                },
                crate::service::EvidenceItem {
                    date: "2026-12-06".into(),
                    source: "google_news".into(),
                    text: "Federal Reserve holds benchmark rate steady - Bloomberg".into(),
                },
            ],
            source_errors: vec![],
            optional_enhancers_inactive: vec![],
        };

        let macro_out = render_macro_with_options(
            &macro_report,
            false,
            Some(MacroSection::News),
            false,
            &Theme::plain(),
        );
        assert!(macro_out.contains(
            "  - [H01] 2026-12-06 [Reuters] Federal Reserve holds benchmark rate steady\n"
        ));
        assert!(macro_out.contains(
            "  - [H02] 2026-12-06 [Seeking Alpha] Treasury yields climb after payrolls surprise\n"
        ));
        assert!(
            !macro_out.contains("[H03]"),
            "duplicate macro story must be collapsed"
        );
        assert!(!macro_out.contains("[google_news]"));
    }

    #[tokio::test]
    async fn seeking_alpha_is_included_by_default_in_dossier_and_cli_output() {
        let db = crate::db::Db::open_in_memory().await.unwrap();
        let rec = TickerRecord {
            symbol: "NVDA".into(),
            name: "Nvidia".into(),
            cik: Some("0001045810".into()),
            wiki_slug: Some("Nvidia".into()),
            added_at: 1_796_000_000,
        };
        db.upsert_ticker(&rec).await.unwrap();
        db.upsert_text_evidence(&[
            crate::db::repo::TextEvidenceRecord {
                id: "y1".into(),
                symbol: "NVDA".into(),
                source: "yahoo".into(),
                published_at: 1_796_560_000,
                title_or_text: "Nvidia launches next-gen cloud platform".into(),
                url: Some("https://finance.yahoo.com/news/nvda-cloud".into()),
            },
            crate::db::repo::TextEvidenceRecord {
                id: "sa1".into(),
                symbol: "NVDA".into(),
                source: "seeking_alpha".into(),
                published_at: 1_796_559_000,
                title_or_text: "Nvidia: Data Center Margin Deep Dive".into(),
                url: Some("https://seekingalpha.com/article/4700100-nvda".into()),
            },
            crate::db::repo::TextEvidenceRecord {
                id: "gn1".into(),
                symbol: "NVDA".into(),
                source: "google_news".into(),
                published_at: 1_796_558_000,
                title_or_text: "Nvidia semiconductor capex outlook stays resilient - Reuters"
                    .into(),
                url: Some("https://news.google.com/rss/articles/nvda-capex".into()),
            },
            crate::db::repo::TextEvidenceRecord {
                id: "fh1".into(),
                symbol: "NVDA".into(),
                source: "finnhub".into(),
                published_at: 1_796_557_000,
                title_or_text: "[CNBC] NVDA AI server shipments beat consensus".into(),
                url: Some("https://finnhub.io/news/nvda-servers".into()),
            },
            crate::db::repo::TextEvidenceRecord {
                id: "y_offtopic".into(),
                symbol: "NVDA".into(),
                source: "yahoo".into(),
                published_at: 1_796_561_000,
                title_or_text:
                    "I'm 45 and tired of stock market volatility. Can I park cash in savings?"
                        .into(),
                url: Some("https://finance.yahoo.com/news/offtopic".into()),
            },
        ])
        .await
        .unwrap();

        let cfg = crate::config::AppConfig::default();
        let clients = crate::sources::SourceClients::new(&cfg).unwrap();
        let svc = crate::service::CvcService::from_parts(cfg, db, clients);
        let dossier = svc.build_ticker_dossier(&rec, false, vec![]).await.unwrap();
        assert!(
            dossier
                .narrative
                .sources
                .contains(&"seeking_alpha".to_string())
        );
        let rendered = render_dossier(&dossier, false, &Theme::plain());
        assert!(!rendered.contains("I'm 45 and tired"));
        assert!(
            rendered.contains("[H01] 2026-12-06 [Yahoo] Nvidia launches next-gen cloud platform")
        );
        assert!(
            rendered
                .contains("[H02] 2026-12-06 [Seeking Alpha] Nvidia: Data Center Margin Deep Dive")
        );
        assert!(rendered.contains(
            "[H03] 2026-12-06 [Reuters] Nvidia semiconductor capex outlook stays resilient"
        ));
        assert!(
            rendered.contains("[H04] 2026-12-06 [CNBC] NVDA AI server shipments beat consensus")
        );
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

    #[test]
    fn scan_aligns_columns_identically_with_and_without_ansi_and_never_overflows() {
        let rows = vec![
            WatchlistScanRow {
                symbol: "ORCL".into(),
                name: "Oracle".into(),
                flag_count: 5,
                empirical_flags: vec![
                    "finra_short_top_decile".into(),
                    "analyst_crowded_buy".into(),
                    "valuation_pe_bottom_quintile_5y".into(),
                    "valuation_pb_bottom_quintile_5y".into(),
                    "valuation_ev_ebitda_bottom_quintile_5y".into(),
                ],
                wiki_status: MetricStatus::Ok,
                wiki_90d_pctl: Some(20.0),
                wiki_7d_vs_90d_ratio: Some(0.91),
                finra_short_90d_pctl: Some(94.0),
                finra_short_10d_avg_pct: Some(34.9),
                insider_discretionary_buys_usd_90d: Some(3_480_000.0),
                insider_other_sells_usd_90d: Some(399_120.0),
                insider_10b5_1_sells_usd_90d: Some(4_940_000.0),
                analyst_buy_pct: Some(85.1),
                analyst_count: Some(47),
                news_vel_90d_pctl: Some(55.0),
                retail_chatter_rank: Some(51),
                pe_ttm: Some(16.0),
                fcf_yield_pct: Some(-9.5),
                max_odds_delta_7d_pp: None,
            },
            WatchlistScanRow {
                symbol: "EU".into(),
                name: "Encore Energy".into(),
                flag_count: 2,
                empirical_flags: vec![
                    "insider_cluster_buying".into(),
                    "valuation_pb_bottom_quintile_5y".into(),
                ],
                wiki_status: MetricStatus::Suspect,
                wiki_90d_pctl: None,
                wiki_7d_vs_90d_ratio: None,
                finra_short_90d_pctl: Some(90.0),
                finra_short_10d_avg_pct: Some(45.0),
                insider_discretionary_buys_usd_90d: Some(0.0),
                insider_other_sells_usd_90d: None,
                insider_10b5_1_sells_usd_90d: None,
                analyst_buy_pct: Some(91.7),
                analyst_count: Some(12),
                news_vel_90d_pctl: None,
                retail_chatter_rank: None,
                pe_ttm: None,
                fcf_yield_pct: None,
                max_odds_delta_7d_pp: None,
            },
        ];

        let plain = render_scan(&rows, "flag_count", &Theme::plain());
        let colored = render_scan(&rows, "flag_count", &Theme::colored());

        assert!(plain.contains("Short-volume share in top 10% of 90-day history"));
        assert!(plain.contains("EV/EBITDA in bottom 20% of 5-year history"));
        assert!(!plain.contains('…'));
        assert!(colored.contains("\x1b["));

        let plain_metric_widths: Vec<usize> = plain
            .lines()
            .filter(|l| l.starts_with("Symbol") || l.starts_with("ORCL") || l.starts_with("EU"))
            .map(visible_width)
            .collect();
        let color_metric_widths: Vec<usize> = colored
            .lines()
            .filter(|l| l.contains("Symbol") || l.contains("ORCL") || l.contains("EU\x1b[0m"))
            .map(visible_width)
            .collect();
        assert_eq!(plain_metric_widths, vec![113, 113, 113]);
        assert_eq!(color_metric_widths, vec![113, 113, 113]);

        for line in plain.lines().chain(colored.lines()) {
            assert!(
                visible_width(line) <= 120,
                "scan line overflow ({}): {line}",
                visible_width(line)
            );
        }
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
        };

        // Uniform report date + OK status: metadata is hoisted to the header.
        let mut report = MacroRegimeReport {
            as_of_utc: "2026-12-08T07:22:00Z".into(),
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
        let debug_lines: Vec<String> = colored.lines().map(|l| l.to_string()).collect();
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
        append_wrapped_text(&mut warned, "  - ", "    ", long_msg, &theme, |s| {
            theme.warning(s)
        });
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
        }];
        let wl = render_watchlist(&long_slug_rec, &theme);
        let wiki_lines: Vec<&str> = wl.lines().filter(|l| l.contains("Wikipedia:")).collect();
        assert_eq!(wiki_lines.len(), 1);
        assert!(
            wiki_lines[0].contains("A_Very_Long_Wikipedia_Article_Slug"),
            "slug wrapped prematurely due to ANSI bytes: {:?}",
            wl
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

    #[test]
    fn scan_row_without_flags_has_no_dash_branch() {
        let rendered = render_scan(
            &[WatchlistScanRow {
                symbol: "AAPL".into(),
                name: "Apple".into(),
                flag_count: 0,
                empirical_flags: Vec::new(),
                wiki_status: MetricStatus::Missing,
                wiki_90d_pctl: None,
                wiki_7d_vs_90d_ratio: None,
                finra_short_90d_pctl: None,
                finra_short_10d_avg_pct: None,
                insider_discretionary_buys_usd_90d: None,
                insider_other_sells_usd_90d: None,
                insider_10b5_1_sells_usd_90d: None,
                analyst_buy_pct: None,
                analyst_count: None,
                news_vel_90d_pctl: None,
                retail_chatter_rank: None,
                pe_ttm: None,
                fcf_yield_pct: None,
                max_odds_delta_7d_pp: None,
            }],
            "flag_count",
            &Theme::plain(),
        );
        assert!(
            !rendered.contains("└─ —"),
            "empty-flag row still renders a dash branch: {rendered}"
        );
    }

    #[test]
    fn macro_headlines_drops_dangling_dash_after_velocity_note() {
        let report = MacroRegimeReport {
            as_of_utc: "2026-12-06T12:00:00Z".into(),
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
